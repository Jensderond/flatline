//! The commands about several pages at once: `summary`, `save`, `sets`, and `compare` with a saved set.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use flatline_core::{
    AllPages, Analysis, Finished, Jaeger, Request, Rounds, SavedPage, SavedSet, Sets, Site, add_up_changes,
    add_up_queries, roll_up, same_page,
};
use serde_json::{Value, json};

use crate::ask::{self, Compare, Loads, Page, Pair, Side};
use crate::print::pages as print;

/// How many of the newest loads of a page count, unless asked otherwise.
pub const LOADS: usize = 5;

#[derive(Debug, PartialEq)]
pub struct Summary {
    pub project: String,
    /// Of each page at most this many loads.
    pub last: usize,
    pub json: bool,
}

#[derive(Debug, PartialEq)]
pub struct Save {
    pub project: String,
    pub name: String,
    pub what: What,
    pub replace: bool,
}

/// Which loads to save.
#[derive(Debug, PartialEq)]
pub enum What {
    /// The newest of each page: so many, and only of these pages if there are any.
    Newest { last: usize, pages: Vec<Page> },
    /// These traces, of one page or more.
    Traces(Vec<String>),
}

#[derive(Debug, PartialEq)]
pub enum SetsAsked {
    List { project: String, json: bool },
    Remove { project: String, name: String },
}

/// A page that can't be used, and why.
pub struct LeftOut {
    pub request: Request,
    pub why: String,
}

impl LeftOut {
    pub fn page(&self) -> String {
        name(&self.request)
    }
}

/// `www.my-site.ddev.site/contact`, and `POST` before it if that is what it was.
pub fn name(request: &Request) -> String {
    match request.method.as_str() {
        "GET" | "" => request.full_address(),
        method => format!("{method} {}", request.full_address()),
    }
}

// ---------------------------------------------------------------- the commands

pub fn summary(asked: &Summary) -> Result<String, String> {
    let (project, jaeger) = ask::open(&asked.project)?;
    let found = ask::finished(&jaeger)?;
    let pages = newest(found, &[], asked.last)?;
    // Only the load in the middle is needed, and how long each took is known already.
    let middle: Vec<Finished> = pages
        .into_iter()
        .map(|mut loads| {
            loads.sort_by(|a, b| a.duration_ms.total_cmp(&b.duration_ms));
            loads.swap_remove((loads.len() - 1) / 2)
        })
        .collect();
    let read = in_parallel(&middle, |one| {
        ask::analyse_known(&jaeger, &project.site(), &one.request).and_then(usable)
    });
    let mut left_out = Vec::new();
    let mut analyses: Vec<Analysis> = Vec::new();
    for (result, one) in read.into_iter().zip(&middle) {
        match result {
            Ok(analysis) => analyses.push(analysis),
            Err(why) => left_out.push(LeftOut {
                request: one.request.clone(),
                why,
            }),
        }
    }
    if analyses.is_empty() {
        return Err(none_left(&left_out));
    }
    let rollup = roll_up(&analyses);
    if !asked.json {
        return Ok(print::summary(&project.name, &analyses, &rollup, &left_out));
    }
    let findings = rollup.findings.iter().map(|total| {
        let mut value = json!(total);
        let (analysis, finding) = (
            &analyses[total.worst.0],
            &analyses[total.worst.0].findings[total.worst.1],
        );
        value["worst"] = json!({
            "page": name(&analysis.request),
            "trace_id": analysis.request.trace_id,
            "number": ask::in_order(analysis).iter().position(|other| other.id == finding.id).map(|at| at + 1),
            "count": finding.count,
            "cost_ms": finding.cost_ms,
        });
        value
    });
    let pages = analyses.iter().map(|analysis| {
        json!({
            "page": name(&analysis.request),
            "trace_id": analysis.request.trace_id,
            "duration_ms": analysis.totals.duration_ms,
            "queries": analysis.totals.queries,
        })
    });
    ask::to_json(&json!({
        "project": project.name,
        "pages": pages.collect::<Vec<_>>(),
        "findings": findings.collect::<Vec<_>>(),
        "templates": rollup.templates,
        "files": rollup.files,
        "left_out": problems(&left_out),
    }))
}

