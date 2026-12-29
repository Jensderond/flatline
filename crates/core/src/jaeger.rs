//! The query API of a project's own Jaeger, over plain HTTP on 127.0.0.1.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::analysis::{Outline, Request, SpanCount};
use crate::http::{self, Response};
use crate::intervals::ms;
use crate::limits;
use crate::project::Project;
use crate::trace::Trace;

pub struct Jaeger {
    address: SocketAddr,
    /// DDEV's router picks the project by this name.
    host: String,
    service: String,
}

#[derive(Debug, thiserror::Error)]
pub enum JaegerError {
    #[error("Jaeger doesn’t answer: {0}")]
    Unreachable(String),
    #[error("Jaeger gave an unexpected answer: {0}")]
    Unexpected(String),
    /// It is there, but had no answer in time. A trace with very many spans can be why.
    #[error("Jaeger needs too long to answer")]
    TooSlow,
    #[error("the trace is too large to read")]
    TooLarge,
}

/// A trace in short, without its spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub trace_id: String,
    /// Nanoseconds since 1970.
    pub start: u64,
    pub end: u64,
    pub spans: usize,
    /// The request's own span is there, which comes last, and so is the parent of every other.
    pub is_whole: bool,
}

/// A request that has ended, without what it did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finished {
    #[serde(flatten)]
    pub request: Request,
    pub duration_ms: f64,
}

#[derive(Deserialize)]
struct Summaries {
    #[serde(default)]
    summaries: Vec<RawSummary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSummary {
    trace_id: String,
    #[serde(default)]
    min_start_time_unix_nano: Value,
    #[serde(default)]
    max_end_time_unix_nano: Value,
    #[serde(default)]
    span_count: usize,
    #[serde(default)]
    orphan_span_count: usize,
    #[serde(default)]
    root_operation_name: String,
}

/// How far back the last requests are looked for. What this costs depends on how many are asked for, and not on this.
pub(crate) const FAR_BACK: Duration = Duration::from_secs(30 * 24 * 3600);
/// The clock of a container can be ahead of the one of this Mac.
pub(crate) const AHEAD: Duration = Duration::from_secs(24 * 3600);
const TRIES: usize = 5;
const PAUSE: Duration = Duration::from_millis(300);
/// For a whole answer.
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 });

impl Jaeger {
    /// `None` while the project has no running Jaeger.
    pub fn of(project: &Project) -> Option<Self> {
        let jaeger = project.jaeger.as_ref()?;
        Some(Self::at(jaeger.http_port, &jaeger.host, &project.service))
    }

    fn at(port: u16, host: &str, service: &str) -> Self {
        Self {
            address: (Ipv4Addr::LOCALHOST, port).into(),
            host: host.to_owned(),
            service: service.to_owned(),
        }
    }

    /// The last traces that Jaeger still has, newest first.
    pub fn latest(&self, limit: usize) -> Result<Vec<Summary>, JaegerError> {
        let now = SystemTime::now();
        self.summaries(now - FAR_BACK, now + AHEAD, limit)
    }

    /// When the last trace started, in milliseconds since 1970, if there is one after `known`.
    pub fn newest(&self, known: Option<u64>) -> Result<Option<u64>, JaegerError> {
        let now = SystemTime::now();
        // One in the future says nothing about what comes next.
        let from = known.map(|known| UNIX_EPOCH + Duration::from_millis(known + 1));
        let from = from.filter(|from| *from <= now).unwrap_or(now - FAR_BACK);
        let requests = self.requests(from, now + AHEAD, limits::AT_START, None)?;
        let started = requests
            .iter()
            .map(Trace::request)
            .filter(|request| !request.path.is_empty());
        let newest = started.map(|request| request.started_at_ms).max();
        Ok(newest.filter(|newest| Some(*newest) != known))
    }

