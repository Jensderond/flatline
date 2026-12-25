//! The query API of a project's own Jaeger, over plain HTTP on 127.0.0.1.

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;

use crate::http::{self, Response};
use crate::project::Project;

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
}

/// A trace in short, without its spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub trace_id: String,
    /// Nanoseconds since 1970.
    pub start: u64,
    pub spans: usize,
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
    span_count: usize,
}

const TRIES: usize = 5;
const PAUSE: Duration = Duration::from_millis(300);
/// For a whole answer.
const TIMEOUT: Duration = Duration::from_secs(5);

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

    /// Traces that started in this period, newest first. Jaeger reads every span of each, so keep the period short.
    /// With `longer_than` only traces with a span of at least that length: those Jaeger picks out quickly.
    pub fn summaries(
        &self,
        from: SystemTime,
        to: SystemTime,
        limit: usize,
        longer_than: Option<Duration>,
    ) -> Result<Vec<Summary>, JaegerError> {
        let length = longer_than
            .map(|length| format!("&query.durationMin={}s", length.as_secs()))
            .unwrap_or_default();
        let path = format!(
            "/api/v3/trace-summaries?query.serviceName={}&query.startTimeMin={}&query.startTimeMax={}&query.searchDepth={limit}{length}",
            http::encode(&self.service),
            http::encode(&rfc3339(from)),
            http::encode(&rfc3339(to)),
        );
        let Some(body) = self.get(&path, TRIES)? else {
            return Ok(Vec::new());
        };
        let answer: Summaries =
            serde_json::from_slice(&body).map_err(|error| JaegerError::Unexpected(error.to_string()))?;
        let read = |raw: RawSummary| Summary {
            start: raw
                .min_start_time_unix_nano
                .as_u64()
                .or_else(|| raw.min_start_time_unix_nano.as_str()?.parse().ok())
                .unwrap_or(0),
            trace_id: raw.trace_id,
            spans: raw.span_count,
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
            let Response { status, body } = self
                .get_once(path)
                .map_err(|error| JaegerError::Unreachable(error.to_string()))?;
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

    fn get_once(&self, path: &str) -> std::io::Result<Response> {
        let stream = TcpStream::connect_timeout(&self.address, TIMEOUT)?;
        http::get(stream, &format!("{}:{}", self.host, self.address.port()), path, TIMEOUT)
    }
}

fn is_trace_id(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `2026-12-25T14:00:00Z`.
fn rfc3339(time: SystemTime) -> String {
    let seconds = time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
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
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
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
        let answer = "HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[{\"traceId\":\"ab\",\"minStartTimeUnixNano\":\"17\",\"spanCount\":3}]}";
        let (jaeger, asked) = server(vec![answer]);
        let time = UNIX_EPOCH + Duration::from_secs(1_798_212_850);
        let found = jaeger
            .summaries(time, time + Duration::from_secs(60), 5, Some(Duration::from_secs(25)))
            .unwrap();
        assert_eq!(
            found,
            [Summary {
                trace_id: "ab".into(),
                start: 17,
                spans: 3
            }]
        );
        let asked = asked.join().unwrap().remove(0);
        assert!(asked.contains("&query.searchDepth=5&query.durationMin=25s "), "{asked}");
        assert!(
            asked.contains("serviceName=my%20shop&query.startTimeMin=2026-12-25T15%3A34%3A10Z&"),
            "{asked}"
        );
    }

    #[test]
    fn writes_dates() {
        let date = |seconds| rfc3339(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(date(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(date(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(date(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
