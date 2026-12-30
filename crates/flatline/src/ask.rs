//! The commands that answer once and stop, for scripts and coding agents: `requests`, `inspect` and `compare`. Those
//! about several pages are in `pages.rs`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flatline_core::{
    Analysis, Arrival, Comparison, Docker, Feed, Finding, Finished, Jaeger, ListItem, Load, Pins, Problem, Project,
    QueryChange, Request, Rounds, Site, Trace, changed_queries, compare, in_turns, limits, same_page, texts,
};
use serde_json::{Value, json};

use crate::{pages, print};

#[derive(Debug, PartialEq)]
pub struct Requests {
    pub project: String,
    pub page: Option<Page>,
    /// At most this many.
    pub last: Option<usize>,
    pub json: bool,
    /// Only the trace IDs, as `compare` takes them.
    pub ids: bool,
}

#[derive(Debug, PartialEq)]
pub struct Inspect {
    pub project: String,
    pub which: Which,
    pub json: bool,
    /// Without the trace.
    pub findings: bool,
    /// Only the prompt of the finding with this number.
    pub prompt: Option<usize>,
}

#[derive(Debug, PartialEq)]
pub struct Compare {
    pub project: String,
    pub before: Side,
    /// `None`: the newest load of the same page.
    pub after: Option<Side>,
    /// Of two sets only this one, in full.
    pub page: Option<Page>,
    pub json: bool,
}

/// Which request.
#[derive(Debug, PartialEq)]
pub enum Which {
    LastPage,
    Trace(String),
    /// The newest one of this page.
    Page(Page),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Side {
    Pinned,
    /// Saved under this name.
    Set(String),
    /// Of several loads of a page the one in the middle, by its time.
    Traces(Vec<String>),
}

/// `/path`, `host/path` or a whole address. Only what was typed has to be the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    host: Option<String>,
    path: String,
    query: Option<String>,
}

impl Page {
    /// `None` for what can't be an address, such as a trace ID.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.split('#').next().unwrap_or(text);
        // An address can have another one after its `?`.
        let (text, is_whole) = match text.split_once("://") {
            Some((scheme, rest)) if !scheme.contains(['/', '?']) => (rest, true),
            _ => (text, false),
        };
        let (address, query) = match text.split_once('?') {
            Some((address, query)) => (address, Some(query)),
            None => (text, None),
        };
        let (host, path) = match address.split_once('/') {
            Some((host, path)) => (host, format!("/{path}")),
            None if is_whole => (address, "/".to_owned()),
            None => return None,
        };
        let host = host.rsplit('@').next().and_then(|host| host.split(':').next());
        Some(Self {
            host: host.filter(|host| !host.is_empty()).map(str::to_ascii_lowercase),
            path,
            query: query.filter(|query| !query.is_empty()).map(str::to_owned),
        })
    }

    pub fn is(&self, request: &Request) -> bool {
        let decoded = |text: &str| text.trim_end_matches('/').to_owned();
        decoded(&self.path) == decoded(&request.path)
            && (self.host.is_none() || self.host == request.host)
            && self
                .query
                .as_ref()
                .is_none_or(|query| is_same_query(query, request.query.as_deref().unwrap_or_default()))
    }

    /// Not one with other values after its `?`, when none were typed.
    pub fn is_exactly(&self, request: &Request) -> bool {
        self.is(request) && (self.query.is_some() || request.query.as_ref().is_none_or(String::is_empty))
    }

    /// To load it. A page without a host is on the site at `site`, such as `https://my-site.ddev.site`.
    pub fn address(&self, site: &str) -> String {
        let site = site.trim_end_matches('/');
        let query = self.query.as_ref().map(|query| format!("?{query}")).unwrap_or_default();
        match &self.host {
            None => format!("{site}{}{query}", self.path),
            Some(host) => {
                // Another host of a project has the same port.
                let (scheme, rest) = site.split_once("://").unwrap_or(("https", site));
                let port = rest
                    .split_once(':')
                    .map(|(_, port)| format!(":{port}"))
                    .unwrap_or_default();
                format!("{scheme}://{host}{port}{}{query}", self.path)
            }
        }
    }

    pub fn name(&self) -> String {
        let query = self.query.as_ref().map(|query| format!("?{query}"));
        format!(
            "{}{}{}",
            self.host.as_deref().unwrap_or_default(),
            self.path,
            query.unwrap_or_default()
        )
    }
}

