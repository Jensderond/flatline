//! A trace as Jaeger sends it, OTLP as JSON, made into spans that know their parent. Names and passwords in addresses
//! stop here.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::model::Model;
use crate::secrets::{address_without_credentials, without_credentials};

/// The spans of one request, in order of their start.
#[derive(Debug, Clone)]
pub struct Trace {
    pub(crate) id: String,
    pub(crate) spans: Vec<Span>,
    /// The request's own span. It ends last, so it is missing while a trace is still coming in.
    pub(crate) root: Option<usize>,
    complete: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TraceError {
    #[error("this is not a trace: {0}")]
    Unreadable(#[from] serde_json::Error),
    #[error("the trace has no spans")]
    Empty,
}

#[derive(Debug, Clone)]
pub(crate) struct Span {
    pub name: String,
    pub kind: SpanKind,
    /// Nanoseconds since 1970, with start ≤ end.
    pub start: u64,
    pub end: u64,
    pub parent: Option<usize>,
    pub links: Vec<usize>,
    pub failed: bool,
    pub message: String,
    pub exception: Option<Exception>,
    attributes: Vec<(String, Attribute)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpanKind {
    Server,
    Client,
    Other,
}

#[derive(Debug, Clone)]
pub(crate) struct Exception {
    pub kind: String,
    pub message: String,
    pub stack: String,
    pub at: u64,
}

#[derive(Debug, Clone)]
enum Attribute {
    Text(String),
    Number(f64),
}

const URL: [&str; 2] = ["url.full", "http.url"];

impl Span {
    pub fn text(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, value)| match value {
                Attribute::Text(text) => Some(text.as_str()),
                Attribute::Number(_) => None,
            })
    }

    /// The first of these attributes that has a text in it.
    pub fn first_text(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .filter_map(|key| self.text(key))
            .find(|text| !text.is_empty())
    }

    /// The statement of a query, or of its prepare.
    pub fn sql(&self) -> Option<&str> {
        self.first_text(&["db.query.text", "db.statement"])
    }

    /// The whole address that it is about.
    pub fn url(&self) -> Option<&str> {
        self.first_text(&URL)
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.attributes
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, value)| match value {
                Attribute::Text(text) => text.parse().ok().filter(|n: &f64| n.is_finite()),
                Attribute::Number(number) => Some(*number),
            })
    }

    /// A number that can't be below zero; missing is zero.
    pub fn amount(&self, key: &str) -> f64 {
        self.number(key).unwrap_or(0.0).max(0.0)
    }

    pub fn has(&self, key: &str) -> bool {
        self.attributes.iter().any(|(k, _)| k == key)
    }

    pub fn interval(&self) -> (u64, u64) {
        (self.start, self.end)
    }
}

impl Trace {
    /// Reads the answer of Jaeger's `/api/v3/traces/<id>`. Bytes that aren't UTF-8 become `�`.
    pub fn from_json(json: &[u8]) -> Result<Self, TraceError> {
        let answer: Answer = serde_json::from_str(&String::from_utf8_lossy(json))?;
        Self::from_raw(answer.result.into_spans().collect())
    }

    /// Reads the answer of Jaeger's `/api/v3/spans`: spans of several requests. Each becomes a trace of its own.
    #[cfg(feature = "native")]
    pub(crate) fn several_from_json(json: &[u8]) -> Result<Vec<Self>, TraceError> {
        let answer: SpansAnswer = serde_json::from_str(&String::from_utf8_lossy(json))?;
        let mut traces: Vec<Vec<RawSpan>> = Vec::new();
        for span in answer.result.spans.into_spans() {
            match traces.iter_mut().find(|trace| trace[0].trace_id == span.trace_id) {
                Some(trace) => trace.push(span),
                None => traces.push(vec![span]),
            }
        }
        traces.into_iter().map(Self::from_raw).collect()
    }

    /// When its first span started, in nanoseconds since 1970, and when its last one ended.
    #[cfg(feature = "native")]
    pub(crate) fn period(&self) -> (u64, u64) {
        let start = self.spans.first().map_or(0, |span| span.start);
        (start, self.spans.iter().map(|span| span.end).max().unwrap_or(start))
    }