pub fn save(asked: &Save) -> Result<String, String> {
    let sets = sets()?;
    let (project, jaeger) = ask::open(&asked.project)?;
    if !asked.replace && sets.exists(&project.name, &asked.name) {
        return Err(format!(
            "there is a set {} already. Choose another name, or add --replace.",
            asked.name
        ));
    }
    let site = project.site();
    let found = ask::finished(&jaeger)?;
    let (pages, left_out) = match &asked.what {
        What::Newest { last, pages } => read_pages(&jaeger, &site, &newest(found, pages, *last)?),
        What::Traces(ids) => of_traces(&jaeger, &site, &found, ids)?,
    };
    if pages.is_empty() {
        return Err(none_left(&left_out));
    }
    let saved = in_parallel(&pages, |page| {
        let id = &page.middle.request.trace_id;
        let trace = jaeger.trace(id).map_err(|error| error.to_string())?;
        let trace = trace.ok_or_else(|| format!("Jaeger has just forgotten trace {id}. Load the pages again."))?;
        SavedPage::new(page.loads.clone(), page.newest_ms, &trace).map_err(|error| error.to_string())
    });
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let set = SavedSet {
        name: asked.name.clone(),
        site,
        saved_at_ms: now.as_millis() as u64,
        pages: saved.into_iter().collect::<Result<_, String>>()?,
    };
    sets.save(&project.name, &set).map_err(|error| error.to_string())?;
    Ok(print::saved(&project.name, &asked.name, &pages, &left_out))
}

pub fn list_or_remove(asked: &SetsAsked) -> Result<String, String> {
    let sets = sets()?;
    match asked {
        SetsAsked::List { project, json } => {
            let found = sets.list(project).map_err(|error| error.to_string())?;
            if *json {
                ask::to_json(&json!({ "project": project, "sets": found.sets, "damaged": found.damaged }))
            } else if found.sets.is_empty() && found.damaged.is_empty() {
                Err(format!(
                    "{project} has no saved sets. `flatline save {project} before` saves the last loads of its pages."
                ))
            } else {
                Ok(print::sets(project, &found))
            }
        }
        SetsAsked::Remove { project, name } => {
            if sets.remove(project, name).map_err(|error| error.to_string())? {
                Ok(format!("Removed the set {name}."))
            } else {
                Err(no_set(&sets, project, name))
            }
        }
    }
}

/// Two sets of loads of several pages, of which one at least was saved.
pub struct SetPair {
    pub before: String,
    pub after: String,
    pub pages: Vec<Pair>,
    pub left_out: Vec<LeftOut>,
}

pub fn compare_sets(asked: &Compare) -> Result<String, String> {
    let pair = pair_of(asked)?;
    if let Some(page) = &asked.page {
        let one = only(&pair, page)?;
        return if asked.json {
            ask::to_json(&one.json())
        } else {
            Ok(one.text())
        };
    }
    if asked.json {
        ask::to_json(&pair.json())
    } else {
        Ok(print::comparison(&pair))
    }
}

pub fn pair_of(asked: &Compare) -> Result<SetPair, String> {
    let sets = sets()?;
    let mut sides = Sides {
        project: &asked.project,
        sets: &sets,
        jaeger: None,
        left_out: Vec::new(),
    };
    let before = sides.read(&asked.before)?;
    let mut left_out = Vec::new();
    let after = match &asked.after {
        Some(after) => sides.read(after)?,
        None => {
            let (jaeger, site) = sides.jaeger()?;
            let found = ask::finished(jaeger)?;
            let later = before.iter().map(|page| {
                let is_later = |one: &&Finished| {
                    is_same_address(&one.request, &page.middle.request) && one.request.started_at_ms > page.newest_ms
                };
                // As many as there were before, so that a first load, which fills the caches, isn't one of them.
                found.iter().filter(is_later).take(page.loads.len()).cloned().collect()
            });
            let later: Vec<Vec<Finished>> = later.filter(|loads: &Vec<Finished>| !loads.is_empty()).collect();
            let (after, problems) = read_pages(jaeger, site, &later);
            left_out = problems;
            after
        }
    };
    left_out.append(&mut sides.left_out);
    pair_up(asked, before, after, left_out)
}