    /// The web requests that Jaeger still has, newest first, as far as they have ended. Quick for traces of any size.
    pub fn finished(&self) -> Result<Vec<Finished>, JaegerError> {
        let now = SystemTime::now();
        let requests = self.requests(now - FAR_BACK, now + AHEAD, limits::LOOKED_BACK, None)?;
        let mut finished: Vec<Finished> = requests
            .iter()
            .map(|trace| Finished {
                request: trace.request(),
                duration_ms: ms(trace.root.map_or(0, |root| {
                    let (start, end) = trace.spans[root].interval();
                    end - start
                })),
            })
            .filter(|one| !one.request.path.is_empty())
            .collect();
        finished.sort_by_key(|one| std::cmp::Reverse(one.request.started_at_ms));
        Ok(finished)
    }

    /// What is known of a request whose trace is too large to read. `None` for one that can be read, or that has not ended.
    /// `started_at_ms`: when it started, if that is known, because then Jaeger sends no others.
    pub fn too_large(&self, trace_id: &str, started_at_ms: Option<u64>) -> Result<Option<Outline>, JaegerError> {
        let (from, to) = match started_at_ms.map(|start| UNIX_EPOCH + Duration::from_millis(start)) {
            Some(start) => (start, start + Duration::from_millis(1)),
            None => (SystemTime::now() - FAR_BACK, SystemTime::now() + AHEAD),
        };
        let requests = self.requests(from, to, limits::LOOKED_BACK, None)?;
        let Some(request) = requests.into_iter().find(|request| request.id() == trace_id) else {
            return Ok(None);
        };
        let (start, end) = request.period();
        let (spans, count, period) = match self.summary(trace_id, start) {
            Ok(Some(summary)) if summary.spans > limits::LARGEST => {
                (summary.spans, SpanCount::Exact, (summary.start, summary.end))
            }
            Ok(_) => return Ok(None),
            Err(JaegerError::TooSlow) => (0, SpanCount::Unknown, (start, end)),
            Err(error) => return Err(error),
        };
        Ok(Some(Outline {
            trace_id: trace_id.to_owned(),
            start: period.0,
            end: period.1,
            spans,
            count,
            request: Some(request),
        }))
    }

    /// Traces with a span that started in this period, newest first. Jaeger reads every span of each, about 9 ms for a
    /// large one, so ask for few or for a short period.
    pub fn summaries(&self, from: SystemTime, to: SystemTime, limit: usize) -> Result<Vec<Summary>, JaegerError> {
        self.summaries_with(from, to, limit, "")
    }

    /// The one trace whose request started at exactly this moment, in nanoseconds since 1970. Jaeger reads no other.
    pub(crate) fn summary(&self, trace_id: &str, start: u64) -> Result<Option<Summary>, JaegerError> {
        let (from, to) = moment(start);
        // {"span.kind":"server"}
        let only = "&query.attributes=%7B%22span.kind%22%3A%22server%22%7D";
        let mut found = self.summaries_with(from, to, limits::AT_START, only)?.into_iter();
        Ok(found.find(|summary| summary.trace_id == trace_id))
    }

    /// The own span of the request that started at exactly this moment.
    pub(crate) fn request(&self, trace_id: &str, start: u64) -> Result<Option<Trace>, JaegerError> {
        let (from, to) = moment(start);
        let mut found = self.requests(from, to, limits::AT_START, None)?.into_iter();
        Ok(found.find(|request| request.id() == trace_id))
    }

