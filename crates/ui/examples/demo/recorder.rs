//! Plays a request and writes it down as a trace, in the format of the ddev-otel-apm add-on.

use flatline_core::Trace;
use serde_json::{Value, json};

pub struct Recorder {
    seed: u32,
    now: f64,
    started_ms: u64,
    trace_id: String,
    spans: Vec<Value>,
    open: Vec<Open>,
    templates: Vec<Measured>,
    paths: Vec<(String, usize)>,
    lookups: (usize, f64),
    insights: bool,
    /// The HTML of the page.
    bytes: u64,
    /// The part of the request that has come in.
    part: f64,
}

/// The request itself, or a template that is rendering.
struct Open {
    span_id: String,
    start: f64,
    template: Option<Measured>,
    exception: Option<Value>,
}

#[derive(Default)]
struct Measured {
    name: String,
    count: usize,
    self_ms: f64,
    lookups: usize,
    lookups_ms: f64,
}

impl Recorder {
    pub fn new(seed: u32, started_ms: u64) -> Self {
        Self {
            seed,
            now: 0.0,
            started_ms,
            trace_id: format!("{:032x}", u128::from(started_ms) << 32 | u128::from(seed)),
            spans: Vec::new(),
            open: vec![Open {
                span_id: span_id(0),
                start: 0.0,
                template: None,
                exception: None,
            }],
            templates: Vec::new(),
            paths: Vec::new(),
            lookups: (0, 0.0),
            insights: true,
            bytes: 84_310,
            part: 1.0,
        }
    }

    /// As with `ddev apm insights off`: nothing about templates and files.
    pub fn without_insights(self) -> Self {
        Self {
            insights: false,
            ..self
        }
    }

    #[allow(dead_code, reason = "not every test that has this file uses it")]
    pub fn with_size(self, bytes: u64) -> Self {
        Self { bytes, ..self }
    }

    /// Only what had ended after this part of the request. The rest is still to come, with the request itself.
    pub fn until(self, part: f64) -> Self {
        Self { part, ..self }
    }