/// The page that was meant, or why it isn't there.
pub fn only<'a>(pair: &'a SetPair, page: &Page) -> Result<&'a Pair, String> {
    let request = |one: &&Pair| one.before.middle.request.clone();
    let mut found: Vec<&Pair> = pair.pages.iter().filter(|one| page.is(&request(one))).collect();
    // A set often has a page with and without values after its `?`, or a form that was opened and sent.
    let narrower: [&dyn Fn(&Request) -> bool; 2] = [&|one| page.is_exactly(one), &|one| one.method == "GET"];
    for is_meant in narrower {
        if found.len() > 1 && found.iter().any(|one| is_meant(&request(one))) {
            found.retain(|one| is_meant(&request(one)));
        }
    }
    match found[..] {
        [one] => Ok(one),
        [] => Err(match pair.left_out.iter().find(|one| page.is(&one.request)) {
            Some(one) => format!("{} can’t be compared: {}", one.page(), one.why),
            None => format!("{} isn’t in both of these sets.", page.name()),
        }),
        _ => {
            let names: Vec<String> = found.iter().map(|one| name(&request(one))).collect();
            Err(format!(
                "{} can be: {}. Type one of those.",
                page.name(),
                names.join(", ")
            ))
        }
    }
}

/// Puts the loads of the same page next to each other.
fn pair_up(
    asked: &Compare,
    before: Vec<Loads>,
    mut after: Vec<Loads>,
    mut left_out: Vec<LeftOut>,
) -> Result<SetPair, String> {
    let label = |side: Option<&Side>| match side {
        None => "the newest loads".to_owned(),
        Some(Side::Set(name)) => format!("the set {name}"),
        Some(Side::Pinned) => "the pinned request".to_owned(),
        Some(Side::Traces(ids)) if ids.len() == 1 => "1 trace".to_owned(),
        Some(Side::Traces(ids)) => format!("{} traces", ids.len()),
    };
    let mut pages = Vec::new();
    for was in before {
        let request = was.middle.request.clone();
        let same = |now: &Loads| is_same_address(&was.middle.request, &now.middle.request);
        match after.iter().position(same) {
            Some(at) => match Pair::new(was, after.remove(at), asked.before == Side::Pinned) {
                Ok(pair) => pages.push(pair),
                Err(why) => left_out.push(LeftOut { request, why }),
            },
            None if left_out.iter().any(|one| is_same_address(&one.request, &request)) => {}
            None => left_out.push(LeftOut {
                request,
                why: if asked.after.is_none() {
                    "it wasn’t loaded again after that.".to_owned()
                } else {
                    "it is only in the first set.".to_owned()
                },
            }),
        }
    }
    left_out.extend(after.iter().map(|page| LeftOut {
        request: page.middle.request.clone(),
        why: "it is only in the second set.".to_owned(),
    }));
    if pages.is_empty() {
        return Err(
            if asked.after.is_none() && left_out.iter().all(|one| one.why.contains("loaded again")) {
                format!(
                    "no page of {} was loaded again after that. Load them and try again.",
                    label(Some(&asked.before))
                )
            } else {
                none_left(&left_out)
            },
        );
    }
    Ok(SetPair {
        before: label(Some(&asked.before)),
        after: label(asked.after.as_ref()),
        pages,
        left_out,
    })
}

impl SetPair {
    /// Of the pages that can be compared: the changes on all of them together.
    pub fn changes(&self) -> Vec<flatline_core::ChangeTotal> {
        let pages = self
            .pages
            .iter()
            .map(|page| (&page.before.middle, &page.after.middle, &page.result));
        add_up_changes(&pages.collect::<Vec<_>>())
    }

    pub fn queries(&self) -> Vec<flatline_core::QueryChange> {
        let pages = self.pages.iter().filter(|page| !page.result.other_outcome);
        add_up_queries(&pages.map(|page| page.queries.clone()).collect::<Vec<_>>())
    }

    /// How all pages did together, when they were loaded in turns.
    pub fn all_pages(&self) -> Option<AllPages> {
        let pages = self.pages.iter().filter(|page| !page.result.other_outcome);
        let pages = pages.filter(|page| !(page.before.unchanged || page.after.unchanged));
        let rounds: Vec<Rounds> = pages.map(Pair::rounds).collect::<Option<_>>()?;
        AllPages::of(&rounds.iter().collect::<Vec<_>>())
    }