/// Whether a request has these values after its `?`. One that looks like a secret isn't in the request, so only its name
/// can be compared.
fn is_same_query(typed: &str, recorded: &str) -> bool {
    let (typed, recorded): (Vec<&str>, Vec<&str>) = (typed.split('&').collect(), recorded.split('&').collect());
    let same = |(typed, recorded): (&&str, &&str)| {
        let hidden = recorded.strip_suffix("***").filter(|before| before.ends_with('='));
        typed == recorded || hidden.is_some_and(|before| typed.starts_with(before))
    };
    typed.len() == recorded.len() && typed.iter().zip(&recorded).all(same)
}

// ---------------------------------------------------------------- the commands

pub fn requests(asked: &Requests) -> Result<String, String> {
    let (project, jaeger) = open(&asked.project)?;
    let mut found = finished(&jaeger)?;
    if let Some(page) = &asked.page {
        found.retain(|one| page.is(&one.request));
    }
    if found.is_empty() {
        return Err(match &asked.page {
            Some(page) => not_loaded(&page.name()),
            None => notice(project.problem().unwrap_or(Problem::NoRequests), Some(&project)),
        });
    }
    if asked.ids && asked.page.as_ref().is_some_and(|page| page.query.is_none()) {
        // They are for a comparison, and with other values the page can show something else.
        found.retain(|one| one.request.query.as_ref().is_none_or(String::is_empty));
        if found.is_empty() {
            let page = asked.page.as_ref().map(Page::name).unwrap_or_default();
            return Err(format!(
                "{page} was only loaded with values after a “?”. Give the page with those."
            ));
        }
    }
    found.truncate(asked.last.unwrap_or(match &asked.page {
        Some(_) => limits::LOOKED_BACK,
        None => limits::AT_START,
    }));
    if asked.ids {
        let ids: Vec<&str> = found.iter().map(|one| one.request.trace_id.as_str()).collect();
        return Ok(ids.join(","));
    }
    if asked.json {
        return to_json(&json!({ "project": project.name, "requests": found }));
    }
    Ok(print::requests(&found, asked.page.is_some()))
}

pub fn inspect(asked: &Inspect) -> Result<String, String> {
    let (project, jaeger) = open(&asked.project)?;
    let analysis = match &asked.which {
        Which::Trace(id) => analyse(&jaeger, &project.site(), id, None)?,
        Which::Page(page) => {
            let newest = finished(&jaeger)?.into_iter().find(|one| page.is(&one.request));
            let newest = newest.ok_or_else(|| not_loaded(&page.name()))?;
            analyse_known(&jaeger, &project.site(), &newest.request)?
        }
        Which::LastPage => last_page(&jaeger, &project)?
            .ok_or_else(|| notice(project.problem().unwrap_or(Problem::NoRequests), Some(&project)))?,
    };
    if let Some(number) = asked.prompt {
        let finding = number
            .checked_sub(1)
            .and_then(|at| in_order(&analysis).get(at).copied());
        return match (finding, in_order(&analysis).len()) {
            (Some(finding), _) => Ok(finding.prompt.clone()),
            (None, 0) => Err("this request has no findings.".to_owned()),
            (None, last) => Err(format!("there is no finding {number}: they go from 1 to {last}.")),
        };
    }
    match (asked.json, asked.findings) {
        (true, true) => to_json(&short(&project, &analysis)?),
        (true, false) => to_json(&json!({ "project": project, "analysis": analysis })),
        (false, _) => Ok(print::report(&project, &analysis, !asked.findings)),
    }
}

