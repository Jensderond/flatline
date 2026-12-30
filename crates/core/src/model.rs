//! What ran in a request: its queries, HTTP calls, templates and file lookups, read from the spans.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;

use crate::intervals::{Interval, clip, covered, hull};
use crate::sql;
use crate::trace::{Span, SpanKind, Trace};

pub(crate) struct Model<'a> {
    pub trace: &'a Trace,
    /// The request from start to end, or what has arrived of it.
    pub window: Interval,
    /// In order of their start.
    pub queries: Vec<Query<'a>>,
    pub statements: Vec<Statement<'a>>,
    pub calls: Vec<Call>,
    /// `None` when not measured, which is not the same as none.
    pub templates: Option<Vec<Template>>,
    pub files: Option<Files>,
    /// Per span: the template span it is in, if any. A template span is in itself.
    pub inside: Vec<Option<usize>>,
    /// Per span: the call to the site that did this. `None` for the page itself.
    pub site: Vec<Option<usize>>,
    /// Per span: the span that shows it as well, such as the query for its `PDO::prepare`.
    pub shown_by: Vec<Option<usize>>,
    pub roles: Vec<Role>,
    /// Per template span: its row in `templates`.
    rows: HashMap<usize, usize>,
    /// All queries and calls, in order of their start.
    work: Vec<Work>,
}

struct Work {
    span: usize,
    interval: Interval,
    /// The latest end up to here.
    last: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// Index in `queries`.
    Query(usize),
    /// Other work of the database, such as connecting.
    Database,
    Http,
    Template,
    /// The request itself, or one that a call made to another traced site.
    Request,
    Php,
}

pub(crate) struct Query<'a> {
    pub span: usize,
    pub statement: usize,
    /// As it was sent, and whether that is all of it: known, and without placeholders.
    pub text: &'a str,
    pub literal: bool,
    pub start: u64,
    pub end: u64,
    /// The query with its prepare and fetch, as far as they lie within the request.
    pub parts: Vec<Interval>,
}

impl Query<'_> {
    pub fn time(&self) -> u64 {
        covered(self.parts.clone())
    }
}

/// Whether these runs are the very same query.
pub(crate) fn are_identical(runs: &[&Query]) -> bool {
    runs.iter().all(|query| query.literal && query.text == runs[0].text)
}

pub(crate) struct Statement<'a> {
    pub normalized: String,
    /// The text of the first run.
    pub text: &'a str,
    pub schema: bool,
    /// Asks which tables there are. All of those are one finding, so no other has them.
    pub table_check: bool,
    /// Indexes in `queries`.
    pub runs: Vec<usize>,
}

pub(crate) struct Call {
    pub span: usize,
    pub method: String,
    pub url: String,
    pub host: String,
    pub path: String,
    pub status: Option<u16>,
    pub error: Option<String>,
    /// Whether curl made the span, and not a framework around it.
    pub by_curl: bool,
    pub start: u64,
    pub end: u64,
}