    pub fn json(&self) -> Value {
        json!({
            "before": self.before,
            "after": self.after,
            "all_pages": self.all_pages(),
            "verdict": print::verdict(self),
            "certain": print::certain(self),
            "note": print::note(self),
            "figures": print::figures(self).iter().map(|(name, unit, before, after)| {
                json!({ "name": name, "unit": unit, "before": before, "after": after })
            }).collect::<Vec<_>>(),
            "findings": self.changes(),
            "queries": self.queries(),
            "pages": self.pages.iter().map(|page| {
                let mut value = page.json();
                value["page"] = json!(name(&page.before.middle.request));
                value
            }).collect::<Vec<_>>(),
            "left_out": problems(&self.left_out),
        })
    }
}

// ---------------------------------------------------------------- what they need

/// What the two sides of a comparison are read from. Two saved sets need no running project.
struct Sides<'a> {
    project: &'a str,
    sets: &'a Sets,
    jaeger: Option<(Jaeger, Site)>,
    /// Of trace IDs: pages of which no load can be used.
    left_out: Vec<LeftOut>,
}

impl Sides<'_> {
    fn jaeger(&mut self) -> Result<(&Jaeger, &Site), String> {
        if self.jaeger.is_none() {
            let (project, jaeger) = ask::open(self.project)?;
            self.jaeger = Some((jaeger, project.site()));
        }
        let (jaeger, site) = self.jaeger.as_ref().ok_or("there is no Jaeger.")?;
        Ok((jaeger, site))
    }

    fn read(&mut self, side: &Side) -> Result<Vec<Loads>, String> {
        match side {
            Side::Set(name) => {
                let set = self.sets.load(self.project, name).map_err(|error| error.to_string())?;
                let set = set.ok_or_else(|| no_set(self.sets, self.project, name))?;
                let read = in_parallel(&set.pages, |page| {
                    let middle = page.analysis(&set.site);
                    Ok(Loads {
                        middle: middle.map_err(|error| format!("the saved set {name} is damaged: {error}"))?,
                        loads: page.loads.clone(),
                        newest_ms: page.newest_ms,
                        left_out: Vec::new(),
                        unchanged: page.unchanged,
                    })
                });
                read.into_iter().collect()
            }
            Side::Traces(ids) => {
                let (jaeger, site) = self.jaeger()?;
                let (pages, mut left_out) = of_traces(jaeger, site, &ask::finished(jaeger)?, ids)?;
                self.left_out.append(&mut left_out);
                Ok(pages)
            }
            Side::Pinned => Err("the pinned request is one page. Compare it with trace IDs of that page.".to_owned()),
        }
    }
}

fn sets() -> Result<Sets, String> {
    Sets::of_user().ok_or_else(|| "without a home folder there are no saved sets.".to_owned())
}

fn no_set(sets: &Sets, project: &str, name: &str) -> String {
    let names: Vec<String> = sets
        .list(project)
        .unwrap_or_default()
        .sets
        .into_iter()
        .map(|set| set.name)
        .collect();
    if names.is_empty() {
        format!("{project} has no set {name}, and no other either. `flatline save {project} {name}` makes it.")
    } else {
        format!("{project} has no set {name}. It has: {}.", names.join(", "))
    }
}

fn none_left(left_out: &[LeftOut]) -> String {
    match left_out {
        [] => "there is no load of a page to use.".to_owned(),
        [one] => format!("{} can’t be used: {}", one.page(), one.why),
        [first, ..] => format!(
            "none of the {} pages can be used. The first, {}: {}",
            left_out.len(),
            first.page(),
            first.why
        ),
    }
}

fn problems(left_out: &[LeftOut]) -> Value {
    let problems = left_out.iter().map(|one| json!({ "page": one.page(), "why": one.why }));
    problems.collect()
}

/// The same page with the same values after its `?`: with others it can show something else.
fn is_same_address(a: &Request, b: &Request) -> bool {
    same_page(a, b) && a.query.as_deref().unwrap_or_default() == b.query.as_deref().unwrap_or_default()
}

