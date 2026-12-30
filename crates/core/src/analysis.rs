//! One request, analysed: everything a screen needs, ready to send to a browser.

use serde::{Deserialize, Serialize};

use crate::compare::same_page;
use crate::finding::{Finding, Group, Kind, Range};
use crate::findings::{relative, unmeasured};
use crate::intervals::{clip, covered, merge, ms};
use crate::model::{Model, Role};
use crate::secrets::masked;
use crate::site::Site;
use crate::texts;
use crate::trace::Trace;
use crate::tree::{self, Beat, Tree};
use crate::{findings, groups, limits};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    pub request: Request,
    pub totals: Totals,
    pub layers: Vec<LayerTime>,
    pub heartbeat: Heartbeat,
    /// Most important first.
    pub findings: Vec<Finding>,
    /// What stayed just under the limits, so that half of a finding can be left in it. Only to compare with: it has no texts.
    pub near: Vec<Finding>,
    /// Findings to show together.
    pub groups: Vec<Group>,
    /// What was checked, for a request without findings.
    pub checks: Vec<Check>,
    /// The templates that took the most time of their own, most first. `None` when not measured.
    #[serde(default)]
    pub templates: Option<Vec<TemplateTime>>,
    pub tree: Tree,
    /// Set when the trace has too many spans to read. Then there are only the request, its duration and
    /// `totals.spans`, of which this says what it is worth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_large: Option<SpanCount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanCount {
    Exact,
    /// It was still growing when it was counted.
    AtLeast,
    /// Jaeger needs too long to count them.
    Unknown,
}

