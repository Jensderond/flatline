//! Findings of several pages added up. A small partial that every page renders is a small finding on each of them, and
//! can still be what costs a site the most.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::analysis::Analysis;
use crate::compare::{Change, Comparison, QueryChange, Verdict, What};
use crate::finding::{Evidence, Finding, Kind, Place};
use crate::limits;
use crate::matching::without_numbers;

/// The same problem on one page or more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Total {
    /// These are of the page where it costs the most.
    pub kind: Kind,
    pub subject: String,
    pub place: Place,
    pub dev: bool,
    pub pages: usize,
    pub count: usize,
    pub cost_ms: f64,
    /// Of a large page: of the largest.
    pub bytes: Option<u64>,
    /// Mostly nothing to fix in the code of the site.
    pub framework: bool,
    /// Where to look first: the index of the page, and of the finding in it.
    pub worst: (usize, usize),
}

/// One template over all pages, without its queries and what it renders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateTotal {
    pub name: String,
    pub pages: usize,
    pub count: usize,
    pub own_ms: f64,
}

/// A file of the site that is read again and again. `template`: the one that looks it up most, or none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileTotal {
    pub path: String,
    pub template: Option<String>,
    pub pages: usize,
    pub reads: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rollup {
    /// Errors first, then by cost. What is mostly of the framework comes after that, and what only happens in development
    /// last.
    pub findings: Vec<Total>,
    /// The most expensive first. Of each page only the templates that took the most time are known.
    pub templates: Vec<TemplateTotal>,
    pub files: Vec<FileTotal>,
}

/// What became of one problem on all pages together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeTotal {
    pub what: What,
    pub kind: Kind,
    pub subject: String,
    pub place: Place,
    pub dev: bool,
    pub pages: usize,
    pub before_count: usize,
    pub after_count: usize,
    /// Zero for a large page, which has no cost in time.
    pub before_ms: f64,
    pub after_ms: f64,
    /// Only of large pages: their sizes together.
    pub bytes: Option<[u64; 2]>,
}

/// Equal for what one fix solves on all pages: the same template, or the same queries in one template. Those outside
/// templates have nothing else to tell them apart than their SQL.
fn key(finding: &Finding) -> String {
    let words: Vec<&str> = match &finding.evidence {
        Evidence::Queries(queries) => {
            let kind = match finding.kind {
                Kind::NPlusOne | Kind::RepeatedQuery => "loop",
                kind => kind.label(),
            };
            match &finding.place {
                Place::Template { name, .. } => vec![kind, &finding.subject, name],
                _ if matches!(finding.kind, Kind::SchemaLookups | Kind::TableCheck) => vec![kind],
                _ => {
                    let sql = queries.statements.iter().map(|row| row.normalized.as_str()).min();
                    vec![kind, sql.unwrap_or_default()]
                }
            }
        }
        Evidence::Template(template) => match &finding.place {
            Place::Template { name, .. } => vec!["template", &template.engine, &template.part, name],
            _ => vec!["template", &template.engine, &template.part],
        },
        Evidence::Http(call) => {
            let address = without_numbers(call.url.split(['?', '#']).next().unwrap_or_default());
            return [finding.kind.label(), &call.method, &address].join("\n");
        }
        Evidence::Error(error) => {
            let origin = error.origin.as_deref().unwrap_or_default();
            return ["error", &error.exception, &without_numbers(&error.message), origin].join("\n");
        }
        Evidence::Files(_) | Evidence::Gap { .. } | Evidence::Page { .. } | Evidence::MissingFile { .. } => {
            vec![finding.kind.label()]
        }
    };
    words.join("\n")
}

/// Adds up what has the same key, in the order of the first of each.
struct Sums<K, T> {
    index: HashMap<K, usize>,
    sums: Vec<T>,
    /// The page that was added last, so that each page counts once.
    last_page: Vec<usize>,
}

impl<K: std::hash::Hash + Eq, T> Sums<K, T> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            sums: Vec::new(),
            last_page: Vec::new(),
        }
    }

    /// The sum with this key, and whether this page is new to it. Pages have to come one after the other.
    fn of(&mut self, key: K, page: usize, start: impl FnOnce() -> T) -> (&mut T, bool) {
        let Self { index, sums, last_page } = self;
        let at = *index.entry(key).or_insert_with(|| {
            sums.push(start());
            last_page.push(usize::MAX);
            sums.len() - 1
        });
        let is_new = std::mem::replace(&mut last_page[at], page) != page;
        (&mut sums[at], is_new)
    }
}