/// The newest loads of each page, in the order in which the pages were loaded. `found`: the newest first. Without `pages`
/// those are all pages that answered with 2xx.
pub fn newest(found: Vec<Finished>, pages: &[Page], last: usize) -> Result<Vec<Vec<Finished>>, String> {
    let mut groups: Vec<Vec<Finished>> = Vec::new();
    for one in found {
        let request = &one.request;
        let is_asked = if pages.is_empty() {
            request.page_load && request.status.is_none_or(|status| (200..300).contains(&status))
        } else {
            pages.iter().any(|page| page.is_exactly(request))
        };
        if !is_asked {
            continue;
        }
        match groups
            .iter_mut()
            .find(|group| is_same_address(&group[0].request, request))
        {
            // One that ended another way says nothing about the others.
            Some(group) if group.len() < last && group[0].request.status == request.status => group.push(one),
            Some(_) => {}
            None => groups.push(vec![one]),
        }
    }
    if let Some(page) = pages
        .iter()
        .find(|page| !groups.iter().any(|group| page.is_exactly(&group[0].request)))
    {
        return Err(ask::not_loaded(&page.name()));
    }
    if groups.is_empty() {
        return Err("Jaeger has no load of a page. Load the pages first.".to_owned());
    }
    groups.reverse();
    Ok(groups)
}

/// Refuses a load that says too little: too large to read, or incomplete.
fn usable(load: Analysis) -> Result<Analysis, String> {
    match ask::unusable(&load) {
        None => Ok(load),
        Some(why) if load.request.partial => Err(format!("{why}. Load the page again.")),
        Some(why) => Err(format!("{why}.")),
    }
}

/// Of pages that are used: the loads that aren't.
pub fn loads_left_out<'a>(pages: impl IntoIterator<Item = &'a Loads>) -> Vec<LeftOut> {
    let of_page = |page: &Loads| -> Vec<LeftOut> {
        let loads = page.left_out.iter().map(|(id, why)| LeftOut {
            request: page.middle.request.clone(),
            why: format!("load {id}, because {why}."),
        });
        loads.collect()
    };
    pages.into_iter().flat_map(of_page).collect()
}

/// Reads the loads of each page. A load that can't be used is left out while there are others.
fn read_pages(jaeger: &Jaeger, site: &Site, pages: &[Vec<Finished>]) -> (Vec<Loads>, Vec<LeftOut>) {
    let read = in_parallel(pages, |loads| {
        let mut read = Vec::new();
        let mut problem = None;
        for one in loads {
            match ask::analyse_known(jaeger, site, &one.request) {
                Ok(load) => read.push(load),
                Err(why) => problem = Some(why),
            }
        }
        match problem {
            Some(why) if read.is_empty() => Err(why),
            _ => ask::gather(read),
        }
    });
    let mut left_out = Vec::new();
    let mut good = Vec::new();
    for (result, loads) in read.into_iter().zip(pages) {
        match result {
            Ok(loads) => good.push(loads),
            Err(why) => left_out.push(LeftOut {
                request: loads[0].request.clone(),
                why,
            }),
        }
    }
    (good, left_out)
}

/// Exactly these traces, by page. A page of which none can be used is left out while there are others.
fn of_traces(
    jaeger: &Jaeger,
    site: &Site,
    found: &[Finished],
    ids: &[String],
) -> Result<(Vec<Loads>, Vec<LeftOut>), String> {
    let mut each: Vec<&String> = Vec::new();
    for id in ids {
        if !each.contains(&id) {
            each.push(id);
        }
    }
    let read = in_parallel(&each, |id| {
        let known = found.iter().find(|one| one.request.trace_id == **id);
        ask::analyse(jaeger, site, id, known.map(|one| one.request.started_at_ms))
    });
    let mut pages: Vec<Vec<Analysis>> = Vec::new();
    for load in read {
        let load = load?;
        match pages
            .iter_mut()
            .find(|page| is_same_address(&page[0].request, &load.request))
        {
            Some(page) => page.push(load),
            None => pages.push(vec![load]),
        }
    }
    let is_usable = |loads: &Vec<Analysis>| loads.iter().any(|load| ask::unusable(load).is_none());
    let (good, bad): (Vec<_>, Vec<_>) = pages.into_iter().partition(is_usable);
    let left_out = bad.into_iter().flatten().filter_map(|load| {
        Some(LeftOut {
            why: format!("{}: {}.", load.request.trace_id, ask::unusable(&load)?),
            request: load.request,
        })
    });
    let left_out = left_out.collect();
    let good: Vec<Loads> = good.into_iter().map(ask::gather).collect::<Result<_, _>>()?;
    Ok((good, left_out))
}