/// What is known of a trace that is too large to read.
#[derive(Debug, Clone)]
pub struct Outline {
    pub trace_id: String,
    /// Nanoseconds since 1970, like `end`.
    pub start: u64,
    pub end: u64,
    pub spans: usize,
    pub count: SpanCount,
    /// Only the request's own span. `None` while the request runs.
    pub request: Option<Trace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub trace_id: String,
    /// Empty when the trace doesn't say.
    pub method: String,
    /// Without its port. `None` when the trace doesn't say.
    #[serde(default)]
    pub host: Option<String>,
    pub path: String,
    /// What comes after the `?`, without values that look like a secret.
    pub query: Option<String>,
    pub status: Option<u16>,
    /// Milliseconds since 1970.
    pub started_at_ms: u64,
    /// Whether this is a page that someone opened, and not something in the background.
    pub page_load: bool,
    /// Spans are missing: the trace is still coming in, or the request broke off.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub duration_ms: f64,
    pub without_http_ms: f64,
    /// All work of the database, connecting and fetching included.
    pub database_ms: f64,
    pub queries: usize,
    /// How many of those ask for the structure of tables, which mostly only happens in development.
    #[serde(default)]
    pub schema_queries: usize,
    pub spans: usize,
    /// `None` when not measured, which is not the same as 0.
    pub templates: Option<TemplateTotals>,
    pub files: Option<FileTotals>,
    /// `None` when the trace doesn't say, as with older versions of the add-on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

/// What the browser got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// Of the body, before compression.
    pub bytes: u64,
    pub html: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateTotals {
    pub renders: usize,
    /// With the queries, HTTP calls and file lookups in them.
    pub total_ms: f64,
    /// Renders that couldn't be measured apart. They aren't in `renders`; their time is in the template that started them.
    pub unmeasured: usize,
}

/// Everything that one template did in this request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateTime {
    pub name: String,
    /// `render`, `embed`, `macro` or `block`.
    pub part: String,
    pub count: usize,
    /// Without its queries, HTTP calls and file lookups, and without the templates it renders.
    pub own_ms: f64,
    /// Its own queries.
    pub query_ms: f64,
    pub lookups: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileTotals {
    pub lookups: usize,
    pub ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Database,
    Templates,
    Files,
    Http,
    /// PHP outside the other four, and everything that wasn't measured.
    Php,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerTime {
    pub layer: Layer,
    /// `None` when not measured.
    pub time: Option<LayerShare>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayerShare {
    pub ms: f64,
    /// Whole percentages. Together the layers are always 100.
    pub percent: u32,
}

/// How much starts at each moment. The request is cut into `starts.len()` equal pieces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    /// Queries, templates and HTTP calls that start in each piece.
    pub starts: Vec<u32>,
    /// The same for what only happens in development, which isn't in `starts`.
    pub dev_starts: Vec<u32>,
    /// PHP waits for one query or call.
    pub waits: Vec<Range>,
    /// Nothing was measured.
    pub gaps: Vec<Range>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub what: String,
    pub limit: String,
    pub this_request: String,
}

/// One row of the list of findings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ListItem<'a> {
    Finding(&'a Finding),
    /// The findings of a group come right after it.
    Group(&'a Group),
}

impl Analysis {
    pub fn new(trace: &Trace, site: &Site) -> Self {
        let model = Model::new(trace);
        let (tree, tree_index) = tree::build(&model);
        let (found, near) = findings::find(&model, &tree_index);
        let groups = groups::find(&model, &found);
        let company: Vec<bool> = found.iter().map(|found| found.has_company).collect();
        let mut findings: Vec<Finding> = found.into_iter().map(|found| found.finding).collect();
        let request = trace.request();
        let totals = totals(&model);
        let lookups_outside = model.template_time().map_or(0.0, |(_, inside)| {
            totals.files.as_ref().map_or(0.0, |files| files.ms - inside)
        });
        let context = texts::Context {
            request: &request,
            totals: &totals,
            site,
            lookups_outside_ms: lookups_outside,
            files: None,
            has_company: false,
        };
        texts::write(&mut findings, &groups, &company, &context);
        Self {
            layers: layers(&model),
            heartbeat: heartbeat(&model),
            checks: texts::checks(&model, &totals),
            request,
            totals,
            findings,
            near,
            groups,
            templates: slowest_templates(&model),
            tree,
            too_large: None,
        }
    }

    /// The heartbeat of a part of the request, in as many pieces as that of the whole.
    pub fn heartbeat_in(&self, part: Range) -> Heartbeat {
        let mut beat = Heartbeat {
            starts: vec![0; limits::HEARTBEAT_POINTS],
            dev_starts: vec![0; limits::HEARTBEAT_POINTS],
            waits: self.heartbeat.waits.clone(),
            gaps: self.heartbeat.gaps.clone(),
        };
        for span in &self.tree.spans {
            let layer = self.tree.works[span.work as usize].layer;
            let is_in = part.start_ms <= span.start_ms && span.start_ms <= part.end_ms;
            let points = match (layer, span.beat) {
                (Layer::Php | Layer::Files, _) | (_, Beat::Silent) => continue,
                _ if !is_in => continue,
                (_, Beat::Loud) => &mut beat.starts,
                (_, Beat::Dev) => &mut beat.dev_starts,
            };
            points[point((span.start_ms - part.start_ms) / (part.end_ms - part.start_ms))] += 1;
        }
        beat
    }

    /// Of a trace that is too large to read: which request it is, and how long it took.
    pub fn too_large(outline: &Outline) -> Self {
        let request = outline.request.as_ref().map(Trace::request);
        let mut request = request.unwrap_or_else(|| Request {
            trace_id: outline.trace_id.clone(),
            method: String::new(),
            host: None,
            path: String::new(),
            query: None,
            status: None,
            started_at_ms: outline.start / 1_000_000,
            page_load: false,
            partial: true,
        });
        request.trace_id.clone_from(&outline.trace_id);
        let (start, end) = match &outline.request {
            Some(trace) => trace
                .root
                .map_or((outline.start, outline.end), |root| trace.spans[root].interval()),
            None => (outline.start, outline.end),
        };
        let duration_ms = ms(end.saturating_sub(start).max(1));
        let layers = [Layer::Database, Layer::Templates, Layer::Files, Layer::Http, Layer::Php];
        Self {
            request,
            totals: Totals {
                duration_ms,
                without_http_ms: duration_ms,
                database_ms: 0.0,
                queries: 0,
                schema_queries: 0,
                spans: outline.spans,
                templates: None,
                files: None,
                answer: None,
            },
            layers: layers.map(|layer| LayerTime { layer, time: None }).to_vec(),
            heartbeat: Heartbeat {
                starts: vec![0; limits::HEARTBEAT_POINTS],
                dev_starts: vec![0; limits::HEARTBEAT_POINTS],
                waits: Vec::new(),
                gaps: vec![Range {
                    start_ms: 0.0,
                    end_ms: duration_ms,
                }],
            },
            findings: Vec::new(),
            near: Vec::new(),
            groups: Vec::new(),
            checks: Vec::new(),
            templates: None,
            tree: Tree {
                spans: Vec::new(),
                works: Vec::new(),
                request: None,
                duration_ms,
                templates_without_span: 0,
            },
            too_large: Some(outline.count),
        }
    }

    /// The findings as a list, ranked, with the groups in it.
    pub fn list(&self) -> Vec<ListItem<'_>> {
        let group_of = |i: usize| self.groups.iter().find(|group| group.findings.contains(&i));
        let mut order: Vec<usize> = (0..self.findings.len()).collect();
        let rank = |i: usize| {
            let finding = &self.findings[i];
            (
                finding.kind != Kind::Error,
                finding.dev,
                group_of(i).map_or(finding.cost_ms, |group| group.cost_ms),
            )
        };
        order.sort_by(|a, b| {
            let (a, b) = (rank(*a), rank(*b));
            (a.0, a.1).cmp(&(b.0, b.1)).then(b.2.total_cmp(&a.2))
        });
        let mut items = Vec::new();
        for i in order {
            match group_of(i) {
                None => items.push(ListItem::Finding(&self.findings[i])),
                Some(group) if !items.contains(&ListItem::Group(group)) => {
                    items.push(ListItem::Group(group));
                    items.extend(group.findings.iter().map(|i| ListItem::Finding(&self.findings[*i])));
                }
                Some(_) => {}
            }
        }
        items
    }
}

impl Trace {
    /// What was requested, without analysing the trace.
    pub fn request(&self) -> Request {
        let root = self.root.map(|root| &self.spans[root]);
        let text = |keys: &[&str]| {
            root.and_then(|root| root.first_text(keys))
                .unwrap_or_default()
                .to_owned()
        };
        let method = text(&["http.request.method", "http.method"]);
        let path = text(&["url.path"]);
        let query = text(&["url.full"]).split_once('?').map(|(_, query)| query.to_owned());
        let host = text(&["server.address", "net.host.name"]).to_ascii_lowercase();
        let status = root
            .and_then(|root| root.number("http.response.status_code"))
            .map(|status| status as u16);
        Request {
            trace_id: self.id().to_owned(),
            page_load: is_page_load(&method, &path, query.as_deref(), status),
            query: query.map(|query| masked(&format!("?{query}"))[1..].to_owned()),
            method,
            host: (!host.is_empty()).then_some(host),
            path,
            status,
            started_at_ms: root.or(self.spans.first()).map_or(0, |span| span.start / 1_000_000),
            partial: !self.is_complete(),
        }
    }

    pub(crate) fn answer(&self) -> Option<Answer> {
        let root = &self.spans[self.root?];
        let bytes = root.number("http.response.body.size").filter(|bytes| *bytes >= 0.0)?;
        let kind = root.text("http.response.header.content-type").unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        Some(Answer {
            bytes: bytes as u64,
            html: matches!(kind.as_str(), "text/html" | "application/xhtml+xml"),
        })
    }
}

impl Request {
    /// False for a trace of something else, such as `php-fpm -i`, which older versions of the add-on run: it has no path.
    /// While a trace is coming in, that isn't known yet.
    pub fn is_web(&self) -> bool {
        self.partial || !self.path.is_empty()
    }

    /// The path with its query. Both parts tell people which page this is.
    pub fn address(&self) -> String {
        match &self.query {
            Some(query) if !query.is_empty() => format!("{}?{query}", self.path),
            _ => self.path.clone(),
        }
    }

    /// The same with the host before it, if that is known.
    pub fn full_address(&self) -> String {
        format!("{}{}", self.host.as_deref().unwrap_or_default(), self.address())
    }

    /// Whether it asks for what browsers and scanners ask by themselves, such as `/uploads/a.jpg`, `/.env` or `/wp-login.php`.
    /// Not for a document: someone can have clicked an old link to it.
    pub(crate) fn is_by_itself(&self) -> bool {
        const PROBED: [&str; 15] = [
            "php", "asp", "aspx", "jsp", "cgi", "env", "ini", "conf", "cfg", "sql", "bak", "old", "log", "yml", "sh",
        ];
        let hidden = |part: &str| part.len() > 1 && part.starts_with('.') && part != ".well-known";
        let last = self.path.rsplit('/').next().unwrap_or_default();
        let extension = last
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase());
        self.method == "GET"
            && (self.media().is_some()
                || self.path.split('/').any(hidden)
                || extension.is_some_and(|extension| PROBED.contains(&extension.as_str())))
    }

    /// Whether this new request takes the place of the one on screen: a page load, a request that fails, or
    /// the same page again. Others are only listed, and so are images and files for a page: they come after it, also
    /// when they fail.
    pub fn takes_over(&self, on_screen: Option<&Request>) -> bool {
        let again = on_screen.is_some_and(|other| same_page(self, other));
        if self.media().is_some() {
            // The images of a page can differ in their query only.
            return again && on_screen.is_some_and(|other| self.query == other.query);
        }
        // A file that isn't there is no reason to leave a page.
        let missing_file = self.status == Some(404) && is_file(&self.path);
        let failed = self.status.is_some_and(|status| status >= 400) && !missing_file;
        self.page_load || failed || again
    }
}

/// Paths that pages call by themselves: the Craft control panel, Livewire, debug tools.
const BACKGROUND: [&str; 8] = [
    "/cpresources/",
    "/livewire",
    "/_debugbar",
    "/telescope",
    "/horizon",
    "/_ignition",
    "/broadcasting/",
    "/api/",
];

/// A guess, because the trace has no request headers that say who asked: a GET with an answer that isn't a
/// redirect, on a path that is no file and no known background address.
fn is_page_load(method: &str, path: &str, query: Option<&str>, status: Option<u16>) -> bool {
    let action = query.is_some_and(|query| {
        query
            .split('&')
            .any(|part| part.starts_with("p=actions/") || part.starts_with("action="))
    });
    let path = path
        .strip_prefix("/index.php")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(path);
    method == "GET"
        && path.starts_with('/')
        && status.is_some_and(|status| !(300..400).contains(&status))
        && !is_file(path)
        && !action
        && !path.contains("/actions/") // of Craft, also below its control panel or a language
        && !BACKGROUND.iter().any(|start| path.starts_with(start))
}

fn is_file(path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or_default();
    last.rsplit_once('.')
        .is_some_and(|(_, extension)| !matches!(extension, "php" | "html" | "htm"))
}

fn totals(model: &Model) -> Totals {
    let http = covered(model.http().map(|(_, interval)| interval).collect());
    let root = model.trace.root.map(|root| &model.trace.spans[root]);
    Totals {
        duration_ms: ms(model.duration()),
        without_http_ms: ms(model.duration().saturating_sub(http)),
        database_ms: ms(covered(model.database().map(|(_, interval)| interval).collect())),
        queries: model.queries.len(),
        schema_queries: model
            .queries
            .iter()
            .filter(|query| model.statements[query.statement].schema)
            .count(),
        spans: model.trace.span_count(),
        templates: model.templates.as_ref().map(|rows| match root {
            Some(root) => TemplateTotals {
                renders: root.amount("template.count") as usize,
                total_ms: root.amount("template.total_ms"),
                unmeasured: root.amount("template.unmeasured") as usize,
            },
            None => TemplateTotals {
                renders: rows.iter().filter(|row| row.is_render()).map(|row| row.count).sum(),
                total_ms: rows.iter().map(|row| row.self_ms).sum(),
                unmeasured: 0,
            },
        }),
        files: model.files.as_ref().map(|files| FileTotals {
            lookups: files.count,
            ms: files.ms,
        }),
        answer: model.trace.answer(),
    }
}

fn slowest_templates(model: &Model) -> Option<Vec<TemplateTime>> {
    let mut templates: Vec<TemplateTime> = model
        .templates
        .as_ref()?
        .iter()
        .map(|row| TemplateTime {
            name: row.name.clone(),
            part: row.kind.clone(),
            count: row.count,
            own_ms: row.own_ms,
            query_ms: row.query_ms,
            lookups: row.lookups,
        })
        .collect();
    templates.sort_by(|a, b| b.own_ms.total_cmp(&a.own_ms));
    templates.truncate(limits::TEMPLATES_LISTED);
    Some(templates)
}

/// Each moment counts for the innermost layer. Queries and calls have spans; the time in templates and
/// files comes from the exact totals of the add-on, because template spans can stand for several renders.
fn layers(model: &Model) -> Vec<LayerTime> {
    let database = clip(model.database().map(|(_, interval)| interval), model.window);
    let calls = clip(model.http().map(|(_, interval)| interval), model.window);
    let database_ms = ms(covered(database.clone()));
    let http_ms = ms(covered(database.into_iter().chain(calls).collect())) - database_ms;

    let total = ms(model.duration());
    let mut left = total - database_ms - http_ms;
    let mut take = |ms: f64| {
        let taken = ms.clamp(0.0, left.max(0.0));
        left -= taken;
        taken
    };
    let files_ms = model.files.as_ref().map(|files| take(files.ms));
    let templates_ms = model.template_time().map(|(templates, files)| {
        take(if files_ms.is_some() {
            templates
        } else {
            templates + files
        })
    });
    let times = [
        (Layer::Database, Some(database_ms)),
        (Layer::Templates, templates_ms),
        (Layer::Files, files_ms),
        (Layer::Http, Some(http_ms)),
        (Layer::Php, Some(left.max(0.0))),
    ];

    // Whole percentages that still add up to 100: the largest remainders are rounded up.
    let shares: Vec<f64> = times
        .iter()
        .map(|(_, time)| time.unwrap_or(0.0) / total * 100.0)
        .collect();
    let mut percent: Vec<u32> = shares.iter().map(|share| *share as u32).collect();
    let mut order: Vec<usize> = (0..shares.len()).collect();
    order.sort_by(|a, b| shares[*b].fract().total_cmp(&shares[*a].fract()));
    let missing = 100_u32.saturating_sub(percent.iter().sum()) as usize;
    for i in order.into_iter().filter(|i| shares[*i] > 0.0).take(missing) {
        percent[i] += 1;
    }
    let rows = times.into_iter().zip(percent);
    rows.map(|((layer, ms), percent)| LayerTime {
        layer,
        time: ms.map(|ms| LayerShare { ms, percent }),
    })
    .collect()
}

/// The piece of the heartbeat that a moment is in, from 0 to 1.
fn point(part: f64) -> usize {
    ((part * limits::HEARTBEAT_POINTS as f64) as usize).min(limits::HEARTBEAT_POINTS - 1)
}

fn heartbeat(model: &Model) -> Heartbeat {
    let mut beat = Heartbeat {
        starts: vec![0; limits::HEARTBEAT_POINTS],
        dev_starts: vec![0; limits::HEARTBEAT_POINTS],
        waits: Vec::new(),
        gaps: Vec::new(),
    };
    let mut waits = Vec::new();
    let mut add = |start: u64, end: u64, dev: bool, waiting: bool| {
        if start < model.window.0 || start > model.window.1 {
            return;
        }
        let point = point((start - model.window.0) as f64 / model.duration() as f64);
        let points = if dev { &mut beat.dev_starts } else { &mut beat.starts };
        points[point] += 1;
        if waiting && !dev && ms(end - start) >= limits::WAITING_MS {
            waits.push((start, end));
        }
    };
    for query in &model.queries {
        add(query.start, query.end, model.statements[query.statement].schema, true);
    }
    for call in &model.calls {
        add(call.start, call.end, call.is_local(), true);
    }
    for (i, span) in model
        .trace
        .spans
        .iter()
        .enumerate()
        .filter(|(i, _)| model.roles[*i] == Role::Template)
    {
        if model.inside[i] == Some(i) {
            add(span.start, span.end, false, false);
        }
    }
    beat.waits = merge(clip(waits, model.window))
        .into_iter()
        .map(|range| relative(model, range))
        .collect();
    if model.trace.is_complete() {
        let gaps = unmeasured(model)
            .into_iter()
            .filter(|(start, end)| ms(end - start) >= limits::UNEXPLAINED_MS);
        beat.gaps = gaps.map(|range| relative(model, range)).collect();
    }
    beat
}

#[cfg(test)]
mod tests {
    use super::{Request, is_page_load};