pub fn compare_two(asked: &Compare) -> Result<String, String> {
    let is_set = |side: &Side| matches!(side, Side::Set(_));
    if is_set(&asked.before) || asked.after.as_ref().is_some_and(is_set) {
        return pages::compare_sets(asked);
    }
    let (project, jaeger) = open(&asked.project)?;
    let before = side(&jaeger, &project, &asked.before)?;
    let after = match &asked.after {
        Some(after) => side(&jaeger, &project, after)?,
        None => {
            let request = &before.middle.request;
            let mut later = finished(&jaeger)?;
            later.retain(|one| same_page(&one.request, request) && one.request.started_at_ms > before.newest_ms);
            // With the same values after the `?` if there is one: with others the page can show something else.
            let same = later.iter().position(|one| one.request.query == request.query);
            let newest = later.into_iter().nth(same.unwrap_or(0));
            let newest = newest.ok_or_else(|| {
                format!(
                    "{} wasn’t loaded again after that. Load it and try again.",
                    request.full_address()
                )
            })?;
            gather(vec![analyse_known(&jaeger, &project.site(), &newest.request)?])?
        }
    };
    let pair = Pair::new(before, after, asked.before == Side::Pinned)?;
    if asked.json {
        to_json(&pair.json())
    } else {
        Ok(pair.text())
    }
}

/// Two sets of loads of one page, and what changed.
pub struct Pair {
    pub before: Loads,
    pub after: Loads,
    pub result: Comparison,
    pub queries: Vec<QueryChange>,
}

impl Pair {
    pub fn new(before: Loads, after: Loads, is_pinned: bool) -> Result<Self, String> {
        let has = |loads: &Loads, id: &str| loads.loads.iter().any(|load| load.trace_id == id);
        if let Some(load) = before.loads.iter().find(|load| has(&after, &load.trace_id)) {
            return Err(format!("{} is on both sides.", load.trace_id));
        }
        let (was, now) = (&before.middle, &after.middle);
        same_page_or(&was.request, &now.request)?;
        let mut result = compare(was, now);
        if !is_pinned {
            let texts = [&mut result.headline, &mut result.summary, &mut result.note];
            for words in texts.into_iter().chain(&mut result.other_values) {
                *words = without_pin(words);
            }
        }
        Ok(Self {
            result: result.of_sets(&before.loads, &after.loads),
            queries: changed_queries(was, now),
            before,
            after,
        })
    }

    /// Of two sides that were loaded in turns with `flatline capture`.
    pub fn rounds(&self) -> Option<Rounds> {
        Rounds::of(&self.before.loads, &self.after.loads)
    }

    pub fn text(&self) -> String {
        let sides = [&self.before, &self.after].map(|side| (&side.middle, side.loads.as_slice()));
        let mut text = print::comparison(sides, &self.result, &self.queries);
        let left_out = [&self.before, &self.after].into_iter().flat_map(|side| &side.left_out);
        for (at, (id, why)) in left_out.enumerate() {
            text.push_str(if at == 0 { "\n\nLeft out\n" } else { "\n" });
            text.push_str(&format!("  {id}: {why}."));
        }
        text
    }

    pub fn json(&self) -> Value {
        let side = |loads: &Loads| {
            let (analysis, times) = (&loads.middle, loads.loads.iter().map(|load| load.duration_ms));
            json!({
                "request": analysis.request,
                "duration_ms": analysis.totals.duration_ms,
                "loads_ms": times.collect::<Vec<f64>>(),
                "left_out": loads.left_out.iter().map(|(id, why)| json!({ "trace_id": id, "why": why })).collect::<Vec<_>>(),
                "queries": analysis.totals.queries,
                "schema_queries": analysis.totals.schema_queries,
            })
        };
        let result = &self.result;
        let rounds = self.rounds();
        let changes = result.changes.iter().map(|change| {
            let findings = |indexes: &[usize], analysis: &Analysis| -> Vec<Value> {
                let findings = indexes.iter().map(|i| &analysis.findings[*i]);
                let short = |finding: &Finding| {
                    json!({
                        "kind": finding.kind,
                        "subject": finding.subject,
                        "place": finding.place,
                        "count": finding.count,
                        "cost_ms": finding.cost_ms,
                    })
                };
                findings.map(short).collect()
            };
            json!({
                "what": change.what,
                "dev": change.dev,
                "before_ms": change.pinned_ms,
                "after_ms": change.current_ms,
                "before_count": change.pinned_count,
                "after_count": change.current_count,
                "before_bytes": change.bytes.map(|[before, _]| before),
                "after_bytes": change.bytes.map(|[_, after]| after),
                "before": findings(&change.pinned, &self.before.middle),
                "after": findings(&change.current, &self.after.middle),
            })
        });
        let figures = result.figures.iter().map(|figure| {
            json!({
                "name": figure.name,
                "unit": figure.unit,
                "before": figure.pinned,
                "after": figure.current,
                "change": figure.change,
            })
        });
        json!({
            "headline": result.headline,
            "verdict": result.verdict,
            "counts": result.counts,
            "summary": result.summary,
            "other_outcome": result.other_outcome,
            "other_values": result.other_values,
            "note": result.note,
            "in_turns": in_turns(&self.before.loads, &self.after.loads),
            "rounds": rounds,
            "before": side(&self.before),
            "after": side(&self.after),
            "figures": figures.collect::<Vec<_>>(),
            "changes": changes.collect::<Vec<_>>(),
            "queries": self.queries,
        })
    }
}