    /// The own spans of the requests that started in this period, newest first, each as a trace without anything else.
    /// Jaeger looks at every span it has, but reads and sends only these. So a trace of any size doesn't hold it up. The
    /// span of a request is there once the request has ended.
    pub(crate) fn requests(
        &self,
        from: SystemTime,
        to: SystemTime,
        limit: usize,
        longer_than: Option<Duration>,
    ) -> Result<Vec<Trace>, JaegerError> {
        let equal = |what: Value, value: &str| json!({ "call": { "op": "eq", "args": [what, { "scalar": { "value": value } }] } });
        let mut all = vec![
            equal(json!({ "field": { "name": "kind", "level": "span" } }), "server"),
            equal(
                json!({ "attr": { "key": "service.name", "level": "resource" } }),
                &self.service,
            ),
        ];
        if let Some(length) = longer_than {
            let duration = json!({ "field": { "name": "duration", "level": "span" } });
            let length = json!({ "scalar": { "value": format!("{}s", length.as_secs()) } });
            all.insert(0, json!({ "call": { "op": "gte", "args": [duration, length] } }));
        }
        let filter = json!({ "op": "and", "args": all }).to_string();
        let path = format!(
            "/api/v3/spans?query.startTimeMin={}&query.startTimeMax={}&query.pagination.pageSize={limit}&query.filter={}",
            http::encode(&rfc3339(from)),
            http::encode(&rfc3339(to)),
            http::encode(&filter),
        );
        let Some(body) = self.get(&path, TRIES)? else {
            return Ok(Vec::new());
        };
        Trace::several_from_json(&body).map_err(|error| JaegerError::Unexpected(error.to_string()))
    }

    fn summaries_with(
        &self,
        from: SystemTime,
        to: SystemTime,
        limit: usize,
        more: &str,
    ) -> Result<Vec<Summary>, JaegerError> {
        let path = format!(
            "/api/v3/trace-summaries?query.serviceName={}&query.startTimeMin={}&query.startTimeMax={}&query.searchDepth={limit}{more}",
            http::encode(&self.service),
            http::encode(&rfc3339(from)),
            http::encode(&rfc3339(to)),
        );
        let Some(body) = self.get(&path, TRIES)? else {
            return Ok(Vec::new());
        };
        let answer: Summaries =
            serde_json::from_slice(&body).map_err(|error| JaegerError::Unexpected(error.to_string()))?;
        let time = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(0);
        let read = |raw: RawSummary| Summary {
            start: time(&raw.min_start_time_unix_nano),
            end: time(&raw.max_end_time_unix_nano),
            trace_id: raw.trace_id,
            spans: raw.span_count,
            is_whole: !raw.root_operation_name.is_empty() && raw.orphan_span_count == 0,
        };
        Ok(answer.summaries.into_iter().map(read).collect())
    }

    /// The trace as JSON, for [`Trace::from_json`](crate::Trace::from_json) and [`Pin::new`](crate::Pin::new).
    /// `None` if Jaeger doesn't have it.
    pub fn trace(&self, trace_id: &str) -> Result<Option<Vec<u8>>, JaegerError> {
        if !is_trace_id(trace_id) {
            return Ok(None);
        }
        self.get(&format!("/api/v3/traces/{trace_id}"), TRIES)
    }

    /// The same for who asks again anyway, and has more traces to read.
    pub(crate) fn trace_now(&self, trace_id: &str) -> Result<Option<Vec<u8>>, JaegerError> {
        if !is_trace_id(trace_id) {
            return Ok(None);
        }
        self.get(&format!("/api/v3/traces/{trace_id}"), 1)
    }

    fn get(&self, path: &str, most_tries: usize) -> Result<Option<Vec<u8>>, JaegerError> {
        let mut tries = 1;
        loop {
            let stream = TcpStream::connect_timeout(&self.address, TIMEOUT)
                .map_err(|error| JaegerError::Unreachable(error.to_string()))?;
            let host = format!("{}:{}", self.host, self.address.port());
            let answer = http::get(stream, &host, path, TIMEOUT).map_err(|error| match error.kind() {
                ErrorKind::TimedOut => JaegerError::TooSlow,
                ErrorKind::FileTooLarge => JaegerError::TooLarge,
                _ => JaegerError::Unreachable(error.to_string()),
            });
            let Response { status, body } = answer?;
            match status {
                200 => return Ok(Some(body)),
                // DDEV's router also says 404, when it doesn't know this Jaeger. Only Jaeger itself does so in JSON.
                404 if body.trim_ascii_start().starts_with(b"{") => return Ok(None),
                404 => return Err(JaegerError::Unreachable("it isn’t running".to_owned())),
                // Jaeger can answer 500 for a trace whose spans are coming in at that moment.
                500.. if tries < most_tries => {
                    tries += 1;
                    std::thread::sleep(PAUSE);
                }
                502..=504 => return Err(JaegerError::Unreachable(format!("HTTP status {status}"))),
                _ => {
                    let start: String = String::from_utf8_lossy(&body).chars().take(200).collect();
                    return Err(JaegerError::Unexpected(format!("HTTP status {status}, {start}")));
                }
            }
        }
    }
}

