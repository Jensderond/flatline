//! What changed between a pinned request and another one of the same page.

use serde::{Deserialize, Serialize};

use crate::analysis::{Analysis, Layer, Request};
use crate::finding::{Evidence, Finding, Kind};
use crate::limits;
use crate::matching::{self, Match};
use crate::rounds::Rounds;
use crate::sql::{self, Verb};
use crate::texts::{count, counted, listed, one_line, time};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    /// `0.58 s faster` or `About as fast`. When the two had another outcome: which one failed.
    pub headline: String,
    /// What the headline says about the time.
    pub verdict: Verdict,
    /// What one did more of than the other. Of two sets only what every load agrees on.
    pub counts: Vec<CountChange>,
    /// `N+1 query is gone. 1 new finding.`
    pub summary: String,
    /// One of the two failed or redirected, or this one has another error, so a difference says nothing about the code:
    /// `changes` holds only the errors that are new.
    pub other_outcome: bool,
    /// Which values in the addresses differ, if any: the page can show something else then.
    pub other_values: Option<String>,
    /// That a difference between two runs can be noise.
    pub note: String,
    pub figures: Vec<Figure>,
    /// Gone and better first, then new and worse; what only happens in development last.
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Faster,
    Slower,
    /// About as fast, or the times of two sets overlap.
    NoDifference,
    /// Another outcome, so the times say nothing about each other.
    NotComparable,
}

/// Another number of queries, templates or file lookups. That is no noise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CountChange {
    pub what: Counted,
    pub before: usize,
    pub after: usize,
    /// The two are without the queries that only run in development, because one side had more of those.
    pub without_dev: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Counted {
    Queries,
    Templates,
    Files,
}

impl Counted {
    pub fn name(self, n: usize) -> &'static str {
        match (self, n) {
            (Self::Queries, 1) => "query",
            (Self::Queries, _) => "queries",
            (Self::Templates, 1) => "template render",
            (Self::Templates, _) => "template renders",
            (Self::Files, 1) => "file lookup",
            (Self::Files, _) => "file lookups",
        }
    }
}

/// One load of a page in short: what tells it from the other loads of its set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub trace_id: String,
    pub duration_ms: f64,
    pub queries: usize,
    /// Questions about the structure of tables, which are in `queries` too.
    pub schema_queries: usize,
    /// `None` when not measured.
    pub templates: Option<usize>,
    pub files: Option<usize>,
    /// In milliseconds since 1970. Sets that were saved before version 0.5.0 don't have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    /// Of loads of two versions in turns: in which turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<usize>,
}

