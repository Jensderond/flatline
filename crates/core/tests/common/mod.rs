//! Makes up traces in the format of the ddev-otel-apm add-on. All names and figures are invented.
#![allow(dead_code)] // every test file uses a part of it

use flatline_core::{Analysis, Finding, Framework, Kind, Site, Trace, compare};
use serde_json::{Value, json};

pub const START: u64 = 1_790_000_000_000_000_000;

#[derive(Clone)]
struct Path {
    path: String,
    count: usize,
    ms: f64,
    reads: usize,
    template: String,
}

/// Plays a request: time only passes in the calls that say so, all in milliseconds.
pub struct Request {
    now: f64,
    spans: Vec<Value>,
    open: Vec<Open>,
    summary: Vec<TemplateRow>,
    paths: Vec<Path>,
    pub method: &'static str,
    pub path: String,
    /// Empty: the trace doesn't say.
    pub host: String,
    pub status: u16,
    pub insights: bool,
    pub unmeasured: usize,
    /// The size of the answer and its `Content-Type`. `None`: an older add-on, that doesn't send them.
    pub answer: Option<(u64, &'static str)>,
}

struct Open {
    id: String,
    template: Option<TemplateRow>,
}

#[derive(Clone, Default)]
struct TemplateRow {
    name: String,
    count: usize,
    self_ms: f64,
    files: usize,
    files_ms: f64,
}

pub fn request(play: impl FnOnce(&mut Request)) -> Request {
    let mut request = Request {
        now: 0.0,
        spans: Vec::new(),
        open: vec![Open {
            id: id(0),
            template: None,
        }],
        summary: Vec::new(),
        paths: Vec::new(),
        method: "GET",
        path: "/yarn".into(),
        host: String::new(),
        status: 200,
        insights: true,
        unmeasured: 0,
        answer: None,
    };
    play(&mut request);
    request
}

fn id(n: usize) -> String {
    format!("{:016x}", n + 1)
}

pub fn nanoseconds(ms: f64) -> String {
    (START as i64 + (ms * 1e6).round() as i64).to_string()
}

pub fn attributes(pairs: &[(&str, Value)]) -> Value {
    let value = |value: &Value| match value {
        Value::String(text) => json!({ "stringValue": text }),
        Value::Number(number) if number.is_f64() => json!({ "doubleValue": number }),
        number => json!({ "intValue": number.to_string() }),
    };
    pairs
        .iter()
        .map(|(key, v)| json!({ "key": key, "value": value(v) }))
        .collect()
}

impl Request {
    pub fn now(&self) -> f64 {
        self.now
    }

    /// PHP works, in the template that is open or else outside templates.
    pub fn php(&mut self, ms: f64) {
        self.now += ms;
        if let Some(row) = self.open.iter_mut().rev().find_map(|open| open.template.as_mut()) {
            row.self_ms += ms;
        }
    }

    /// Any span, that ends now.
    pub fn span(&mut self, name: &str, kind: u8, start: f64, pairs: &[(&str, Value)]) -> usize {
        let n = self.spans.len() + 1;
        self.spans.push(json!({
            "traceId": "5f", "spanId": id(n), "parentSpanId": self.open.last().unwrap().id, "flags": 257,
            "name": name, "kind": kind, "startTimeUnixNano": nanoseconds(start), "endTimeUnixNano": nanoseconds(self.now),
            "attributes": attributes(pairs), "status": {},
        }));
        n - 1
    }

    /// The JSON of a span, to change it.
    pub fn edit(&mut self, span: usize) -> &mut Value {
        &mut self.spans[span]
    }

    /// One query that needs no preparing.
    pub fn query(&mut self, sql: &str, ms: f64) -> usize {
        let start = self.now;
        self.php(ms);
        self.span(
            "PDO::query",
            3,
            start,
            &[("db.system.name", json!("mysql")), ("db.query.text", json!(sql))],
        )
    }

    /// PDO's prepare, execute and fetch. Only the first holds the SQL, the others link to it.
    pub fn prepared(&mut self, sql: &str, prepare: f64, execute: f64, fetch: f64) {
        let link = json!([{ "traceId": "5f", "spanId": id(self.spans.len() + 1) }]);
        let start = self.now;
        self.php(prepare);
        self.span(
            "PDO::prepare",
            3,
            start,
            &[("db.system.name", json!("mysql")), ("db.query.text", json!(sql))],
        );
        for (name, ms) in [("PDOStatement::execute", execute), ("PDOStatement::fetchAll", fetch)] {
            let start = self.now;
            self.php(ms);
            let span = self.span(name, 3, start, &[("db.system.name", json!("mysql"))]);
            self.edit(span)["links"] = link.clone();
        }
    }