/// The shortest period with this moment in it: Jaeger refuses one without any length.
fn moment(start: u64) -> (SystemTime, SystemTime) {
    let from = UNIX_EPOCH + Duration::from_nanos(start);
    (from, from + Duration::from_nanos(1))
}

fn is_trace_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `2026-12-25T14:00:00Z`, with as much of the second as is needed.
fn rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    let part = match since.subsec_nanos() {
        0 => String::new(),
        nanos => format!(".{nanos:09}"),
    };
    let (mut days, second) = (seconds / 86_400, seconds % 86_400);
    let is_leap = |year: u64| year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
    let mut year = 1970;
    while days >= 365 + u64::from(is_leap(year)) {
        days -= 365 + u64::from(is_leap(year));
        year += 1;
    }
    let mut month = 1;
    for length in [
        31,
        28 + u64::from(is_leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}{part}Z",
        days + 1,
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// Answers one request after another, and gives the paths that were asked.
    pub(crate) fn server(answers: Vec<&'static str>) -> (Jaeger, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let thread = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = [0; 2048];
                    let read = stream.read(&mut request).unwrap();
                    stream.write_all(answer.as_bytes()).unwrap();
                    String::from_utf8_lossy(&request[..read])
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect()
        });
        (Jaeger::at(port, "shop.test", "my shop"), thread)
    }

    /// Answers as long as someone asks, with a status and a body. Status 0 is an answer that takes too long.
    pub(crate) fn answering(mut answer: impl FnMut(&str) -> (u16, String) + Send + 'static) -> Jaeger {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut late = Vec::new();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                match answer(request.split(' ').nth(1).unwrap()) {
                    (0, _) => late.push(stream),
                    // Who asked can be gone.
                    (status, body) => _ = write!(stream, "HTTP/1.1 {status} So\r\n\r\n{body}"),
                }
            }
        });
        Jaeger::at(port, "shop.test", "my shop")
    }

    #[test]
    fn tries_again_while_a_trace_is_coming_in() {
        let (jaeger, asked) = server(vec![
            "HTTP/1.1 500 Oops\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
        ]);
        assert_eq!(jaeger.trace("ab12").unwrap().unwrap(), b"{}");
        assert_eq!(asked.join().unwrap(), ["GET /api/v3/traces/ab12 HTTP/1.1"; 2]);
    }

    #[test]
    fn a_trace_that_is_asked_for_again_anyway_is_tried_once() {
        let (jaeger, asked) = server(vec!["HTTP/1.1 500 Oops\r\n\r\n"]);
        assert!(jaeger.trace_now("ab12").is_err());
        assert_eq!(asked.join().unwrap().len(), 1);
    }

    #[test]
    fn tells_an_unknown_trace_from_a_jaeger_that_is_off() {
        let (jaeger, asked) = server(vec![
            "HTTP/1.1 404 No\r\n\r\n{\"error\":{}}",
            "HTTP/1.1 404 No\r\n\r\n404 page not found",
        ]);
        assert!(jaeger.trace("ab").unwrap().is_none());
        assert!(matches!(jaeger.trace("ab"), Err(JaegerError::Unreachable(_))));
        asked.join().unwrap();
        assert!(matches!(jaeger.trace("ab"), Err(JaegerError::Unreachable(_))));
        assert!(jaeger.trace("../services").unwrap().is_none());
    }

    #[test]
    fn asks_for_summaries_in_a_period() {
        let answer = "HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[{\"traceId\":\"ab\",\"minStartTimeUnixNano\":\"17\",\"maxEndTimeUnixNano\":\"19\",\"spanCount\":3}]}";
        let (jaeger, asked) = server(vec![answer]);
        let time = UNIX_EPOCH + Duration::from_secs(1_798_212_850);
        let found = jaeger.summaries(time, time + Duration::from_secs(60), 5).unwrap();
        assert_eq!(
            found,
            [Summary {
                trace_id: "ab".into(),
                start: 17,
                end: 19,
                spans: 3,
                is_whole: false
            }]
        );
        let asked = asked.join().unwrap().remove(0);
        assert!(asked.contains("&query.searchDepth=5 "), "{asked}");
        assert!(
            asked.contains("serviceName=my%20shop&query.startTimeMin=2026-12-25T15%3A34%3A10Z&"),
            "{asked}"
        );
    }

    /// Jaeger's answer with the own spans of requests: the trace ID, the start in milliseconds, and the path.
    fn requests(found: &[(&str, u64, &str)]) -> &'static str {
        let spans = found.iter().map(|(id, start, path)| {
            json!({ "traceId": id, "spanId": "1", "kind": 2, "startTimeUnixNano": (start * 1_000_000).to_string(),
                "attributes": [{ "key": "url.path", "value": { "stringValue": path } }] })
        });
        let spans: Vec<Value> = spans.collect();
        let answer = json!({ "result": { "spans": { "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] } } });
        format!("HTTP/1.1 200 OK\r\n\r\n{answer}").leak()
    }

    #[test]
    fn the_newest_request_is_looked_up_after_the_known_one() {
        let one = requests(&[("ab", 17, "/")]);
        let none = "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"spans\":{}}}";
        let (jaeger, asked) = server(vec![one, one, none, one]);
        assert_eq!(jaeger.newest(None).unwrap(), Some(17));
        assert_eq!(jaeger.newest(Some(17)).unwrap(), None, "no news");
        assert_eq!(jaeger.newest(Some(1_798_212_849_000)).unwrap_or(None), None);
        // A clock that was far ahead.
        assert_eq!(jaeger.newest(Some(9_000_000_000_000)).unwrap(), Some(17));
        let asked = asked.join().unwrap();
        assert!(
            asked.iter().all(|asked| asked.starts_with("GET /api/v3/spans?")),
            "only its own span: {asked:?}"
        );
        assert!(
            asked[1].contains("startTimeMin=1970-01-01T00%3A00%3A00.018000000Z"),
            "{asked:?}"
        );
        assert!(!asked[3].contains("startTimeMin=2255"), "{asked:?}");
    }

    #[test]
    fn what_php_fpm_leaves_behind_is_not_the_newest_request() {
        let command = requests(&[("cd", 19, "")]);
        let both = requests(&[("cd", 19, ""), ("ab", 17, "/")]);
        let (jaeger, asked) = server(vec![both, command]);
        assert_eq!(jaeger.newest(None).unwrap(), Some(17));
        assert_eq!(jaeger.newest(Some(17)).unwrap(), None);
        asked.join().unwrap();
    }

    #[test]
    fn says_when_jaeger_cannot_send_a_trace() {
        let (jaeger, asked) = server(vec!["HTTP/1.1 200 OK\r\nContent-Length: 433520000\r\n\r\n{"]);
        assert!(matches!(jaeger.trace("ab"), Err(JaegerError::TooLarge)));
        asked.join().unwrap();
    }

    #[test]
    fn writes_dates() {
        let date = |seconds| rfc3339(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(date(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(date(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(date(1_798_761_599), "2026-12-31T23:59:59Z");
        let (from, to) = moment(1_798_453_543_998_283_000);
        assert_eq!(rfc3339(from), "2026-12-28T10:25:43.998283000Z");
        assert_eq!(rfc3339(to), "2026-12-28T10:25:43.998283001Z");
    }
}