    fn from_raw(mut raw: Vec<RawSpan>) -> Result<Self, TraceError> {
        let id = raw.first().ok_or(TraceError::Empty)?.trace_id.clone();
        raw.sort_by_key(|span| {
            (
                nanoseconds(&span.start_time_unix_nano),
                u64::MAX - nanoseconds(&span.end_time_unix_nano),
            )
        });

        let ids: HashMap<String, usize> = raw
            .iter()
            .enumerate()
            .rev()
            .map(|(i, span)| (span.span_id.clone(), i))
            .collect();
        // Whether a span without its parent in the trace is right, because the parent is another process or none.
        let starts_here: Vec<bool> = raw
            .iter()
            .map(|span| span.parent_span_id.is_empty() || span.has_remote_parent())
            .collect();
        let mut spans: Vec<Span> = raw.into_iter().map(|span| span.into_span(&ids)).collect();
        cut_cycles(&mut spans);

        let tops: Vec<usize> = (0..spans.len()).filter(|i| spans[*i].parent.is_none()).collect();
        let root = tops.iter().copied().find(|i| starts_here[*i]);
        // The add-on can lose the span around a call for good, because the client library never ended it. The call itself
        // is there, so nothing more is to come. It can also be all that is left of a larger part that got lost, but that
        // is rare, and nothing tells the two apart.
        let is_call = |i: usize| spans[i].kind == SpanKind::Client && spans[i].url().is_some();
        let complete = root.is_some() && tops.iter().all(|i| starts_here[*i] || is_call(*i));
        // With a `traceparent` from outside, Laravel's own request span is beside the root instead of below it.
        if let Some(root) = root {
            for top in tops.into_iter().filter(|top| *top != root) {
                spans[top].parent = Some(root);
            }
        }
        Ok(Self {
            id,
            spans,
            root,
            complete,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn span_count(&self) -> usize {
        self.spans.len()
    }

    pub fn duration_ms(&self) -> f64 {
        Model::new(self).duration() as f64 / 1e6
    }

    /// False while spans are missing: the request's own one, or the parent of another.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Every span after its parent.
    pub(crate) fn top_down(&self) -> Vec<usize> {
        let children = self.children();
        let mut order: Vec<usize> = (0..self.spans.len())
            .filter(|i| self.spans[*i].parent.is_none())
            .collect();
        let mut next = 0;
        while let Some(span) = order.get(next) {
            order.extend(&children[*span]);
            next += 1;
        }
        order
    }

    fn children(&self) -> Vec<Vec<usize>> {
        let mut children = vec![Vec::new(); self.spans.len()];
        for (i, span) in self.spans.iter().enumerate() {
            if let Some(parent) = span.parent {
                children[parent].push(i);
            }
        }
        children
    }
}

/// Spans that are each other's ancestor can't both be right: the one that closes the circle becomes a top span.
fn cut_cycles(spans: &mut [Span]) {
    const NEW: usize = usize::MAX;
    let mut seen_from = vec![NEW; spans.len()];
    for start in 0..spans.len() {
        let mut at = start;
        while seen_from[at] == NEW {
            seen_from[at] = start;
            match spans[at].parent {
                Some(parent) if seen_from[parent] == start => spans[at].parent = None,
                Some(parent) => at = parent,
                None => {}
            }
        }
    }
}

// The parts of OTLP that are used. Numbers come as text or as number, enums as number or as name.

#[derive(Deserialize, Default)]
#[serde(default)]
struct Answer {
    result: TracesData,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TracesData {
    resource_spans: Vec<ResourceSpans>,
}

impl TracesData {
    fn into_spans(self) -> impl Iterator<Item = RawSpan> {
        let scopes = self
            .resource_spans
            .into_iter()
            .flat_map(|resource| resource.scope_spans);
        scopes.flat_map(|scope| scope.spans)
    }
}

#[cfg(feature = "native")]
#[derive(Deserialize, Default)]
#[serde(default)]
struct SpansAnswer {
    result: SpansData,
}

#[cfg(feature = "native")]
#[derive(Deserialize, Default)]
#[serde(default)]
struct SpansData {
    spans: TracesData,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ResourceSpans {
    scope_spans: Vec<ScopeSpans>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScopeSpans {
    spans: Vec<RawSpan>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct RawSpan {
    trace_id: String,
    span_id: String,
    parent_span_id: String,
    flags: u32,
    name: String,
    kind: Value,
    start_time_unix_nano: Value,
    end_time_unix_nano: Value,
    attributes: Vec<RawAttribute>,
    events: Vec<RawEvent>,
    links: Vec<RawLink>,
    status: RawStatus,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawAttribute {
    key: String,
    value: RawValue,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct RawValue {
    string_value: Option<String>,
    int_value: Option<Value>,
    double_value: Option<Value>,
    array_value: Option<RawArray>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawArray {
    values: Vec<RawValue>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct RawEvent {
    time_unix_nano: Value,
    name: String,
    attributes: Vec<RawAttribute>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct RawLink {
    span_id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawStatus {
    code: Value,
    message: String,
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

/// Within the range of `i64`, so that differences can't overflow.
fn nanoseconds(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
        .min(i64::MAX as u64)
}

impl RawAttribute {
    fn read(self) -> Option<(String, Attribute)> {
        let RawValue {
            string_value,
            int_value,
            double_value,
            array_value,
        } = self.value;
        // A header is a list, because it can be sent more than once.
        let listed = || array_value?.values.into_iter().find_map(|value| value.string_value);
        let value = match string_value.or_else(listed) {
            Some(text) if URL.contains(&self.key.as_str()) => Attribute::Text(address_without_credentials(text)),
            Some(text) => Attribute::Text(without_credentials(text)),
            None => Attribute::Number(number(&int_value.or(double_value)?)?),
        };
        Some((self.key, value))
    }
}

impl RawEvent {
    fn into_exception(self) -> Exception {
        let mut exception = Exception {
            kind: String::new(),
            message: String::new(),
            stack: String::new(),
            at: nanoseconds(&self.time_unix_nano),
        };
        for attribute in self.attributes {
            let text = without_credentials(attribute.value.string_value.unwrap_or_default());
            match attribute.key.as_str() {
                "exception.type" => exception.kind = text,
                "exception.message" => exception.message = text,
                "exception.stacktrace" => exception.stack = text,
                _ => {}
            }
        }
        exception
    }
}

impl RawSpan {
    fn kind(&self) -> SpanKind {
        match (self.kind.as_u64(), self.kind.as_str()) {
            (Some(2), _) | (_, Some("SPAN_KIND_SERVER")) => SpanKind::Server,
            (Some(3), _) | (_, Some("SPAN_KIND_CLIENT")) => SpanKind::Client,
            _ => SpanKind::Other,
        }
    }

    /// OTLP flags: 0x100 says whether it is known, 0x200 that the parent is in another process.
    fn has_remote_parent(&self) -> bool {
        if self.flags & 0x100 != 0 {
            self.flags & 0x200 != 0
        } else {
            self.kind() == SpanKind::Server
        }
    }

    fn into_span(self, ids: &HashMap<String, usize>) -> Span {
        let start = nanoseconds(&self.start_time_unix_nano);
        Span {
            kind: self.kind(),
            start,
            end: nanoseconds(&self.end_time_unix_nano).max(start),
            parent: ids.get(&self.parent_span_id).copied(),
            links: self
                .links
                .iter()
                .filter_map(|link| ids.get(&link.span_id).copied())
                .collect(),
            failed: self.status.code.as_u64() == Some(2) || self.status.code.as_str() == Some("STATUS_CODE_ERROR"),
            message: without_credentials(self.status.message),
            exception: self
                .events
                .into_iter()
                .find(|event| event.name == "exception")
                .map(RawEvent::into_exception),
            attributes: self.attributes.into_iter().filter_map(RawAttribute::read).collect(),
            name: without_credentials(self.name),
        }
    }
}