// ---------------------------------------------------------------- what they need

/// The sentences of the window call the first of two requests the pinned one.
fn without_pin(words: &str) -> String {
    words
        .replace(" Pin this request to compare the next ones with it.", "")
        .replace("the pinned one", "the first one")
        .replace("The pinned ", "The first ")
}

/// The findings in the order of the report, so that their numbers are the same everywhere.
pub fn in_order(analysis: &Analysis) -> Vec<&Finding> {
    let findings = analysis.list().into_iter().filter_map(|item| match item {
        ListItem::Finding(finding) => Some(finding),
        ListItem::Group(_) => None,
    });
    findings.collect()
}

/// What a script or an agent needs to act on: no trace, and nothing that only draws the window.
fn short(project: &Project, analysis: &Analysis) -> Result<Value, String> {
    let findings = in_order(analysis).into_iter().zip(1..).map(|(finding, number)| {
        let mut finding = serde_json::to_value(finding).map_err(|error| error.to_string())?;
        if let Some(fields) = finding.as_object_mut() {
            for drawn in ["spans", "ranges"] {
                fields.remove(drawn);
            }
            fields.insert("number".to_owned(), number.into());
        }
        Ok(finding)
    });
    Ok(json!({
        "project": project.name,
        "trace_url": project.trace_url(&analysis.request.trace_id),
        "request": analysis.request,
        "totals": analysis.totals,
        "layers": analysis.layers,
        "templates": analysis.templates,
        "too_large": analysis.too_large,
        "findings": findings.collect::<Result<Vec<Value>, String>>()?,
    }))
}

pub fn to_json(value: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|error| error.to_string())
}

pub fn not_loaded(page: &str) -> String {
    format!(
        "Jaeger has no load of {page}. Load it and try again. It keeps the last {} requests unless you let it keep more, and none after a restart.",
        limits::KEPT
    )
}

/// One side of a comparison: loads of one page.
pub struct Loads {
    /// The one in the middle, by its time.
    pub middle: Analysis,
    /// From quick to slow.
    pub loads: Vec<Load>,
    /// When the last of them started.
    pub newest_ms: u64,
    /// Those that say too little, and why.
    pub left_out: Vec<(String, &'static str)>,
    /// The change doesn't touch this page.
    pub unchanged: bool,
}

fn side(jaeger: &Jaeger, project: &Project, side: &Side) -> Result<Loads, String> {
    let loads = match side {
        Side::Traces(ids) => {
            // The same load twice says nothing more.
            let mut each: Vec<&String> = Vec::new();
            for id in ids {
                if !each.contains(&id) {
                    each.push(id);
                }
            }
            let loads = each.into_iter().map(|id| analyse(jaeger, &project.site(), id, None));
            loads.collect::<Result<Vec<Analysis>, String>>()?
        }
        Side::Set(name) => return Err(format!("the set {name} has several pages.")),
        Side::Pinned => {
            let pins = Pins::of_user().ok_or("without a home folder there is no pinned request.")?;
            let pin = pins.load(&project.name).map_err(|error| error.to_string())?;
            let pin = pin.ok_or_else(|| {
                format!(
                    "{} has no pinned request. Pin one in the window, or give trace IDs.",
                    project.name
                )
            })?;
            vec![pin.analysis().map_err(|error| error.to_string())?]
        }
    };
    gather(loads)
}

/// Why a load says too little.
pub fn unusable(load: &Analysis) -> Option<&'static str> {
    if load.too_large.is_some() {
        Some("its trace is too large")
    } else {
        load.request.partial.then_some("its trace is incomplete")
    }
}