impl Call {
    /// A call to the machine itself is dev tooling, such as the ping of the Vite dev server.
    pub fn is_local(&self) -> bool {
        matches!(
            self.host.as_str(),
            "localhost" | "127.0.0.1" | "::1" | "0.0.0.0" | "host.docker.internal"
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Template {
    pub name: String,
    pub path: String,
    pub engine: String,
    pub kind: String,
    pub count: usize,
    /// Without the templates it renders, as the add-on measured it.
    pub self_ms: f64,
    /// `self_ms` without its queries, HTTP calls and file lookups.
    pub own_ms: f64,
    /// The same of its slowest render, as far as renders have a span of their own.
    pub slowest_ms: f64,
    pub query_ms: f64,
    pub lookups: usize,
    pub files_ms: f64,
    pub spans: Vec<usize>,
}

impl Template {
    /// Not a macro or a block, which are calls inside a template.
    pub fn is_render(&self) -> bool {
        matches!(self.kind.as_str(), "render" | "embed")
    }
}

pub(crate) struct Files {
    pub count: usize,
    pub ms: f64,
    pub distinct_paths: usize,
    pub top_paths: Vec<PathRow>,
}

#[derive(Deserialize, Debug, Clone)]
pub(crate) struct PathRow {
    pub path: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub ms: f64,
    #[serde(default)]
    pub template: Option<String>,
    /// How often each function of PHP was called for it. An empty one is a list, because PHP makes it so.
    #[serde(default)]
    functions: serde_json::Value,
}

impl PathRow {
    /// How often its content was read, and not only whether it is there.
    pub fn reads(&self) -> usize {
        const READS: [&str; 5] = ["fopen", "file_get_contents", "file", "readfile", "parse_ini_file"];
        let runs = READS.iter().filter_map(|name| self.functions.get(name)?.as_u64());
        runs.sum::<u64>() as usize
    }
}

#[derive(Deserialize)]
struct TemplateRow {
    name: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    engine: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    count: usize,
    #[serde(default)]
    self_ms: f64,
    #[serde(default)]
    files: usize,
    #[serde(default)]
    files_ms: f64,
}

/// Stands in the place of a statement that the trace doesn’t have.
pub const NOT_RECORDED: &str = "(query not recorded)";

pub(crate) fn is_database(span: &Span) -> bool {
    span.has("db.system.name") || span.has("db.system")
}

/// The same rule as in analyze.php, so that both count the same queries.
fn is_query(span: &Span) -> bool {
    let name = span.name.to_ascii_lowercase();
    is_database(span) && ["execute", "query", "exec"].iter().any(|end| name.ends_with(end))
}

fn is_template(span: &Span) -> bool {
    span.has("template.name") && span.has("template.self_ms")
}

impl<'a> Model<'a> {
    pub fn new(trace: &'a Trace) -> Self {
        let spans = &trace.spans;
        let window = match trace.root {
            Some(root) => spans[root].interval(),
            None => hull(&spans.iter().map(Span::interval).collect::<Vec<_>>()),
        };
        let mut roles: Vec<Role> = (0..spans.len()).map(|i| role(trace, i)).collect();

        let mut inside: Vec<Option<usize>> = vec![None; spans.len()];
        let mut site: Vec<Option<usize>> = vec![None; spans.len()];
        for i in trace.top_down() {
            if let Some(parent) = spans[i].parent {
                inside[i] = inside[parent];
                site[i] = if roles[parent] == Role::Http {
                    Some(parent)
                } else {
                    site[parent]
                };
            }
            if roles[i] == Role::Template && site[i].is_none() {
                inside[i] = Some(i);
            }
        }

        let mut model = Self {
            trace,
            window,
            queries: Vec::new(),
            statements: Vec::new(),
            calls: Vec::new(),
            templates: None,
            files: None,
            inside,
            site,
            shown_by: vec![None; spans.len()],
            roles: Vec::new(),
            rows: HashMap::new(),
            work: Vec::new(),
        };
        model.read_queries(&mut roles);
        model.roles = roles;
        model.read_calls();
        model.read_templates();
        model.files = read_files(trace);
        let mut last = 0;
        for (i, interval) in model.database().chain(model.http()).collect::<BTreeMap<_, _>>() {
            last = last.max(interval.1);
            model.work.push(Work {
                span: i,
                interval,
                last,
            });
        }
        model
    }

    pub fn duration(&self) -> u64 {
        (self.window.1 - self.window.0).max(1)
    }

    /// The row in `templates` of the template that a span is in.
    pub fn template_of(&self, span: usize) -> Option<&Template> {
        let row = self.rows.get(&self.inside[span]?)?;
        self.templates.as_ref()?.get(*row)
    }

    /// The runs of a statement that could be duplicates of each other: exactly the same text, asked by the same site. The
    /// page can't reuse an answer that another site got, not even when that is the same site.
    pub fn same_queries(&self, statement: usize) -> Vec<Vec<&Query<'a>>> {
        let statement = &self.statements[statement];
        let mut groups: Vec<Vec<&Query>> = Vec::new();
        if statement.schema || statement.table_check || sql::is_session(statement.text) {
            return groups;
        }
        let mut known: HashMap<(Option<usize>, &str), usize> = HashMap::new();
        for query in statement.runs.iter().map(|q| &self.queries[*q]).filter(|q| q.literal) {
            let group = *known.entry((self.site[query.span], query.text)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[group].push(query);
        }
        groups
    }

    /// Of all database work: queries, and also connecting, preparing and fetching.
    pub fn database(&self) -> impl Iterator<Item = (usize, Interval)> {
        self.with_role(|role| matches!(role, Role::Query(_) | Role::Database))
    }

    pub fn http(&self) -> impl Iterator<Item = (usize, Interval)> {
        self.with_role(|role| role == Role::Http)
    }

    fn with_role(&self, wanted: impl Fn(Role) -> bool) -> impl Iterator<Item = (usize, Interval)> {
        let spans = self.trace.spans.iter().enumerate();
        spans
            .filter(move |(i, _)| wanted(self.roles[*i]))
            .map(|(i, span)| (i, span.interval()))
    }

    fn read_queries(&mut self, roles: &mut [Role]) {
        let spans = &self.trace.spans;
        let own_text = |span: &'a Span| span.sql();
        // The index of its statement, and whether the text is literal.
        let mut texts: HashMap<&str, (usize, bool)> = HashMap::new();
        let mut statements: HashMap<String, usize> = HashMap::new();
        // Prepared statement or query → the queries that ran it.
        let mut ran: HashMap<usize, Vec<usize>> = HashMap::new();

        for (i, span) in spans.iter().enumerate().filter(|(_, span)| is_query(span)) {
            // PDOStatement::execute links to the PDO::prepare that holds the SQL.
            let text = own_text(span).or_else(|| span.links.iter().find_map(|link| own_text(&spans[*link])));
            let text = text.unwrap_or(NOT_RECORDED);
            let known = self.statements.len();
            let (statement, literal) = *texts.entry(text).or_insert_with(|| {
                let normalized = sql::normalize(text);
                let statement = *statements.entry(normalized.clone()).or_insert_with(|| {
                    self.statements.push(Statement {
                        schema: sql::is_schema(&normalized),
                        table_check: sql::is_table_check(&normalized),
                        normalized,
                        text,
                        runs: Vec::new(),
                    });
                    known
                });
                (statement, text != NOT_RECORDED && !sql::has_placeholders(text))
            });
            let query = self.queries.len();
            self.statements[statement].runs.push(query);
            ran.entry(i).or_default().push(query);
            for link in &span.links {
                ran.entry(*link).or_default().push(query);
            }
            roles[i] = Role::Query(query);
            self.queries.push(Query {
                span: i,
                statement,
                text,
                literal,
                start: span.start,
                end: span.end,
                parts: clip([span.interval()], self.window),
            });
        }

        // What belongs to a query: its prepare, its fetches, and a span around all of it from the framework.
        for (i, span) in spans.iter().enumerate().filter(|(i, _)| roles[*i] == Role::Database) {
            let linked = span.links.iter().find_map(|link| ran.get(link));
            let owner = if let Some(queries) = ran.get(&i) {
                queries.first().copied()
            } else if let Some(queries) = linked {
                queries
                    .iter()
                    .rev()
                    .find(|q| self.queries[**q].start <= span.start)
                    .or(queries.first())
                    .copied()
            } else {
                None
            };
            if let Some(owner) = owner {
                let part = clip([span.interval()], self.window);
                self.queries[owner].parts.extend(part);
                self.shown_by[i] = Some(self.queries[owner].span);
            } else if let Some(text) = own_text(span) {
                let first = self.queries.partition_point(|q| q.start < span.start);
                let within = self.queries[first..].iter().take_while(|q| q.start <= span.end);
                let owner = within.into_iter().find(|q| {
                    q.end <= span.end && texts.get(text).map(|(statement, _)| *statement) == Some(q.statement)
                });
                self.shown_by[i] = owner.map(|q| q.span);
            }
        }
    }

    fn read_calls(&mut self) {
        for (i, _) in self.http().collect::<Vec<_>>() {
            let call = read_call(i, &self.trace.spans[i]);
            // Laravel's HTTP client and curl below it each make a span for the same call. curl knows more.
            let twin = self.calls.iter_mut().rev().find(|outer| {
                outer.by_curl != call.by_curl
                    && outer.start <= call.start
                    && call.end <= outer.end
                    && (&outer.method, &outer.host, &outer.path) == (&call.method, &call.host, &call.path)
            });
            match twin {
                Some(outer) => {
                    self.shown_by[i] = Some(outer.span);
                    outer.url = call.url;
                    outer.status = outer.status.or(call.status);
                    outer.error = call.error.or(outer.error.take());
                }
                None => self.calls.push(call),
            }
        }
    }

    fn read_templates(&mut self) {
        let root = self.trace.root.map(|root| &self.trace.spans[root]);
        let summary = root
            .filter(|root| measures(root, "templates"))
            .map(|root| json_rows::<TemplateRow>(root, "template.summary"));
        let spans: Vec<usize> = (0..self.roles.len())
            .filter(|i| self.roles[*i] == Role::Template && self.site[*i].is_none())
            .collect();
        if summary.is_none() && (root.is_some() || spans.is_empty()) {
            return;
        }

        // The summary has exact totals, but a limited number of rows. The spans have the rest.
        let mut rows: Vec<Template> = summary.unwrap_or_default().into_iter().map(Template::from).collect();
        let from_summary = rows.len();
        let mut known: HashMap<(String, String, String), usize> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| ((row.engine.clone(), row.kind.clone(), row.name.clone()), i))
            .collect();
        for i in spans {
            let span = &self.trace.spans[i];
            let text = |key| span.text(key).unwrap_or_default().to_owned();
            let key = (text("template.engine"), text("template.kind"), text("template.name"));
            let row = *known.entry(key).or_insert_with_key(|(engine, kind, name)| {
                rows.push(Template {
                    name: name.clone(),
                    path: String::new(),
                    engine: engine.clone(),
                    kind: kind.clone(),
                    count: 0,
                    self_ms: 0.0,
                    own_ms: 0.0,
                    slowest_ms: 0.0,
                    query_ms: 0.0,
                    lookups: 0,
                    files_ms: 0.0,
                    spans: Vec::new(),
                });
                rows.len() - 1
            });
            let template = &mut rows[row];
            template.spans.push(i);
            self.rows.insert(i, row);
            if row >= from_summary {
                template.count += calls_of(span);
                template.self_ms += span.amount("template.self_ms");
                template.lookups += span.amount("file.count") as usize;
                template.files_ms += span.amount("file.ms");
            }
        }

        // Per template span: the queries and calls in it.
        let mut queries: HashMap<usize, Vec<Interval>> = HashMap::new();
        let mut waits: HashMap<usize, Vec<Interval>> = HashMap::new();
        for (span, interval) in self.database() {
            let Some(template) = self.inside[span] else { continue };
            queries.entry(template).or_default().push(interval);
            waits.entry(template).or_default().push(interval);
        }
        for (span, interval) in self.http() {
            let Some(template) = self.inside[span] else { continue };
            waits.entry(template).or_default().push(interval);
        }
        let all = |of: &HashMap<usize, Vec<Interval>>, spans: &[usize]| {
            let intervals = spans.iter().filter_map(|span| of.get(span)).flatten().copied();
            covered(intervals.collect()) as f64 / 1e6
        };
        for template in &mut rows {
            template.query_ms = all(&queries, &template.spans);
            template.own_ms = (template.self_ms - all(&waits, &template.spans) - template.files_ms).max(0.0);
            for i in &template.spans {
                let span = &self.trace.spans[*i];
                let own = span.amount("template.self_ms") - all(&waits, &[*i]) - span.amount("file.ms");
                template.slowest_ms = template.slowest_ms.max(own / calls_of(span) as f64);
            }
        }
        self.templates = Some(rows);
    }

    /// How much of these stretches is not also taken by other queries or calls. That is what goes away without
    /// the spans in `own`: what runs at the same time still takes its time.
    pub fn time_alone(&self, own: &HashSet<usize>, stretches: Vec<Interval>) -> u64 {
        let mut around: HashSet<usize> = HashSet::new();
        for span in own.iter().filter(|span| self.site[**span].is_some()) {
            let mut at = self.trace.spans[*span].parent;
            while let Some(parent) = at.filter(|parent| around.insert(*parent)) {
                at = self.trace.spans[parent].parent;
            }
        }
        // Part of the same work: its other spans, the call it is in, and what a called site does for it.
        let same_work = |span: usize| {
            let mut calls = std::iter::successors(self.site[span], |call| self.site[*call]);
            own.contains(&self.shown_by[span].unwrap_or(span))
                || around.contains(&span)
                || calls.any(|call| own.contains(&call))
        };
        let stretches = clip(stretches, self.window);
        let (start, end) = hull(&stretches);
        let before_end = self.work.partition_point(|work| work.interval.0 < end);
        let from_start = self.work.partition_point(|work| work.last <= start);
        let overlapping = self.work[..before_end].iter().skip(from_start);
        let others = overlapping
            .filter(|work| !same_work(work.span))
            .map(|work| work.interval);
        let others = clip(others, (start, end));
        covered(others.iter().chain(&stretches).copied().collect()) - covered(others)
    }

    /// Time in templates and in their file lookups, each without what runs inside it.
    pub fn template_time(&self) -> Option<(f64, f64)> {
        let rows = self.templates.as_ref()?;
        let in_spans: f64 = self.rows.keys().map(|i| self.trace.spans[*i].amount("file.ms")).sum();
        let files = rows.iter().map(|row| row.files_ms).sum::<f64>().max(in_spans);
        let total = match self.trace.root {
            Some(root) => self.trace.spans[root].amount("template.total_ms"),
            None => rows.iter().map(|row| row.self_ms).sum(),
        };
        let within = |work: Vec<(usize, Interval)>| work.into_iter().filter(|(i, _)| self.inside[*i].is_some());
        let busy = within(self.database().collect())
            .chain(within(self.http().collect()))
            .map(|(_, interval)| interval);
        Some((
            (total - covered(clip(busy, self.window)) as f64 / 1e6 - files).max(0.0),
            files,
        ))
    }
}

/// A shared span stands for several renders.
pub(crate) fn calls_of(span: &Span) -> usize {
    (span.amount("template.calls") as usize).max(1)
}

fn role(trace: &Trace, i: usize) -> Role {
    let span = &trace.spans[i];
    if is_database(span) {
        Role::Database
    } else if Some(i) == trace.root || span.kind == SpanKind::Server {
        Role::Request
    } else if span.kind == SpanKind::Client && (span.has("url.full") || span.has("http.request.method")) {
        Role::Http
    } else if is_template(span) {
        Role::Template
    } else {
        Role::Php
    }
}

fn read_call(i: usize, span: &Span) -> Call {
    let url = span.url().unwrap_or(&span.name).to_owned();
    let (host, path) = host_and_path(&url);
    let status = span.number("http.response.status_code").map(|code| code as u16);
    let refused = status.filter(|code| *code >= 400).map(|code| format!("status {code}"));
    let message = (span.failed && refused.is_none()).then(|| {
        if span.message.is_empty() {
            "an error".to_owned()
        } else {
            span.message.clone()
        }
    });
    Call {
        span: i,
        method: span.text("http.request.method").unwrap_or("GET").to_owned(),
        url,
        host,
        path,
        status,
        error: refused.or(message),
        by_curl: span
            .text("code.function.name")
            .is_some_and(|name| name.starts_with("curl")),
        start: span.start,
        end: span.end,
    }
}

/// `https://user@host:8080/path?query` → `host` and `/path`.
fn host_and_path(url: &str) -> (String, String) {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(v6),
        None => authority.split(':').next().unwrap_or(authority),
    };
    (
        host.to_ascii_lowercase(),
        path.split(['?', '#']).next().unwrap_or(path).to_owned(),
    )
}

fn measures(root: &Span, part: &str) -> bool {
    root.text("insights.parts")
        .is_some_and(|parts| parts.split(',').any(|p| p.trim() == part))
}

/// The rows of a JSON attribute. A row that can't be read is left out.
fn json_rows<T: for<'de> Deserialize<'de>>(span: &Span, key: &str) -> Vec<T> {
    let rows: Vec<serde_json::Value> = span
        .text(key)
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    rows.into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}

fn read_files(trace: &Trace) -> Option<Files> {
    let root = &trace.spans[trace.root?];
    measures(root, "files").then(|| Files {
        count: root.amount("file.count") as usize,
        ms: root.amount("file.ms"),
        distinct_paths: root.amount("file.path_count") as usize,
        top_paths: json_rows(root, "file.top_paths"),
    })
}

impl From<TemplateRow> for Template {
    fn from(row: TemplateRow) -> Self {
        Self {
            name: row.name,
            path: row.path.unwrap_or_default(),
            engine: row.engine,
            kind: row.kind,
            count: row.count,
            self_ms: row.self_ms.max(0.0),
            own_ms: 0.0,
            slowest_ms: 0.0,
            query_ms: 0.0,
            lookups: row.files,
            files_ms: row.files_ms.max(0.0),
            spans: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::host_and_path;

    #[test]
    fn reads_urls() {
        let read = |url| {
            let (host, path) = host_and_path(url);
            format!("{host} {path}")
        };
        assert_eq!(read("https://me:pw@Example.com:8080/a/b?c=/d"), "example.com /a/b");
        assert_eq!(read("http://[::1]:5173/@vite/client"), "::1 /@vite/client");
        assert_eq!(read("http://web"), "web ");
        assert_eq!(read(""), " ");
    }
}