    pub fn http(&mut self, url: &str, ms: f64, status: Option<u16>) -> usize {
        let start = self.now;
        self.php(ms);
        let mut pairs = vec![("http.request.method", json!("GET")), ("url.full", json!(url))];
        pairs.extend(status.map(|status| ("http.response.status_code", json!(status))));
        self.span("GET", 3, start, &pairs)
    }

    pub fn fail(&mut self, span: usize, message: &str) {
        self.spans[span]["status"] = json!({ "code": 2, "message": message });
    }

    pub fn template(&mut self, name: &str, play: impl FnOnce(&mut Self)) {
        let start = self.now;
        let span = self.span(&format!("twig {name}"), 1, start, &[]);
        self.open.push(Open {
            id: id(span + 1),
            template: Some(TemplateRow {
                name: name.into(),
                count: 1,
                ..Default::default()
            }),
        });
        play(self);
        let row = self.open.pop().unwrap().template.unwrap();
        if self.insights {
            let mut pairs = vec![
                ("template.name", json!(name)),
                ("template.engine", json!("twig")),
                ("template.kind", json!("render")),
                ("template.self_ms", json!(row.self_ms)),
            ];
            if row.files > 0 {
                pairs.extend([("file.count", json!(row.files)), ("file.ms", json!(row.files_ms))]);
            }
            self.spans[span]["attributes"] = attributes(&pairs);
            self.spans[span]["endTimeUnixNano"] = json!(nanoseconds(self.now));
        }
        match self.summary.iter_mut().find(|known| known.name == name) {
            Some(known) => {
                known.count += 1;
                known.self_ms += row.self_ms;
                known.files += row.files;
                known.files_ms += row.files_ms;
            }
            None => self.summary.push(row),
        }
    }

    /// Leaves a template out of the summary of the page.
    pub fn forget(&mut self, template: &str) {
        self.summary.retain(|row| row.name != template);
    }

    pub fn lookups(&mut self, path: &str, count: usize, ms: f64) {
        self.php(ms);
        let mut template = None;
        if let Some(row) = self.open.iter_mut().rev().find_map(|open| open.template.as_mut()) {
            row.files += count;
            row.files_ms += ms;
            template = Some(row.name.clone());
        }
        match self.paths.iter_mut().find(|row| row.path == path) {
            Some(row) => {
                row.count += count;
                row.ms += ms;
            }
            None => self.paths.push(Path {
                path: path.into(),
                count,
                ms,
                reads: 0,
                template: template.unwrap_or_default(),
            }),
        }
    }

    /// Looks up whether a file is there and reads it, this many times.
    pub fn reads(&mut self, path: &str, times: usize, ms: f64) {
        self.lookups(path, 2 * times, ms);
        if let Some(row) = self.paths.iter_mut().find(|row| row.path == path) {
            row.reads += times;
        }
    }