/// Refuses loads that can't stand for each other. One that says too little is left out while there are others.
pub fn gather(loads: Vec<Analysis>) -> Result<Loads, String> {
    let (mut loads, bad): (Vec<_>, Vec<_>) = loads.into_iter().partition(|load| unusable(load).is_none());
    let bad = bad
        .iter()
        .filter_map(|load| Some((load.request.trace_id.clone(), unusable(load)?)));
    let left_out: Vec<(String, &'static str)> = bad.collect();
    if loads.is_empty() {
        return Err(match left_out.first() {
            None => "there are no loads.".to_owned(),
            Some((id, why)) => format!("{id} can’t be compared: {why}. Load the page again."),
        });
    }
    for load in &loads {
        let (id, first) = (&load.request.trace_id, &loads[0].request);
        if !same_page(&load.request, first) || load.request.query != first.query {
            return Err(format!(
                "the loads of one side have to be of the same address, and these aren’t: {} and {}.",
                first.full_address(),
                load.request.full_address()
            ));
        }
        if load.request.status != first.status {
            let status = |request: &Request| {
                request
                    .status
                    .map_or("no status".to_owned(), |status| status.to_string())
            };
            return Err(format!(
                "the loads of one side have to end the same way: {} has {}, and {id} has {}.",
                first.trace_id,
                status(first),
                status(&load.request)
            ));
        }
    }
    loads.sort_by(|a, b| a.totals.duration_ms.total_cmp(&b.totals.duration_ms));
    Ok(Loads {
        loads: loads.iter().map(Load::of).collect(),
        newest_ms: loads.iter().map(|load| load.request.started_at_ms).max().unwrap_or(0),
        middle: loads.swap_remove((loads.len() - 1) / 2),
        left_out,
        unchanged: false,
    })
}

/// The project, with a Jaeger to ask. With tracing off, earlier traces can still be read.
pub fn open(name: &str) -> Result<(Project, Jaeger), String> {
    let project = find_project(name)?;
    match (Jaeger::of(&project), project.problem()) {
        (Some(jaeger), None | Some(Problem::TracingOff)) => Ok((project, jaeger)),
        (_, problem) => Err(notice(problem.unwrap_or(Problem::JaegerOff), Some(&project))),
    }
}

pub fn finished(jaeger: &Jaeger) -> Result<Vec<Finished>, String> {
    jaeger.finished().map_err(|error| error.to_string())
}

/// `started_at_ms`: when it started, if that is known.
pub fn analyse(jaeger: &Jaeger, site: &Site, id: &str, started_at_ms: Option<u64>) -> Result<Analysis, String> {
    // Reading a very large trace takes Jaeger gigabytes.
    if let Some(outline) = jaeger.too_large(id, started_at_ms).map_err(|error| error.to_string())? {
        return Ok(Analysis::too_large(&outline));
    }
    Ok(Analysis::new(&wait_for(jaeger, id, started_at_ms)?, site))
}

/// The trace itself, which has to be small enough to read.
pub fn trace(jaeger: &Jaeger, id: &str, started_at_ms: Option<u64>) -> Result<Trace, String> {
    let too_large = jaeger.too_large(id, started_at_ms).map_err(|error| error.to_string())?;
    match too_large {
        Some(_) => Err(format!("the trace {id} is too large to read.")),
        None => wait_for(jaeger, id, started_at_ms),
    }
}

/// Says which two pages these are when they aren't the same.
pub fn same_page_or(one: &Request, other: &Request) -> Result<(), String> {
    if same_page(one, other) {
        return Ok(());
    }
    Err(format!(
        "these are two different pages: {} and {}.",
        one.full_address(),
        other.full_address()
    ))
}

/// One that Jaeger has just named.
pub fn analyse_known(jaeger: &Jaeger, site: &Site, request: &Request) -> Result<Analysis, String> {
    analyse(jaeger, site, &request.trace_id, Some(request.started_at_ms))
}

fn find_project(name: &str) -> Result<Project, String> {
    let projects = Docker::new().projects().map_err(|error| match error {
        flatline_core::DockerError::Off => notice(Problem::DockerOff, None),
        error => error.to_string(),
    })?;
    if projects.is_empty() {
        return Err(notice(Problem::NoProjects, None));
    }
    let names: Vec<String> = projects.iter().map(|project| project.name.clone()).collect();
    let found = projects
        .into_iter()
        .find(|project| project.name.eq_ignore_ascii_case(name));
    found.ok_or_else(|| format!("{name} isn’t running. Running projects: {}", names.join(", ")))
}

/// The trace, once it is complete or no longer grows.
fn wait_for(jaeger: &Jaeger, id: &str, started_at_ms: Option<u64>) -> Result<Trace, String> {
    /// PHP sends what is left of a trace within seconds after the request.
    const SETTLED: Duration = Duration::from_secs(60);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let is_old = started_at_ms.is_some_and(|start| Duration::from_millis(start) + SETTLED < now);
    const TRIES: usize = 20;
    const PAUSE: Duration = Duration::from_millis(250);
    /// This many times the same number of spans: nothing more is coming.
    const STABLE: usize = 8;
    let mut last: Option<Trace> = None;
    let mut stable = 0;
    for _ in 0..TRIES {
        let trace = jaeger
            .trace(id)
            .map_err(|error| error.to_string())?
            .map(|json| Trace::from_json(&json));
        if let Some(Ok(trace)) = trace {
            let same = last
                .as_ref()
                .is_some_and(|last| last.span_count() == trace.span_count());
            stable = if same { stable + 1 } else { 0 };
            if trace.is_complete() && (same || is_old) || same && stable >= STABLE {
                return Ok(trace);
            }
            last = Some(trace);
        }
        std::thread::sleep(PAUSE);
    }
    last.ok_or_else(|| {
        format!(
            "trace {id} isn’t in Jaeger. It keeps the last {} traces unless you let it keep more, and none after a restart.",
            limits::KEPT
        )
    })
}

/// The last page that was loaded, or else the last request.
fn last_page(jaeger: &Jaeger, project: &Project) -> Result<Option<Analysis>, String> {
    let request = |arrival: &Arrival| match arrival {
        Arrival::Read(trace) => Some(trace.request()),
        Arrival::TooLarge(outline) => outline.request.as_ref().map(Trace::request),
    };
    let mut arrivals = Feed::new().poll(jaeger).map_err(|error| error.to_string())?;
    arrivals.retain(|arrival| request(arrival).is_none_or(|request| request.is_web()));
    let is_page = |arrival: &Arrival| request(arrival).is_some_and(|request| request.page_load);
    let page = arrivals.iter().rposition(is_page);
    let Some(chosen) = page.or(arrivals.len().checked_sub(1)) else {
        return Ok(None);
    };
    let trace = match arrivals.swap_remove(chosen) {
        Arrival::TooLarge(outline) => return Ok(Some(Analysis::too_large(&outline))),
        Arrival::Read(trace) if trace.is_complete() => trace,
        Arrival::Read(trace) => wait_for(jaeger, trace.id(), None)?,
    };
    Ok(Some(Analysis::new(&trace, &project.site())))
}

pub fn notice(problem: Problem, project: Option<&Project>) -> String {
    // Without what only the window does: this command doesn't keep looking.
    let notice = texts::notice(problem, project);
    let commands = notice.commands.join(&format!("\n{}\n  ", notice.then));
    let commands = if commands.is_empty() {
        commands
    } else {
        format!("\n  {commands}")
    };
    format!("{}. {}{commands}", notice.title, notice.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_page_by_what_was_typed() {
        let request: Request = serde_json::from_value(json!({
            "trace_id": "a1", "method": "GET", "host": "nl.lab.test", "path": "/yarn/red", "query": "page=2&token=***",
            "status": 200, "started_at_ms": 0, "page_load": true, "partial": false,
        }))
        .unwrap();
        for (text, is) in [
            ("/yarn/red", true),
            ("/yarn/red/", true),
            ("nl.lab.test/yarn/red", true),
            ("https://NL.lab.test:8443/yarn/red?page=2&token=abc#top", true),
            ("lab.test/yarn/red", false),
            ("/yarn", false),
            ("https://nl.lab.test", false),
        ] {
            assert_eq!(Page::read(text).unwrap().is(&request), is, "{text}");
        }
        let plain = Request {
            query: Some("page=2".to_owned()),
            ..request
        };
        assert!(!Page::read("/yarn/red?page=3").unwrap().is(&plain));
        assert!(Page::read("/yarn/red?page=2").unwrap().is(&plain));
        let back = Page::read("nl.lab.test/login?return=https://other.test/yarn").unwrap();
        assert_eq!(
            back.address("https://lab.test"),
            "https://nl.lab.test/login?return=https://other.test/yarn"
        );
        let secret = Request {
            query: Some("token=***&page=3".to_owned()),
            ..plain
        };
        assert!(!Page::read("/yarn/red?token=a&page=2").unwrap().is(&secret));
        assert!(Page::read("/yarn/red?token=a&page=3").unwrap().is(&secret));
        for id in ["9dba91972286be29474e21a8c35f4180", "yarn"] {
            assert_eq!(Page::read(id), None);
        }
    }

    #[test]
    fn a_side_only_has_loads_that_can_stand_for_each_other() {
        let load = |id: &str, second: u64, ms: u64, query: &str, status: u16| {
            let start = second * 1_000_000_000;
            let span = json!({
                "traceId": id, "spanId": "01", "parentSpanId": "", "kind": 2, "name": "GET /yarn",
                "startTimeUnixNano": start.to_string(), "endTimeUnixNano": (start + ms * 1_000_000).to_string(),
                "attributes": [
                    { "key": "http.request.method", "value": { "stringValue": "GET" } },
                    { "key": "url.path", "value": { "stringValue": "/yarn" } },
                    { "key": "url.full", "value": { "stringValue": format!("https://lab.test/yarn{query}") } },
                    { "key": "http.response.status_code", "value": { "intValue": status } },
                ],
            });
            let answer = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": [span] }] }] } });
            let site = flatline_core::Site {
                name: "lab".to_owned(),
                framework: flatline_core::Framework::Laravel,
            };
            Analysis::new(&Trace::from_json(answer.to_string().as_bytes()).unwrap(), &site)
        };
        let side = gather(vec![
            load("a1", 9, 30, "", 200),
            load("a2", 5, 10, "", 200),
            load("a3", 7, 20, "", 200),
        ]);
        let side = side.unwrap_or_else(|problem| panic!("{problem}"));
        assert_eq!(side.middle.request.trace_id, "a3");
        let times: Vec<f64> = side.loads.iter().map(|load| load.duration_ms).collect();
        assert_eq!((times, side.newest_ms), (vec![10.0, 20.0, 30.0], 9000));

        let refused = |other: Analysis| gather(vec![load("a1", 1, 30, "", 200), other]).err().unwrap();
        assert!(refused(load("a2", 2, 30, "?page=2", 200)).contains("the same address"));
        assert!(refused(load("a2", 2, 3, "", 500)).contains("a1 has 200, and a2 has 500"));
        // One that says too little is left out while there are others.
        let partial = || {
            let mut load = load("a2", 2, 5, "", 200);
            load.request.partial = true;
            load
        };
        let side = gather(vec![load("a1", 1, 30, "", 200), partial()]);
        let side = side.unwrap_or_else(|problem| panic!("{problem}"));
        assert_eq!((side.loads.len(), side.left_out.len()), (1, 1));
        assert_eq!(side.left_out[0], ("a2".to_owned(), "its trace is incomplete"));
        assert!(gather(vec![partial()]).err().unwrap().contains("a2 can’t be compared"));
    }

    #[test]
    fn speaks_of_the_first_request_when_none_is_pinned() {
        for (window, here) in [
            (
                "This request failed, the pinned one didn’t",
                "This request failed, the first one didn’t",
            ),
            (
                "The pinned page wasn’t found, this one was",
                "The first page wasn’t found, this one was",
            ),
            (
                "The pinned address has ?a=1, this one doesn’t.",
                "The first address has ?a=1, this one doesn’t.",
            ),
            ("No. Pin this request to compare the next ones with it.", "No."),
        ] {
            assert_eq!(without_pin(window), here);
        }
    }
}