    /// The same numbers as in the mockup, so that both show the same figures.
    fn random(&mut self) -> f64 {
        self.seed = self.seed.wrapping_add(0x6d2b_79f5);
        let mut t = (self.seed ^ (self.seed >> 15)).wrapping_mul(1 | self.seed);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    pub fn about(&mut self, ms: f64) -> f64 {
        ms * (0.8 + 0.4 * self.random())
    }

    fn pass(&mut self, ms: f64) {
        self.now += ms;
        if let Some(template) = self.open.last_mut().and_then(|open| open.template.as_mut()) {
            template.self_ms += ms;
        }
    }

    pub fn php(&mut self, ms: f64) {
        let ms = self.about(ms);
        self.pass(ms);
    }

    pub fn php_exactly(&mut self, ms: f64) {
        self.pass(ms);
    }

    pub fn query(&mut self, sql: &str, ms: f64) {
        let ms = self.about(ms);
        self.query_exactly(sql, ms);
    }

    pub fn query_exactly(&mut self, sql: &str, ms: f64) {
        let start = self.now;
        self.pass(ms);
        let attributes = [("db.system.name", json!("mysql")), ("db.query.text", json!(sql))];
        self.span("PDO::query", start, &attributes);
        let pause = 0.15 + self.random() * 0.25;
        self.pass(pause);
    }

    /// `answer` is a status, or why it failed.
    pub fn call(&mut self, method: &str, url: &str, ms: f64, answer: Result<u16, &str>) {
        let start = self.now;
        self.pass(ms);
        let mut attributes = vec![("http.request.method", json!(method)), ("url.full", json!(url))];
        attributes.extend(answer.ok().map(|status| ("http.response.status_code", json!(status))));
        let span = self.span(method, start, &attributes);
        if let Err(message) = answer {
            self.spans[span]["status"] = json!({ "code": 2, "message": message });
        }
    }

    pub fn lookups(&mut self, count: usize, ms: f64, paths: &[(&str, usize)]) {
        let ms = self.about(ms);
        self.pass(ms);
        self.lookups.0 += count;
        self.lookups.1 += ms;
        if let Some(template) = self.open.last_mut().and_then(|open| open.template.as_mut()) {
            template.lookups += count;
            template.lookups_ms += ms;
        }
        for (path, count) in paths {
            match self.paths.iter_mut().find(|(known, _)| known == path) {
                Some((_, known)) => *known += count,
                None => self.paths.push(((*path).to_owned(), *count)),
            }
        }
    }

    pub fn template(&mut self, name: &str, play: impl FnOnce(&mut Self)) {
        let start = self.now;
        let span = self.span(&format!("twig {name}"), start, &[]);
        self.open.push(Open {
            span_id: span_id(span + 1),
            start,
            template: Some(Measured {
                name: name.to_owned(),
                count: 1,
                ..Default::default()
            }),
            exception: None,
        });
        play(self);
        let open = self.open.pop().expect("a template was opened");
        let measured = open.template.expect("it is a template");
        let mut pairs = vec![
            ("template.name", json!(name)),
            ("template.engine", json!("twig")),
            ("template.kind", json!("render")),
            ("template.self_ms", json!(measured.self_ms)),
        ];
        if measured.lookups > 0 {
            pairs.push(("file.count", json!(measured.lookups)));
            pairs.push(("file.ms", json!(measured.lookups_ms)));
        }
        self.spans[span]["attributes"] = attributes(&pairs);
        self.spans[span]["endTimeUnixNano"] = json!(self.nanoseconds(self.now));
        if let Some(exception) = open.exception {
            self.spans[span]["events"] = json!([exception]);
        }
        match self.templates.iter_mut().find(|known| known.name == name) {
            Some(known) => {
                known.count += 1;
                known.self_ms += measured.self_ms;
                known.lookups += measured.lookups;
                known.lookups_ms += measured.lookups_ms;
            }
            None => self.templates.push(measured),
        }
    }

    pub fn fail(&mut self, kind: &str, message: &str, stack: &str) {
        let exception = json!({
            "name": "exception",
            "timeUnixNano": self.nanoseconds(self.now),
            "attributes": attributes(&[
                ("exception.type", json!(kind)),
                ("exception.message", json!(message)),
                ("exception.stacktrace", json!(stack)),
            ]),
        });
        self.open.last_mut().expect("the request is open").exception = Some(exception);
    }

    pub fn finish(mut self, method: &str, path: &str, status: u16) -> Trace {
        self.paths.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let paths: Value = self
            .paths
            .iter()
            .map(|(path, count)| json!({ "path": path, "count": count, "ms": 0.0 }))
            .collect();
        let summary: Value = self
            .templates
            .iter()
            .map(|row| {
                json!({ "name": row.name, "engine": "twig", "kind": "render", "count": row.count,
                    "self_ms": row.self_ms, "files": row.lookups, "files_ms": row.lookups_ms })
            })
            .collect();
        let renders: usize = self.templates.iter().map(|row| row.count).sum();
        let total: f64 = self.templates.iter().map(|row| row.self_ms).sum();
        let pairs = [
            ("http.request.method", json!(method)),
            ("url.path", json!(path)),
            ("http.response.status_code", json!(status)),
            ("http.response.body.size", json!(self.bytes)),
            ("http.response.header.content-type", json!("text/html; charset=UTF-8")),
            ("insights.parts", json!("templates,files")),
            ("template.count", json!(renders)),
            ("template.total_ms", json!(total)),
            ("template.summary", json!(summary.to_string())),
            ("file.count", json!(self.lookups.0)),
            ("file.ms", json!(self.lookups.1)),
            ("file.path_count", json!(self.paths.len())),
            ("file.top_paths", json!(paths.to_string())),
        ];
        let start = self.open[0].start;
        let root = self.span(&format!("{method} {path}"), start, &pairs);
        self.spans[root]["spanId"] = json!(span_id(0));
        self.spans[root]["parentSpanId"] = json!("");
        self.spans[root]["kind"] = json!(2);
        if !self.insights {
            self.forget_templates();
        }
        if self.part < 1.0 {
            let until = self.nanoseconds(self.now * self.part);
            // The times have the same number of digits.
            self.spans
                .retain(|span| span["endTimeUnixNano"].as_str() <= Some(&until));
        }
        let answer = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": self.spans }] }] } });
        Trace::from_json(answer.to_string().as_bytes()).expect("a made-up trace can be read")
    }

    fn forget_templates(&mut self) {
        let is_template = |span: &Value| span["name"].as_str().is_some_and(|name| name.starts_with("twig "));
        let (templates, mut spans): (Vec<Value>, Vec<Value>) = self.spans.drain(..).partition(is_template);
        let request = json!(span_id(0));
        for span in &mut spans {
            if span["spanId"] == request {
                let pairs = span["attributes"].as_array_mut().expect("it has attributes");
                pairs.retain(|pair| {
                    let key = pair["key"].as_str().unwrap_or_default();
                    ![
                        "insights.",
                        "template.",
                        "file.",
                        "http.response.body.",
                        "http.response.header.",
                    ]
                    .iter()
                    .any(|part| key.starts_with(part))
                });
                let failed = templates.iter().find(|template| !template["events"].is_null());
                if let Some(failed) = failed {
                    span["events"] = failed["events"].clone();
                }
            } else {
                span["parentSpanId"] = request.clone();
            }
        }
        self.spans = spans;
    }

    /// A span that ends now.
    fn span(&mut self, name: &str, start: f64, pairs: &[(&str, Value)]) -> usize {
        let span = json!({
            "traceId": self.trace_id, "spanId": span_id(self.spans.len() + 1),
            "parentSpanId": self.open.last().expect("the request is open").span_id,
            "flags": 0x100, "name": name, "kind": 3,
            "startTimeUnixNano": self.nanoseconds(start), "endTimeUnixNano": self.nanoseconds(self.now),
            "attributes": attributes(pairs), "status": {},
        });
        self.spans.push(span);
        self.spans.len() - 1
    }

    fn nanoseconds(&self, ms: f64) -> String {
        (self.started_ms * 1_000_000 + (ms * 1e6) as u64).to_string()
    }
}

fn span_id(n: usize) -> String {
    format!("{:016x}", n + 1)
}

fn attributes(pairs: &[(&str, Value)]) -> Value {
    let value = |value: &Value| match value {
        Value::String(text) => json!({ "stringValue": text }),
        Value::Number(number) if number.is_f64() => json!({ "doubleValue": number }),
        number => json!({ "intValue": number.to_string() }),
    };
    let row = |(key, v): &(&str, Value)| json!({ "key": key, "value": value(v) });
    pairs.iter().map(row).collect()
}