    /// All spans, with the request's own span last, because that one ends last.
    pub fn spans(&self) -> Vec<Value> {
        let mut pairs = vec![
            ("http.request.method", json!(self.method)),
            ("url.path", json!(self.path.split('?').next())),
            ("url.full", json!(format!("https://shop.test{}", self.path))),
            ("http.response.status_code", json!(self.status)),
        ];
        if !self.host.is_empty() {
            pairs.push(("server.address", json!(self.host)));
        }
        if let Some((bytes, _)) = self.answer {
            pairs.push(("http.response.body.size", json!(bytes)));
        }
        if self.insights {
            let mut paths = self.paths.clone();
            paths.sort_by_key(|row| std::cmp::Reverse(row.count));
            let paths: Vec<Value> = paths
                .iter()
                .map(|row| {
                    // PHP writes an empty array as a list.
                    let functions = match row.reads {
                        0 => json!([]),
                        reads => json!({ "is_file": row.count - reads, "file_get_contents": reads }),
                    };
                    let mut value =
                        json!({ "path": row.path, "count": row.count, "ms": row.ms, "functions": functions });
                    if !row.template.is_empty() {
                        value["template"] = json!(row.template);
                    }
                    value
                })
                .collect();
            let rows: Vec<Value> = self
                .summary
                .iter()
                .map(|row| {
                    json!({ "name": row.name, "path": format!("templates/{}", row.name), "engine": "twig", "kind": "render",
                        "count": row.count, "self_ms": row.self_ms, "files": row.files, "files_ms": row.files_ms })
                })
                .collect();
            pairs.extend([
                ("insights.parts", json!("templates,files")),
                (
                    "template.count",
                    json!(self.summary.iter().map(|row| row.count).sum::<usize>()),
                ),
                (
                    "template.total_ms",
                    json!(self.summary.iter().map(|row| row.self_ms).sum::<f64>()),
                ),
                ("template.unmeasured", json!(self.unmeasured)),
                ("template.summary", json!(Value::from(rows).to_string())),
                (
                    "file.count",
                    json!(self.paths.iter().map(|row| row.count).sum::<usize>()),
                ),
                ("file.ms", json!(self.paths.iter().map(|row| row.ms).sum::<f64>())),
                ("file.path_count", json!(self.paths.len())),
                ("file.top_paths", json!(Value::from(paths).to_string())),
            ]);
        }
        let mut spans = self.spans.clone();
        spans.push(json!({
            "traceId": "5f", "spanId": id(0), "parentSpanId": "", "flags": 257, "name": format!("{} {}", self.method, self.path),
            "kind": 2, "startTimeUnixNano": nanoseconds(0.0), "endTimeUnixNano": nanoseconds(self.now),
            "attributes": attributes(&pairs), "status": {},
        }));
        if let (Some((_, kind)), Some(root)) = (self.answer, spans.last_mut()) {
            // A header is a list.
            let value = json!({ "arrayValue": { "values": [{ "stringValue": kind }] } });
            let all = root["attributes"].as_array_mut().unwrap();
            all.push(json!({ "key": "http.response.header.content-type", "value": value }));
        }
        spans
    }

    pub fn json(&self) -> Vec<u8> {
        answer(&self.spans())
    }

    pub fn trace(&self) -> Trace {
        Trace::from_json(&self.json()).unwrap()
    }

    pub fn analyze(&self) -> Analysis {
        self.analyze_as(Framework::Craft)
    }

    pub fn analyze_as(&self, framework: Framework) -> Analysis {
        Analysis::new(&self.trace(), &site(framework))
    }
}

pub fn site(framework: Framework) -> Site {
    Site {
        name: "loom".into(),
        framework,
    }
}

/// As Jaeger answers it.
pub fn answer(spans: &[Value]) -> Vec<u8> {
    json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] } })
        .to_string()
        .into_bytes()
}

pub fn kinds(analysis: &Analysis) -> Vec<Kind> {
    analysis.findings.iter().map(|finding| finding.kind).collect()
}

pub fn only(analysis: &Analysis) -> &Finding {
    assert_eq!(analysis.findings.len(), 1, "{:?}", kinds(analysis));
    &analysis.findings[0]
}

pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.001
}

/// A page like that of a large Craft site: a list whose items each run queries, with other work around it.
pub fn large(spans: usize) -> Request {
    request(|r| {
        r.php(30.0);
        r.template("layout.twig", |r| {
            let mut item = 0;
            while r.spans.len() + 8 < spans {
                r.template(&format!("part-{}.twig", item % 40), |r| {
                    r.prepared(
                        &format!(
                            "select `t{0}`.`id`, `t{0}`.`title` from `t{0}` where `id` = :qp0 limit 1",
                            item % 60
                        ),
                        0.01,
                        0.05,
                        0.01,
                    );
                    r.prepared(
                        "insert into `queue` (`channel`, `job`) values (:qp0, :qp1)",
                        0.01,
                        0.04,
                        0.01,
                    );
                    r.lookups(&format!("storage/{}.txt", item % 90), 3, 0.01);
                    r.php(0.05);
                });
                item += 1;
            }
        });
        r.php(5.0);
    })
}

/// What is said: the headline, the summary, and `what kind pinned>now` for each row, with `!` when it is red.
pub fn said(pinned: &Request, now: &Request) -> (String, String, Vec<String>) {
    let (pinned, now) = (pinned.analyze(), now.analyze());
    let result = compare(&pinned, &now);
    let rows = result.changes.iter().map(|change| {
        let current = change.current.first().map(|i| &now.findings[*i]);
        let finding = current.unwrap_or_else(|| &pinned.findings[change.pinned[0]]);
        let ms = |ms: Option<f64>| ms.map_or("-".to_owned(), |ms| format!("{ms:.0}"));
        format!(
            "{:?}{} {} {}>{}",
            change.what,
            if change.alarm { "!" } else { "" },
            finding.kind.label(),
            ms(change.pinned_ms),
            ms(change.current_ms)
        )
    });
    let rows = rows.collect();
    (result.headline, result.summary, rows)
}