/// One request of each page.
pub fn roll_up(pages: &[Analysis]) -> Rollup {
    let mut findings: Sums<String, (Total, f64)> = Sums::new();
    let mut templates: Sums<&str, TemplateTotal> = Sums::new();
    let mut files: Sums<(&str, Option<&str>), FileTotal> = Sums::new();
    for (page, analysis) in pages.iter().enumerate() {
        for (at, finding) in analysis.findings.iter().enumerate() {
            let framework =
                |finding: &Finding| matches!(&finding.evidence, Evidence::Files(files) if files.is_mostly_framework());
            let bytes = match finding.evidence {
                Evidence::Page { bytes } => Some(bytes),
                _ => None,
            };
            let start = || Total {
                kind: finding.kind,
                subject: finding.subject.clone(),
                place: finding.place.clone(),
                dev: finding.dev,
                pages: 0,
                count: 0,
                cost_ms: 0.0,
                bytes,
                framework: framework(finding),
                worst: (page, at),
            };
            let ((sum, most), is_new) = findings.of(key(finding), page, || (start(), 0.0));
            let size = bytes.map_or(finding.cost_ms, |bytes| bytes as f64);
            if size > *most {
                *most = size;
                let (pages, count, cost_ms, dev) = (sum.pages, sum.count, sum.cost_ms, sum.dev);
                *sum = Total {
                    pages,
                    count,
                    cost_ms,
                    dev,
                    ..start()
                };
            }
            sum.dev &= finding.dev;
            sum.pages += usize::from(is_new);
            sum.count += finding.count;
            sum.cost_ms += finding.cost_ms;

            if let Evidence::Files(evidence) = &finding.evidence {
                for reread in evidence.rereads() {
                    for file in reread.files {
                        let start = || FileTotal {
                            path: file.path.clone(),
                            template: reread.template.map(str::to_owned),
                            pages: 0,
                            reads: 0,
                        };
                        let (sum, is_new) = files.of((file.path.as_str(), reread.template), page, start);
                        sum.pages += usize::from(is_new);
                        sum.reads += file.reads;
                    }
                }
            }
        }
        for template in analysis.templates.iter().flatten() {
            let start = || TemplateTotal {
                name: template.name.clone(),
                pages: 0,
                count: 0,
                own_ms: 0.0,
            };
            let (sum, is_new) = templates.of(template.name.as_str(), page, start);
            sum.pages += usize::from(is_new);
            // Its blocks and macros are other rows of the same name.
            if matches!(template.part.as_str(), "" | "render" | "embed") {
                sum.count += template.count;
            }
            sum.own_ms += template.own_ms;
        }
    }
    let mut findings: Vec<Total> = findings.sums.into_iter().map(|(total, _)| total).collect();
    findings.sort_by(|a, b| {
        let rank = |total: &Total| (total.dev, total.kind != Kind::Error, total.framework);
        rank(a).cmp(&rank(b)).then(b.cost_ms.total_cmp(&a.cost_ms))
    });
    let mut templates = templates.sums;
    templates.sort_by(|a, b| b.own_ms.total_cmp(&a.own_ms));
    let mut files = files.sums;
    files.sort_by_key(|file| std::cmp::Reverse(file.reads));
    Rollup {
        findings,
        templates,
        files,
    }
}