    #[test]
    fn follows_pages_failures_and_the_page_on_screen() {
        let request = |method: &str, path: &str, status: u16| Request {
            trace_id: String::new(),
            method: method.into(),
            host: None,
            path: path.into(),
            query: None,
            status: Some(status),
            started_at_ms: 0,
            page_load: is_page_load(method, path, None, Some(status)),
            partial: false,
        };
        let on_screen = request("POST", "/cart", 200);
        let follows = |method, path, status| request(method, path, status).takes_over(Some(&on_screen));
        assert!(follows("GET", "/", 200));
        assert!(follows("POST", "/cart", 200));
        assert!(!follows("POST", "/other", 200));
        assert!(!follows("GET", "/api/prices", 200));
        assert!(follows("GET", "/api/prices", 500));
        assert!(follows("POST", "/other", 422));
        assert!(!follows("GET", "/uploads/a.jpg", 404));
        assert!(!on_screen.takes_over(None));

        // Images of a page that can't be made.
        assert!(!follows("GET", "/uploads/a.jpg", 500));
        let transform = |id: u8| Request {
            query: Some(format!("transformId={id}")),
            ..request("GET", "/actions/assets/generate-transform", 500)
        };
        assert!(!transform(1).takes_over(None) && !transform(1).takes_over(Some(&on_screen)));
        assert!(!transform(1).takes_over(Some(&transform(2))));
        assert!(transform(1).takes_over(Some(&transform(1))), "the same one again");
    }

    #[test]
    fn tells_page_loads_from_background_requests() {
        let get = |path: &str, query| is_page_load("GET", path, query, Some(200));
        assert!(get("/", None));
        assert!(get("/index.php", Some("p=news")));
        assert!(!get("/index.php", Some("p=actions/queue/run")));
        for start in ["", "/index.php", "/admin", "/en"] {
            assert!(!get(&format!("{start}/actions/queue/run"), None));
        }
        assert!(get("/index.php/news", None));
        assert!(!get("/index.php/api/prices", None));
        assert!(!get("/favicon.ico", None));
        assert!(!is_page_load("POST", "/", None, Some(200)));
        assert!(!is_page_load("GET", "/old", None, Some(301)));
        assert!(is_page_load("GET", "/broken", None, Some(500)));
        assert!(!is_page_load("GET", "", None, None));
    }
}