/// A few at a time: Jaeger copies a whole trace for every question.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    const AT_ONCE: usize = 4;
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(items.len()) {
            scope.spawn(|| {
                while let Some((at, item)) = {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    items.get(at).map(|item| (at, item))
                } {
                    let result = work(item);
                    done.lock()
                        .unwrap_or_else(|broken| broken.into_inner())
                        .push((at, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|broken| broken.into_inner());
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use flatline_core::{Framework, Trace};

    use super::*;

    fn finished(id: &str, path: &str, second: u64, status: u16) -> Finished {
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(path, query)| (path, Some(query)));
        let request = json!({
            "trace_id": id, "method": "GET", "host": "lab.test", "path": path, "query": query, "status": status,
            "started_at_ms": second * 1000, "page_load": !path.starts_with("/api"), "partial": false,
        });
        Finished {
            request: serde_json::from_value(request).unwrap(),
            duration_ms: 10.0,
        }
    }

    fn ids(pages: &[Vec<Finished>]) -> Vec<Vec<&str>> {
        pages
            .iter()
            .map(|loads| loads.iter().map(|one| one.request.trace_id.as_str()).collect())
            .collect()
    }

    #[test]
    fn takes_the_newest_loads_of_each_page() {
        let found = || {
            vec![
                finished("c3", "/c", 9, 500),
                finished("a4", "/a", 8, 200),
                finished("a3", "/a", 7, 500),
                finished("a2", "/a", 6, 200),
                finished("q1", "/a?page=2", 5, 200),
                finished("x1", "/api/cart", 4, 200),
                finished("a1", "/a", 3, 200),
                finished("b1", "/b", 2, 200),
            ]
        };
        let all = newest(found(), &[], 2).unwrap();
        assert_eq!(ids(&all), [vec!["b1"], vec!["q1"], vec!["a4", "a2"]]);
        // Those that were asked for, whatever they answered. Without a `?` not the ones that have it.
        let page = |text: &str| Page::read(text).unwrap();
        let some = newest(found(), &[page("/a"), page("/c"), page("/api/cart")], 5).unwrap();
        assert_eq!(ids(&some), [vec!["x1"], vec!["a4", "a2", "a1"], vec!["c3"]]);
        let missing = newest(found(), &[page("/a"), page("/d")], 5).unwrap_err();
        assert!(missing.contains("no load of /d"), "{missing}");
        assert!(newest(Vec::new(), &[], 5).unwrap_err().contains("Load the pages first"));
    }

    /// Loads of a page, each with this many queries.
    fn loads(address: &str, name: &str, queries: usize, times: [u64; 3]) -> Loads {
        let (method, path) = address.split_once(' ').unwrap_or(("GET", address));
        let load = |(at, ms): (usize, u64)| {
            let id = format!("{name}{at}{}", path.len());
            let span = |number: usize, parent: &str, start: u64, end: u64, attributes: Value| {
                json!({
                    "traceId": id, "spanId": format!("{number:02}"), "parentSpanId": parent, "name": "PDO::query",
                    "kind": if parent.is_empty() { 2 } else { 3 },
                    "startTimeUnixNano": (start * 1_000_000).to_string(),
                    "endTimeUnixNano": (end * 1_000_000).to_string(), "attributes": attributes,
                })
            };
            let text = |key: &str, value: &str| json!({ "key": key, "value": { "stringValue": value } });
            let mut spans = vec![span(
                99,
                "",
                1000,
                1000 + ms,
                json!([
                    text("http.request.method", method),
                    text("url.path", path.split('?').next().unwrap()),
                    text("url.full", &format!("https://lab.test{path}")),
                    text("server.address", "lab.test"),
                    { "key": "http.response.status_code", "value": { "intValue": 200 } },
                ]),
            )];
            for i in 0..queries {
                let sql = "select * from `tags` where `id` = ?";
                let query = json!([text("db.system.name", "mysql"), text("db.query.text", sql)]);
                spans.push(span(i, "99", 1000 + i as u64, 1001 + i as u64, query));
            }
            let answer = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] } });
            let site = Site {
                name: "lab".to_owned(),
                framework: Framework::Craft,
            };
            Analysis::new(&Trace::from_json(answer.to_string().as_bytes()).unwrap(), &site)
        };
        ask::gather(times.into_iter().enumerate().map(load).collect()).unwrap_or_else(|problem| panic!("{problem}"))
    }

    fn asked(after: Option<&str>) -> Compare {
        Compare {
            project: "lab".to_owned(),
            before: Side::Set("before".to_owned()),
            after: after.map(|name| Side::Set(name.to_owned())),
            page: None,
            json: false,
        }
    }

    #[test]
    fn compares_each_page_with_itself() {
        let before = || {
            vec![
                loads("/a", "a", 30, [100, 101, 102]),
                loads("/bb", "a", 40, [100, 101, 102]),
                loads("/ccc", "a", 5, [100, 101, 102]),
            ]
        };
        let after = vec![
            loads("/bb", "b", 12, [100, 101, 102]),
            loads("/a", "b", 2, [70, 71, 72]),
            loads("/dddd", "b", 2, [70, 71, 72]),
        ];
        let pair = pair_up(&asked(Some("after")), before(), after, Vec::new()).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(pair.pages.len(), 2);
        let left_out: Vec<String> = pair.left_out.iter().map(LeftOut::page).collect();
        assert_eq!(left_out, ["lab.test/ccc", "lab.test/dddd"]);

        let text = print::comparison(&pair);
        for part in [
            "Before  the set before\nAfter   the set after\n",
            "\nFewer queries on 2 of 2 pages (56 fewer).\nFaster on 1 of 2 pages, slower on none.\n",
            "about 1 page in 10 seems faster or slower without any change",
            "  Queries                 70 → 14  -80%\n",
            "  30 → 2 ",
            "  lab.test/a\n",
            "\n  better ",
            "70× → 14×",
            "lab.test/ccc: it is only in the first set.",
        ] {
            assert!(text.contains(part), "{part:?} isn’t in\n{text}");
        }
        let json = pair.json();
        assert_eq!(json["pages"][0]["page"], "lab.test/a");
        assert_eq!(json["pages"][0]["verdict"], "faster");
        assert_eq!(json["pages"][1]["verdict"], "no_difference");
        assert_eq!(json["pages"][0]["counts"][0]["before"], 30);
        assert_eq!(json["queries"][0]["after"], 14);
        assert_eq!(json["left_out"].as_array().unwrap().len(), 2);

        // One page says everything at once.
        let one = |after| {
            let before = vec![loads("/a", "a", 30, [100, 101, 102])];
            pair_up(&asked(None), before, after, Vec::new())
        };
        let pair = one(vec![loads("/a", "b", 2, [70, 71, 72])]).unwrap_or_else(|why| panic!("{why}"));
        assert!(print::comparison(&pair).starts_with("GET lab.test/a\n"));
        let why = one(Vec::new()).err().unwrap();
        assert!(why.contains("no page of the set before was loaded again"), "{why}");
    }

    #[test]
    fn a_page_that_should_not_change_does_not_hide_the_others() {
        // Six rounds of a page: `ms` in each, and loads that start one after the other.
        let turns = |path: &str, name: &str, ms: u64, offset: u64| {
            let mut side = loads(path, name, 3, [ms, ms, ms]);
            let first = side.loads[0].clone();
            side.loads = (0..6)
                .map(|round| flatline_core::Load {
                    round: Some(round),
                    started_at_ms: Some(1000 * (round as u64 + 1) + offset),
                    trace_id: format!("{name}{round}"),
                    ..first.clone()
                })
                .collect();
            side
        };
        let pair = |unchanged: bool| {
            let before = vec![
                turns("/a", "a", 1000, 0),
                Loads {
                    unchanged,
                    ..turns("/same", "a", 1000, 0)
                },
            ];
            let after = vec![turns("/a", "b", 983, 500), turns("/same", "b", 1000, 500)];
            pair_up(&asked(Some("after")), before, after, Vec::new()).unwrap_or_else(|why| panic!("{why}"))
        };
        let first = |pair: &SetPair| print::verdict(pair).lines().next().unwrap().to_owned();
        assert!(first(&pair(false)).starts_with("No clear difference for the typical page"));
        assert_eq!(
            first(&pair(true)),
            "The typical page is faster: in all 6 rounds, by about 1.7% (17 ms)."
        );

        // The typical page is a bit faster, but a slow one takes more than that away.
        let before = vec![turns("/a", "a", 100, 0), turns("/bb", "a", 1000, 0)];
        let after = vec![turns("/a", "b", 90, 500), turns("/bb", "b", 1050, 500)];
        let pair = pair_up(&asked(Some("after")), before, after, Vec::new()).unwrap_or_else(|why| panic!("{why}"));
        assert!(first(&pair).ends_with("by about 2.5%."), "{}", first(&pair));
    }

    #[test]
    fn names_the_pages_that_got_slower_and_those_that_are_an_error() {
        let failed = |path: &str, name: &str, times: [u64; 3], status: u16| {
            let mut side = loads(path, name, 3, times);
            side.middle.request.status = Some(status);
            side
        };
        let before = vec![
            loads("/a", "a", 3, [100, 101, 102]),
            loads("/bb", "a", 3, [100, 101, 102]),
            failed("/ccc", "a", [5, 6, 7], 403),
        ];
        let after = vec![
            loads("/a", "b", 3, [50, 51, 52]),
            loads("/bb", "b", 3, [200, 201, 202]),
            failed("/ccc", "b", [5, 6, 7], 403),
        ];
        let pair = pair_up(&asked(Some("after")), before, after, Vec::new()).unwrap_or_else(|why| panic!("{why}"));
        let text = print::comparison(&pair);
        for part in [
            "Slower on 1 of 3 pages, faster on 1. Slower: lab.test/bb.\n",
            "chance alone does that on 1 page in 10",
            "Answers with status 403 on both sides",
        ] {
            assert!(text.contains(part), "{part:?} isn’t in\n{text}");
        }
        assert!(pair.pages[2].text().contains("Both answer with status 403"));
        assert!(!pair.pages[0].text().contains("status"));
    }

    #[test]
    fn names_the_loads_that_were_left_out() {
        let mut before = loads("/a", "a", 3, [100, 101, 102]);
        before.left_out = vec![("a9".to_owned(), "its trace is incomplete")];
        let left_out = loads_left_out([&before]);
        assert_eq!(left_out[0].page(), "lab.test/a");
        assert_eq!(left_out[0].why, "load a9, because its trace is incomplete.");
        assert!(print::saved("lab", "before", &[before], &[]).contains("Loads left out\n  lab.test/a: load a9"));
    }

    #[test]
    fn finds_the_page_that_was_meant() {
        let addresses = ["/news", "/news?page=2", "/contact", "POST /contact", "/x?a=1", "/x?a=2"];
        let side = |name: &str| addresses.map(|address| loads(address, name, 3, [100, 101, 102]));
        let gone = loads("/en/news", "a", 3, [100, 101, 102]);
        let before = side("a").into_iter().chain([gone]).collect();
        let pair = pair_up(&asked(Some("after")), before, side("b").into(), Vec::new());
        let pair = pair.unwrap_or_else(|why| panic!("{why}"));
        let found = |page: &str| only(&pair, &Page::read(page).unwrap()).map(|one| name(&one.before.middle.request));
        for (page, is) in [
            ("/news", "lab.test/news"),
            ("lab.test/news?page=2", "lab.test/news?page=2"),
            ("/contact", "lab.test/contact"),
            ("/x?a=2", "lab.test/x?a=2"),
        ] {
            assert_eq!(found(page).as_deref(), Ok(is), "{page}");
        }
        let why = |page: &str| found(page).unwrap_err();
        assert_eq!(
            why("/x"),
            "/x can be: lab.test/x?a=1, lab.test/x?a=2. Type one of those."
        );
        assert!(why("/en/news").contains("only in the first set"));
        assert_eq!(why("/ws"), "/ws isn’t in both of these sets.");
        assert!(print::comparison(&pair).contains("  POST lab.test/contact\n"));

        // The other one that has this address is not mentioned in its place.
        let left_out = vec![LeftOut {
            request: loads("POST /contact", "b", 1, [1, 2, 3]).middle.request,
            why: "its trace is incomplete.".to_owned(),
        }];
        let before = vec![
            side("a").into_iter().next().unwrap(),
            loads("/contact", "a", 1, [1, 2, 3]),
        ];
        let after = vec![side("b").into_iter().next().unwrap()];
        let pair = pair_up(&asked(None), before, after, left_out).unwrap_or_else(|why| panic!("{why}"));
        let left_out: Vec<String> = pair.left_out.iter().map(LeftOut::page).collect();
        assert_eq!(left_out, ["POST lab.test/contact", "lab.test/contact"]);
    }

    #[test]
    fn does_all_of_it_in_order() {
        let numbers: Vec<usize> = (0..100).collect();
        let doubled = in_parallel(&numbers, |number| number * 2);
        assert_eq!(doubled, (0..200).step_by(2).collect::<Vec<_>>());
        assert!(in_parallel(&Vec::<usize>::new(), |number| *number).is_empty());
    }
}