/// The changes on several pages together, the largest difference first and what stayed the same last. Pages that ended
/// another way are left out: that says nothing about what is gone.
pub fn add_up_changes(pages: &[(&Analysis, &Analysis, &Comparison)]) -> Vec<ChangeTotal> {
    let mut sums: Sums<String, (ChangeTotal, Vec<What>)> = Sums::new();
    for (page, (before, after, comparison)) in pages.iter().enumerate() {
        if comparison.verdict == Verdict::NotComparable {
            continue;
        }
        for change in &comparison.changes {
            let now = change.current.first().map(|i| &after.findings[*i]);
            let Some(finding) = now.or(change.pinned.first().map(|i| &before.findings[*i])) else {
                continue;
            };
            let start = || ChangeTotal {
                what: What::Same,
                kind: finding.kind,
                subject: finding.subject.clone(),
                place: finding.place.clone(),
                dev: finding.dev,
                pages: 0,
                before_count: 0,
                after_count: 0,
                before_ms: 0.0,
                after_ms: 0.0,
                bytes: None,
            };
            let ((sum, whats), is_new) = sums.of(key(finding), page, || (start(), Vec::new()));
            let Change {
                pinned_ms, current_ms, ..
            } = change;
            sum.pages += usize::from(is_new);
            sum.dev &= change.dev;
            sum.before_ms += pinned_ms.unwrap_or(0.0);
            sum.after_ms += current_ms.unwrap_or(0.0);
            sum.before_count += change.pinned_count.unwrap_or(0);
            sum.after_count += change.current_count.unwrap_or(0);
            if let Some([before, after]) = change.bytes {
                let [was, now] = sum.bytes.unwrap_or_default();
                sum.bytes = Some([was + before, now + after]);
            }
            whats.push(change.what);
        }
    }
    let sums = sums.sums.into_iter().map(|(mut sum, whats)| {
        sum.what = what(&sum, &whats);
        sum
    });
    let mut sums: Vec<ChangeTotal> = sums.collect();
    let moved = |total: &ChangeTotal| (total.after_ms - total.before_ms).abs();
    sums.sort_by(|a, b| {
        let rank = |total: &ChangeTotal| (total.dev, total.what == What::Same);
        rank(a).cmp(&rank(b)).then(moved(b).total_cmp(&moved(a)))
    });
    sums
}

/// Gone or new only when it is on every page, else by the sums, with the limits that hold for one page.
fn what(sum: &ChangeTotal, whats: &[What]) -> What {
    let first = whats[0];
    if whats.iter().all(|what| *what == first) {
        return first;
    }
    let share = |was: f64, now: f64| (now - was).abs() >= was * limits::CHANGED_SHARE;
    // These have no time to add up. Solved on one page and nowhere worse is better.
    if matches!(sum.kind, Kind::Error | Kind::LargePage) {
        let is_any = |some: [What; 2]| whats.iter().any(|what| some.contains(what));
        return match (is_any([What::Gone, What::Better]), is_any([What::New, What::Worse])) {
            (true, false) => What::Better,
            (false, true) => What::Worse,
            (false, false) => What::Same,
            (true, true) => {
                let [was, now] = match sum.bytes {
                    Some(bytes) => bytes.map(|bytes| bytes as f64),
                    None => [sum.before_count as f64, sum.after_count as f64],
                };
                match (share(was, now), now < was) {
                    (false, _) => What::Same,
                    (true, true) => What::Better,
                    (true, false) => What::Worse,
                }
            }
        };
    }
    let ms = sum.after_ms - sum.before_ms;
    let count = sum.after_count as f64 - sum.before_count as f64;
    let in_time = ms.abs() >= limits::CHANGED_MS && share(sum.before_ms, sum.after_ms);
    let in_count = count.abs() >= limits::CHANGED_COUNT
        && share(sum.before_count as f64, sum.after_count as f64)
        && count * ms > 0.0;
    match (in_time || in_count, ms < 0.0) {
        (false, _) => What::Same,
        (true, true) => What::Better,
        (true, false) => What::Worse,
    }
}

/// The queries that ran more or less often, over all pages.
pub fn add_up_queries(pages: &[Vec<QueryChange>]) -> Vec<QueryChange> {
    let mut sums: Sums<u64, QueryChange> = Sums::new();
    for (page, changes) in pages.iter().enumerate() {
        for change in changes {
            let start = || QueryChange {
                sql: change.sql.clone(),
                id: change.id,
                before: 0,
                after: 0,
            };
            let (sum, _) = sums.of(change.id, page, start);
            sum.before += change.before;
            sum.after += change.after;
        }
    }
    let mut changes = sums.sums;
    changes.retain(|change| change.before != change.after);
    changes.sort_by_key(|change| std::cmp::Reverse(change.before.abs_diff(change.after)));
    changes
}