impl Load {
    pub fn of(analysis: &Analysis) -> Self {
        let totals = &analysis.totals;
        Self {
            trace_id: analysis.request.trace_id.clone(),
            duration_ms: totals.duration_ms,
            queries: totals.queries,
            schema_queries: totals.schema_queries,
            templates: totals.templates.as_ref().map(|templates| templates.renders),
            files: totals.files.as_ref().map(|files| files.lookups),
            started_at_ms: (analysis.request.started_at_ms > 0).then_some(analysis.request.started_at_ms),
            round: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub name: String,
    pub unit: Unit,
    /// `None` when not measured.
    pub pinned: Option<f64>,
    pub current: Option<f64>,
    /// Relative to the pinned request: -0.5 is half. `None` when it is about the same or can't be said.
    pub change: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Ms,
    Count,
    Bytes,
}

/// What became of one problem. Loops that became one, or one that was split, are one change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub what: What,
    /// Indexes in the findings of the pinned request and of the current one, most expensive first. Never both empty.
    pub pinned: Vec<usize>,
    pub current: Vec<usize>,
    /// What it cost in each, also when it stayed just under the limits there. `None` when it wasn't there, and for a
    /// large page.
    pub pinned_ms: Option<f64>,
    pub current_ms: Option<f64>,
    /// How often it happened in each, in the same way.
    pub pinned_count: Option<usize>,
    pub current_count: Option<usize>,
    /// Only of a large page: the size of both, whatever the limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<[u64; 2]>,
    pub dev: bool,
    /// Asks for attention: new, failed or much worse, and expensive.
    pub alarm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Gone,
    Better,
    New,
    Worse,
    Same,
}

const NOTE: &str =
    "These are two single runs, so a small difference can be noise. Load the page a few times to be sure.";

/// Only requests of the same page can be compared. Its query doesn't matter here: `?page=2` is still the same code.
/// One project can have many sites, which all have a `/`.
pub fn same_page(a: &Request, b: &Request) -> bool {
    let other_host = a.host.as_ref().zip(b.host.as_ref()).is_some_and(|(a, b)| a != b);
    a.method == b.method && a.path == b.path && !other_host
}

/// `This address has ?page=3, the pinned one ?page=2.` Only what isn't the same in both.
fn other_values(pinned: &Request, current: &Request) -> Option<String> {
    let parts = |request: &Request| -> Vec<String> {
        let parts = request.query.iter().flat_map(|query| query.split('&'));
        parts.filter(|part| !part.is_empty()).map(str::to_owned).collect()
    };
    let (was, now) = (parts(pinned), parts(current));
    let only_in = |these: &[String], others: &[String]| {
        let own: Vec<&str> = these
            .iter()
            .filter(|part| !others.contains(part))
            .map(String::as_str)
            .collect();
        (!own.is_empty()).then(|| one_line(&format!("?{}", own.join("&"))))
    };
    match (only_in(&was, &now), only_in(&now, &was)) {
        (None, None) => None,
        (Some(was), Some(now)) => Some(format!("This address has {now}, the pinned one {was}.")),
        (None, Some(now)) => Some(format!("This address has {now}, the pinned one doesn’t.")),
        (Some(was), None) => Some(format!("The pinned address has {was}, this one doesn’t.")),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Page,
    Redirect,
    Refused,
    Failed,
}

/// A page of which the trace has no status is taken for one that worked.
fn outcome(request: &Request) -> Outcome {
    match request.status.unwrap_or(200) {
        // The page was made, but the browser had it already.
        304 => Outcome::Page,
        status => match status / 100 {
            3 => Outcome::Redirect,
            4 => Outcome::Refused,
            5.. => Outcome::Failed,
            _ => Outcome::Page,
        },
    }
}

pub fn compare(pinned: &Analysis, current: &Analysis) -> Comparison {
    let mut changes = changes(pinned, current);
    let is_new_error = |change: &Change| {
        let mut now = change.current.iter().map(|i| &current.findings[*i]);
        let failed = now.any(|finding| matches!(finding.kind, Kind::Error | Kind::FailedHttpCall));
        change.what == What::New && !change.dev && failed
    };
    let mut figures = figures(pinned, current);
    let (was, now) = (outcome(&pinned.request), outcome(&current.request));
    let other_outcome = was != now || changes.iter().any(is_new_error);
    if !other_outcome {
        let (was, now) = (pinned.totals.duration_ms, current.totals.duration_ms);
        let moved = headline(&changes, was, now);
        let mut summary = summary(&changes, pinned, current);
        if moved.is_none() && (now - was).abs() >= was * limits::UNEXPLAINED_SHARE {
            // On a small page that can be +125%, right below "About as fast".
            summary = format!(
                "{summary} A difference of {} is within the noise.",
                difference(was, now)
            );
        }
        let verdict = match moved {
            None => Verdict::NoDifference,
            Some(_) if now < was => Verdict::Faster,
            Some(_) => Verdict::Slower,
        };
        let (before, after) = (Load::of(pinned), Load::of(current));
        return Comparison {
            headline: moved.unwrap_or_else(|| "About as fast".to_owned()),
            verdict,
            counts: counts(
                std::slice::from_ref(&before),
                std::slice::from_ref(&after),
                &before,
                &after,
            ),
            summary,
            other_outcome,
            other_values: other_values(&pinned.request, &current.request),
            note: NOTE.to_owned(),
            figures,
            changes,
        };
    }

    // A page that fails is quick and has few findings, but that is no improvement.
    changes.retain(is_new_error);
    for figure in &mut figures {
        figure.change = None;
    }
    let not_found = |analysis: &Analysis| matches!(analysis.request.status, Some(404 | 410));
    let headline = match (was, now) {
        (Outcome::Failed, Outcome::Failed) => "This request has another error than the pinned one",
        _ if was == now => "This request has an error that the pinned one doesn’t",
        (_, Outcome::Failed) => "This request failed, the pinned one didn’t",
        (_, Outcome::Redirect) => "This request redirects, the pinned one didn’t",
        (_, Outcome::Refused) if not_found(current) => "This page wasn’t found, the pinned one was",
        (_, Outcome::Refused) => "This request was refused, the pinned one wasn’t",
        (Outcome::Failed, _) => "The pinned request failed, this one didn’t",
        (Outcome::Redirect, _) => "The pinned request redirected, this one didn’t",
        (Outcome::Refused, _) if not_found(pinned) => "The pinned page wasn’t found, this one was",
        _ => "The pinned request was refused, this one wasn’t",
    };
    let status = |analysis: &Analysis| analysis.request.status.unwrap_or(200);
    let summary = if status(pinned) == status(current) {
        format!("Both have status {}.", status(current))
    } else {
        format!("Status {} instead of {}.", status(current), status(pinned))
    };
    // The pinned one stays as it is.
    let advice = if now == Outcome::Page && changes.is_empty() {
        "Pin this request to compare the next ones with it."
    } else {
        "Load the page again once it works."
    };
    Comparison {
        headline: headline.to_owned(),
        verdict: Verdict::NotComparable,
        counts: Vec::new(),
        summary,
        other_outcome,
        other_values: other_values(&pinned.request, &current.request),
        note: format!("So the figures don’t say whether a change in the code helped. {advice}"),
        figures,
        changes,
    }
}

/// Of what every load of one side did more often than every load of the other. That is no noise, however little time it
/// takes. The figures are those of the loads in the middle.
fn counts(before: &[Load], after: &[Load], was: &Load, now: &Load) -> Vec<CountChange> {
    // Questions about the structure of tables come and go with the caches.
    let own = |load: &Load| load.queries.saturating_sub(load.schema_queries);
    // Before version 0.5.0, which didn't save when a load started, more kinds of queries counted as those questions.
    let is_old = |loads: &[Load]| loads.iter().any(|load| load.started_at_ms.is_none());
    let count_alike = is_old(before) == is_old(after);
    let as_much_dev = was.queries - own(was) == now.queries - own(now);
    type Read<'a> = &'a dyn Fn(&Load) -> Option<usize>;
    let figures: [(Counted, Read); 3] = [
        (Counted::Queries, &|load| Some(own(load))),
        (Counted::Templates, &|load| load.templates),
        (Counted::Files, &|load| load.files),
    ];
    let figures = figures
        .into_iter()
        .filter(|(what, _)| count_alike || *what != Counted::Queries);
    let changes = figures.filter_map(|(what, read)| {
        let range = |loads: &[Load]| -> Option<(usize, usize)> {
            let all: Vec<usize> = loads.iter().map(read).collect::<Option<_>>()?;
            Some((*all.iter().min()?, *all.iter().max()?))
        };
        let (old, new) = (range(before)?, range(after)?);
        let (before, after) = (read(was)?, read(now)?);
        let is_certain = new.1 < old.0 || old.1 < new.0;
        if !is_certain || (before.abs_diff(after) as f64) < before as f64 * limits::SAME_FIGURE {
            return None;
        }
        let without_dev = what == Counted::Queries && !as_much_dev;
        // Else as they stand among the figures.
        let dev = if what == Counted::Queries && as_much_dev {
            was.queries - own(was)
        } else {
            0
        };
        Some(CountChange {
            what,
            before: before + dev,
            after: after + dev,
            without_dev,
        })
    });
    changes.collect()
}

/// `None` when they are about as fast.
fn headline(changes: &[Change], was: f64, now: f64) -> Option<String> {
    // A difference that no finding explains is more likely to be noise.
    let explains = if now < was {
        [What::Gone, What::Better]
    } else {
        [What::New, What::Worse]
    };
    let explained = changes
        .iter()
        // The size of the page explains nothing of the time that PHP takes.
        .any(|change| explains.contains(&change.what) && !change.dev && change.bytes.is_none());
    let (share, least_ms) = if explained {
        (limits::ABOUT_AS_FAST, limits::ABOUT_AS_FAST_MS)
    } else {
        (limits::UNEXPLAINED_SHARE, limits::UNEXPLAINED_DIFFERENCE_MS)
    };
    let moved = (now - was).abs();
    if moved < was * share || moved < least_ms {
        return None;
    }
    let word = if now < was { "faster" } else { "slower" };
    Some(format!("{} {word}", difference(was, now)))
}

/// From the figures as they are shown, so that the sum is right on screen.
fn difference(a: f64, b: f64) -> String {
    if a.max(b) >= 999.5 {
        format!("{:.2} s", ((a / 10.0).round() - (b / 10.0).round()).abs() / 100.0)
    } else {
        time((a.round() - b.round()).abs())
    }
}

/// What is gone and new. Without those, what got better or worse.
fn summary(changes: &[Change], pinned: &Analysis, current: &Analysis) -> String {
    let real = |what| changes.iter().filter(move |change| change.what == what && !change.dev);
    let label = |change: &Change| {
        let now = change.current.first().map(|i| &current.findings[*i]);
        let finding = now.or(change.pinned.first().map(|i| &pinned.findings[*i]));
        finding.map_or("", |finding| finding.kind.label())
    };
    let say = |what, one: &str, many: &str| match (real(what).count(), real(what).next()) {
        (1, Some(change)) => Some(format!("{} {one}.", label(change))),
        (0, _) => None,
        (n, _) => Some(format!("{n} findings {many}.")),
    };
    let new = match real(What::New).count() {
        0 => None,
        1 => Some("1 new finding.".to_owned()),
        n => Some(format!("{n} new findings.")),
    };
    let mut out: Vec<String> = [say(What::Gone, "is gone", "are gone"), new]
        .into_iter()
        .flatten()
        .collect();
    if out.is_empty() {
        let moved = [
            say(What::Worse, "got worse", "got worse"),
            say(What::Better, "got better", "got better"),
        ];
        out.extend(moved.into_iter().flatten());
    }
    if out.is_empty() {
        "The same findings as before.".to_owned()
    } else {
        out.join(" ")
    }
}

fn figures(pinned: &Analysis, current: &Analysis) -> Vec<Figure> {
    let figure = |name: &str, unit: Unit, read: fn(&Analysis) -> Option<f64>| {
        let (was, now) = (read(pinned), read(current));
        let change = was
            .zip(now)
            .filter(|(was, _)| *was > 0.0)
            .map(|(was, now)| now / was - 1.0);
        Figure {
            name: name.to_owned(),
            unit,
            pinned: was,
            current: now,
            change: change.filter(|c| c.abs() >= limits::SAME_FIGURE),
        }
    };
    let mut figures = vec![
        figure("Duration", Unit::Ms, |a| Some(a.totals.duration_ms)),
        figure("Without HTTP", Unit::Ms, |a| Some(a.totals.without_http_ms)),
        figure("Queries", Unit::Count, |a| Some(a.totals.queries as f64)),
        figure("Templates", Unit::Count, |a| {
            a.totals.templates.as_ref().map(|templates| templates.renders as f64)
        }),
        figure("File lookups", Unit::Count, |a| {
            a.totals.files.as_ref().map(|files| files.lookups as f64)
        }),
    ];
    // Older versions of the add-on don't measure it, and then there is nothing to say.
    let size = figure("Size", Unit::Bytes, |a| {
        a.totals.answer.map(|answer| answer.bytes as f64)
    });
    figures.extend(Some(size).filter(|size| size.pinned.is_some() && size.current.is_some()));
    figures
}

/// What became of a page that is over the limit in one of the two at least. `was` and `now`: whether it stayed under it
/// there, and its size.
fn what_of_size(was: (bool, u64), now: (bool, u64)) -> What {
    let is_solved = |whole: u64, left: u64| (left as f64) < whole as f64 * limits::STILL_THERE;
    let (before, after) = (was.1 as f64, now.1 as f64);
    if now.0 && is_solved(was.1, now.1) {
        What::Gone
    } else if was.0 && is_solved(now.1, was.1) {
        What::New
    } else if (after - before).abs() < before * limits::CHANGED_SHARE {
        What::Same
    } else if after < before {
        What::Better
    } else {
        What::Worse
    }
}

fn changes(pinned: &Analysis, current: &Analysis) -> Vec<Change> {
    let mut rows: Vec<(Change, f64)> = Vec::new();
    for found in matching::find(pinned, current) {
        let over = |some: &[&Finding], analysis: &Analysis| -> Vec<usize> {
            let index = |finding: &&Finding| analysis.findings.iter().position(|other| std::ptr::eq(other, *finding));
            some.iter().filter_map(index).collect()
        };
        let (was, now) = (over(&found.pinned, pinned), over(&found.current, current));
        // Both stayed under the limits, or one of the two couldn't have had it.
        if was.is_empty() && now.is_empty() || !can_be_compared(&found, pinned, current) {
            continue;
        }
        let (mut left_was, mut left_now) = (Amount::of(&found.pinned), Amount::of(&found.current));
        // Of the one that is over its limit.
        let kind = match now.first() {
            Some(i) => current.findings[*i].kind,
            None => pinned.findings[was[0]].kind,
        };
        if kind == Kind::UnexplainedPhpTime {
            // Queries that come or go only cut it in other pieces, so what is left follows from all time of PHP.
            let more = php_ms(current) - php_ms(pinned);
            if now.is_empty() {
                left_now = left_was.and_then(|was| was.php_left(-more));
            } else if was.is_empty() {
                left_was = left_now.and_then(|now| now.php_left(more));
            }
        }
        if kind == Kind::DuplicateQuery {
            // Under its limit no text runs twice, so what is left are other queries, each of which runs once.
            if now.is_empty() && are_literal(&found.current) {
                left_now = left_now.map(|left| Amount { count: 1.0, ..left });
            }
            if was.is_empty() && are_literal(&found.pinned) {
                left_was = left_was.map(|left| Amount { count: 1.0, ..left });
            }
        }
        let sizes = [pinned, current].map(|analysis| analysis.totals.answer.map(|answer| answer.bytes));
        let bytes = match sizes {
            [Some(was), Some(now)] if kind == Kind::LargePage => Some([was, now]),
            _ => None,
        };
        let what = match bytes {
            Some([before, after]) => what_of_size((was.is_empty(), before), (now.is_empty(), after)),
            None => what(kind, (was.is_empty(), left_was), (now.is_empty(), left_now)),
        };
        let ms = |amount: Option<Amount>| amount.filter(|_| bytes.is_none()).map(|amount| amount.ms);
        let often = |amount: Option<Amount>| amount.map(|amount| amount.count as usize);
        let (was_ms, now_ms) = (ms(left_was), ms(left_now));
        let any = |indexes: &[usize], is: fn(&Finding) -> bool, analysis: &Analysis| {
            indexes.iter().any(|i| is(&analysis.findings[*i]))
        };
        let alarm = any(&now, |finding| finding.alarm, current)
            && match what {
                What::New => true,
                What::Worse => now_ms.unwrap_or(0.0) >= was_ms.unwrap_or(0.0) * (1.0 + limits::MUCH_WORSE_SHARE),
                _ => false,
            };
        let dev = if now.is_empty() {
            any(&was, |finding| finding.dev, pinned)
        } else {
            any(&now, |finding| finding.dev, current)
        };
        let size = (now_ms.unwrap_or(0.0) - was_ms.unwrap_or(0.0)).abs();
        let change = Change {
            what,
            pinned: was,
            current: now,
            pinned_ms: was_ms,
            current_ms: now_ms,
            pinned_count: often(left_was),
            current_count: often(left_now),
            bytes,
            dev,
            alarm,
        };
        rows.push((change, size));
    }
    rows.sort_by(|(a, a_size), (b, b_size)| (a.dev, a.what).cmp(&(b.dev, b.what)).then(b_size.total_cmp(a_size)));
    rows.into_iter().map(|(change, _)| change).collect()
}

/// Whether the SQL of these queries says which of them are the same.
fn are_literal(findings: &[&Finding]) -> bool {
    findings.iter().all(|finding| match &finding.evidence {
        Evidence::Queries(queries) => queries.statements.iter().all(|row| row.literal),
        _ => false,
    })
}

/// How much there is of a problem.
#[derive(Clone, Copy)]
struct Amount {
    count: f64,
    ms: f64,
}

impl Amount {
    /// `None` when there is nothing of it.
    fn of(findings: &[&Finding]) -> Option<Self> {
        (!findings.is_empty()).then(|| Self {
            count: findings.iter().map(|finding| finding.count).sum::<usize>() as f64,
            ms: findings.iter().map(|finding| finding.cost_ms).sum(),
        })
    }

    /// When PHP takes this much less in all.
    fn php_left(self, less: f64) -> Option<Self> {
        let ms = self.ms - less.max(0.0);
        (ms > 0.0).then_some(Self { ms, ..self })
    }
}

/// `was` and `now`: whether it stayed under the limits there, and how much there was of it.
fn what(kind: Kind, was: (bool, Option<Amount>), now: (bool, Option<Amount>)) -> What {
    // Less than half of it is left: in time, and also in count when that is what its limit is about.
    let is_solved = |whole: Option<Amount>, left: Option<Amount>| {
        let (Some(whole), Some(left)) = (whole, left) else {
            return true;
        };
        let in_time = left.ms < whole.ms * limits::STILL_THERE;
        let in_count = left.count < whole.count * limits::STILL_THERE;
        match kind {
            Kind::SlowQuery | Kind::SlowTemplate | Kind::SlowHttpCall | Kind::UnexplainedPhpTime => in_time,
            // A query that runs once isn't repeated any more.
            Kind::NPlusOne | Kind::RepeatedQuery | Kind::DuplicateQuery if left.count <= 1.0 => true,
            _ => in_time && in_count,
        }
    };
    if now.0 && is_solved(was.1, now.1) {
        return What::Gone;
    }
    if was.0 && is_solved(now.1, was.1) {
        return What::New;
    }
    let moved = |of: fn(Amount) -> f64, least: f64| {
        let (was, now) = (was.1.map_or(0.0, of), now.1.map_or(0.0, of));
        let difference = now - was;
        (difference.abs() >= least && difference.abs() >= was * limits::CHANGED_SHARE).then_some(difference)
    };
    let is_about_count = matches!(
        kind,
        Kind::NPlusOne
            | Kind::RepeatedQuery
            | Kind::DuplicateQuery
            | Kind::TemplateRenderedOften
            | Kind::ManyFileLookups
    );
    // Fewer that take as long together solve nothing.
    let in_count = || {
        let count = moved(|amount| amount.count, limits::CHANGED_COUNT)?;
        let time = moved(|amount| amount.ms, 0.0)?;
        (is_about_count && count * time > 0.0).then_some(time)
    };
    match moved(|amount| amount.ms, limits::CHANGED_MS).or_else(in_count) {
        None => What::Same,
        Some(difference) if difference < 0.0 => What::Better,
        Some(_) => What::Worse,
    }
}

impl Comparison {
    /// `6 fewer queries (107 → 101).`, or nothing when they did as much.
    pub fn counts_text(&self) -> String {
        let said = self.counts.iter().map(|change| {
            let moved = change.before.abs_diff(change.after);
            format!(
                "{} {} {} ({} → {}{})",
                count(moved),
                if change.after < change.before { "fewer" } else { "more" },
                change.what.name(moved),
                count(change.before),
                count(change.after),
                if change.without_dev { " without [dev]" } else { "" }
            )
        });
        let said: Vec<String> = said.collect();
        let said: Vec<&str> = said.iter().map(String::as_str).collect();
        if said.is_empty() {
            String::new()
        } else {
            format!("{}.", listed(&said))
        }
    }

    /// What to say first, in one line. What is certain comes before "no clear difference".
    pub fn opening(&self) -> String {
        let (headline, counts) = (format!("{}.", self.headline), self.counts_text());
        let parts = if self.verdict == Verdict::NoDifference {
            [counts, headline, self.summary.clone()]
        } else {
            [headline, counts, self.summary.clone()]
        };
        let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" ")
    }

    /// The same, when the two are the loads in the middle of two sets. `before` and `after`: all loads, from quick to slow.
    /// Whether the times of the sets overlap says more than how far the two are apart, and the rounds say more than that.
    #[must_use]
    pub fn of_sets(mut self, before: &[Load], after: &[Load]) -> Self {
        const ENOUGH: usize = 3;
        let (loads_before, loads_after) = (before.len(), after.len());
        let rounds = Rounds::of(before, after);
        if self.other_outcome || (loads_before, loads_after) == (1, 1) && rounds.is_none() {
            return self;
        }
        let (was, now) = (&before[(loads_before - 1) / 2], &after[(loads_after - 1) / 2]);
        self.counts = counts(before, after, was, now);
        if let Some(rounds) = rounds {
            return self.of_rounds(&rounds);
        }
        if loads_before.min(loads_after) < ENOUGH {
            "Give at least 3 loads of each side to tell a real difference in time from noise."
                .clone_into(&mut self.note);
            return self;
        }
        if let Some(noise) = self.summary.find(" A difference of ") {
            self.summary.truncate(noise);
        }
        let ms = |load: &Load| load.duration_ms;
        let overlap = ms(&before[0]) <= ms(&after[loads_after - 1]) && ms(&after[0]) <= ms(&before[loads_before - 1]);
        let (was, now) = (ms(was), ms(now));
        (self.verdict, self.headline) = if overlap {
            (Verdict::NoDifference, "No clear difference in time".to_owned())
        } else if now < was {
            (Verdict::Faster, format!("{} faster", difference(was, now)))
        } else {
            (Verdict::Slower, format!("{} slower", difference(was, now)))
        };
        let why = if overlap {
            "The times of both sides overlap, so a difference in time can be noise."
        } else if (now - was).abs() >= was * limits::BEYOND_DRIFT {
            "The times of both sides are far apart, so the difference in time is probably real."
        } else if in_turns(before, after) {
            "The times of both sides don’t overlap, so the difference in time is probably real."
        } else {
            "The times of both sides don’t overlap, but most loads of one side came before those of the other. So something else that the computer was doing can explain the difference too. `flatline capture` loads both sides in turns."
        };
        self.note = format!("{why} The figures are of the loads in the middle.");
        self
    }

    fn of_rounds(mut self, rounds: &Rounds) -> Self {
        if let Some(noise) = self.summary.find(" A difference of ") {
            self.summary.truncate(noise);
        }
        let (was, now, all) = (rounds.before_ms, rounds.after_ms, rounds.ratios.len());
        self.verdict = rounds.verdict();
        self.headline = match self.verdict {
            Verdict::Faster => format!("{} faster", time(was - now)),
            Verdict::Slower => format!("{} slower", time(now - was)),
            _ => "No clear difference in time".to_owned(),
        };
        self.note = match self.verdict {
            _ if all < limits::ROUNDS => format!(
                "{} is too few to tell a real difference in time from noise: that takes {}.",
                counted(all, "round", "rounds"),
                limits::ROUNDS
            ),
            Verdict::NoDifference if rounds.agree() => {
                "All rounds say the same, but the difference is under 1%: too little to speak of.".to_owned()
            }
            Verdict::NoDifference => {
                let faster = rounds.ratios.iter().filter(|ratio| **ratio < 1.0).count();
                format!(
                    "Its quickest load was faster in {faster} of {all} rounds, so a difference in time can be noise."
                )
            }
            _ => format!(
                "Both sides were loaded in turns, and the quickest load says the same in all {all} rounds. By chance that happens once in {} times.",
                1_u64 << (all - 1).min(62)
            ),
        };
        self.note
            .push_str(" The time is of the quickest loads, and the other figures are of the load in the middle.");
        if let Some(duration) = self.figures.iter_mut().find(|figure| figure.name == "Duration") {
            duration.pinned = Some(was);
            duration.current = Some(now);
            duration.change = (was > 0.0).then(|| now / was - 1.0);
        }
        self
    }
}

/// Whether what else the computer did fell on both sides alike: on average they were loaded at about the same moment. That some
/// loads of one side came between those of the other isn't enough. Unknown is no.
pub fn in_turns(before: &[Load], after: &[Load]) -> bool {
    let sides = before
        .iter()
        .map(|load| (load, false))
        .chain(after.iter().map(|load| (load, true)));
    let times: Option<Vec<(u64, bool)>> = sides
        .map(|(load, is_after)| Some((load.started_at_ms?, is_after)))
        .collect();
    let Some(mut times) = times.filter(|_| !before.is_empty() && !after.is_empty()) else {
        return false;
    };
    times.sort_unstable();
    let place = |of_after: bool, loads: usize| {
        let places = times
            .iter()
            .enumerate()
            .filter(|(_, (_, is_after))| *is_after == of_after);
        places.map(|(at, _)| at).sum::<usize>() as f64 / loads as f64
    };
    let apart = (place(false, before.len()) - place(true, after.len())).abs();
    apart <= (times.len() as f64 * limits::SAME_MOMENT).max(1.0)
}

/// A query that didn't run as often in both requests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryChange {
    /// Of the work: the same on every page.
    #[serde(skip)]
    pub(crate) id: u64,
    pub sql: String,
    pub before: usize,
    pub after: usize,
}

/// All queries that ran more or less often, also those that are no finding: what took the place of a loop is there. The
/// largest difference first. Without questions about the structure of tables.
pub fn changed_queries(before: &Analysis, after: &Analysis) -> Vec<QueryChange> {
    let mut changes: Vec<(u64, QueryChange)> = Vec::new();
    for (is_after, tree) in [(false, &before.tree), (true, &after.tree)] {
        for span in &tree.spans {
            let work = &tree.works[span.work as usize];
            if work.layer != Layer::Database || work.schema || sql::verb(&work.detail) == Verb::Other {
                continue;
            }
            let at = changes.iter().position(|(id, _)| *id == work.id).unwrap_or_else(|| {
                let change = QueryChange {
                    id: work.id,
                    sql: work.detail.clone(),
                    before: 0,
                    after: 0,
                };
                changes.push((work.id, change));
                changes.len() - 1
            });
            let change = &mut changes[at].1;
            let count = if is_after {
                &mut change.after
            } else {
                &mut change.before
            };
            *count += span.calls as usize;
        }
    }
    let mut changes: Vec<QueryChange> = changes.into_iter().map(|(_, change)| change).collect();
    changes.retain(|change| change.before != change.after);
    changes.sort_by_key(|change| std::cmp::Reverse(change.before.abs_diff(change.after)));
    changes
}

/// PHP outside queries, templates, files and calls.
fn php_ms(analysis: &Analysis) -> f64 {
    let php = analysis.layers.iter().find(|row| row.layer == Layer::Php);
    php.and_then(|row| row.time).map_or(0.0, |time| time.ms)
}

/// Whether the request that doesn't have it could have had it. What wasn't measured is neither gone nor new.
fn can_be_compared(found: &Match, pinned: &Analysis, current: &Analysis) -> bool {
    let (one, other) = match (found.pinned.first(), found.current.first()) {
        (Some(_), Some(_)) | (None, None) => return true,
        (Some(finding), None) => ((finding, pinned), current),
        (None, Some(finding)) => ((finding, current), pinned),
    };
    let (finding, own) = one;
    let measured = |analysis: &Analysis, layer: Layer| {
        let mut rows = analysis.layers.iter();
        rows.any(|row| row.layer == layer && row.time.is_some())
    };
    match finding.kind {
        Kind::SlowTemplate | Kind::TemplateRenderedOften => {
            let unmeasured = |analysis: &Analysis| analysis.totals.templates.as_ref().map(|t| t.unmeasured);
            measured(other, Layer::Templates) && unmeasured(other) <= unmeasured(own)
        }
        Kind::ManyFileLookups => measured(other, Layer::Files),
        Kind::LargePage => other.totals.answer.is_some_and(|answer| answer.html),
        // Without templates and files, their time has no name.
        Kind::UnexplainedPhpTime => [Layer::Templates, Layer::Files]
            .iter()
            .all(|layer| measured(own, *layer) == measured(other, *layer)),
        _ => true,
    }
}
