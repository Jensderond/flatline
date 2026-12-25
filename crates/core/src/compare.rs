//! What changed between a pinned request and another one of the same page.

use serde::{Deserialize, Serialize};

use crate::analysis::{Analysis, Layer, Request};
use crate::finding::{Finding, Kind};
use crate::limits;
use crate::matching::{self, Match};
use crate::texts::time;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    /// `0.58 s faster` or `About as fast`. When the two had another outcome: which one failed.
    pub headline: String,
    /// `N+1 query is gone. 1 new finding.`
    pub summary: String,
    /// One of the two failed or redirected, or this one has another error, so a difference says nothing about the code:
    /// `changes` holds only the errors that are new.
    pub other_outcome: bool,
    /// That a difference between two runs can be noise.
    pub note: String,
    pub figures: Vec<Figure>,
    /// Gone and better first, then new and worse; what only happens in development last.
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub name: String,
    pub is_time: bool,
    /// `None` when not measured.
    pub pinned: Option<f64>,
    pub current: Option<f64>,
    /// Relative to the pinned request: -0.5 is half. `None` when it is about the same or can't be said.
    pub change: Option<f64>,
}

/// What became of one problem. Loops that became one, or one that was split, are one change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub what: What,
    /// Indexes in the findings of the pinned request and of the current one, most expensive first. Never both empty.
    pub pinned: Vec<usize>,
    pub current: Vec<usize>,
    /// What it cost in each, also when it stayed just under the limits there. `None` when it wasn't there.
    pub pinned_ms: Option<f64>,
    pub current_ms: Option<f64>,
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
    /// PHP time without a name that came or went, while PHP took about as long in all.
    Changed,
    Same,
}

const NOTE: &str =
    "These are two single runs, so a small difference can be noise. Load the page a few times to be sure.";
/// Only requests of the same page can be compared.
pub fn same_page(a: &Request, b: &Request) -> bool {
    a.method == b.method && a.path == b.path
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
        return Comparison {
            headline: headline(&changes, pinned.totals.duration_ms, current.totals.duration_ms),
            summary: summary(&changes, pinned, current),
            other_outcome,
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
        summary,
        other_outcome,
        note: format!("So the figures don’t say whether a change in the code helped. {advice}"),
        figures,
        changes,
    }
}

fn headline(changes: &[Change], was: f64, now: f64) -> String {
    // A difference that no finding explains is more likely to be noise.
    let explains = if now < was {
        [What::Gone, What::Better]
    } else {
        [What::New, What::Worse]
    };
    let explained = changes
        .iter()
        .any(|change| explains.contains(&change.what) && !change.dev);
    let (share, least_ms) = if explained {
        (limits::ABOUT_AS_FAST, limits::ABOUT_AS_FAST_MS)
    } else {
        (limits::UNEXPLAINED_SHARE, limits::UNEXPLAINED_DIFFERENCE_MS)
    };
    let moved = (now - was).abs();
    if moved < was * share || moved < least_ms {
        return "About as fast".to_owned();
    }
    let word = if now < was { "faster" } else { "slower" };
    format!("{} {word}", difference(was, now))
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
            say(What::Changed, "changed", "changed"),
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
    let figure = |name: &str, is_time: bool, read: fn(&Analysis) -> Option<f64>| {
        let (was, now) = (read(pinned), read(current));
        let change = was
            .zip(now)
            .filter(|(was, _)| *was > 0.0)
            .map(|(was, now)| now / was - 1.0);
        Figure {
            name: name.to_owned(),
            is_time,
            pinned: was,
            current: now,
            change: change.filter(|c| c.abs() >= limits::SAME_FIGURE),
        }
    };
    vec![
        figure("Duration", true, |a| Some(a.totals.duration_ms)),
        figure("Without HTTP", true, |a| Some(a.totals.without_http_ms)),
        figure("Queries", false, |a| Some(a.totals.queries as f64)),
        figure("Templates", false, |a| {
            a.totals.templates.as_ref().map(|templates| templates.renders as f64)
        }),
        figure("File lookups", false, |a| {
            a.totals.files.as_ref().map(|files| files.lookups as f64)
        }),
    ]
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
        let cost = |some: &[&Finding]| (!some.is_empty()).then(|| some.iter().map(|finding| finding.cost_ms).sum());
        let (was_ms, now_ms): (Option<f64>, Option<f64>) = (cost(&found.pinned), cost(&found.current));
        let what = what(
            &found,
            (was.is_empty(), was_ms),
            (now.is_empty(), now_ms),
            pinned,
            current,
        );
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
            dev,
            alarm,
        };
        rows.push((change, size));
    }
    rows.sort_by(|(a, a_size), (b, b_size)| (a.dev, a.what).cmp(&(b.dev, b.what)).then(b_size.total_cmp(a_size)));
    rows.into_iter().map(|(change, _)| change).collect()
}

/// `was` and `now`: whether it stayed under the limits there, and what it cost.
fn what(
    found: &Match,
    was: (bool, Option<f64>),
    now: (bool, Option<f64>),
    pinned: &Analysis,
    current: &Analysis,
) -> What {
    let (was_ms, now_ms) = (was.1.unwrap_or(0.0), now.1.unwrap_or(0.0));
    let difference = now_ms - was_ms;
    // Two amounts differ more than noise does, from this part of `whole` on.
    let differs = |a: f64, b: f64, whole: f64| (a - b).abs() >= whole * limits::CHANGED_SHARE;
    let in_time = |a: f64, b: f64, whole: f64| (a - b).abs() >= limits::CHANGED_MS && differs(a, b, whole);
    if was.0 || now.0 {
        let count = |some: &[&Finding]| some.iter().map(|finding| finding.count).sum::<usize>() as f64;
        let over = if was.0 { &found.current } else { &found.pinned };
        let is_other = match over[0].kind {
            // It isn't in the other request at all, or not near a limit.
            _ if was.1.is_none() || now.1.is_none() => true,
            Kind::SlowQuery | Kind::SlowTemplate | Kind::SlowHttpCall | Kind::UnexplainedPhpTime => {
                in_time(was_ms, now_ms, was_ms.max(now_ms))
            }
            _ => {
                let (was, now) = (count(&found.pinned), count(&found.current));
                differs(was, now, was.max(now))
            }
        };
        // Queries that come or go cut such a stretch in pieces or join them, and then PHP still does the same work.
        let php = (php_ms(current) - php_ms(pinned)) * difference.signum();
        if is_other && over[0].kind == Kind::UnexplainedPhpTime && !in_time(php.max(0.0), 0.0, was_ms.max(now_ms)) {
            return What::Changed;
        }
        if is_other {
            return if now.0 { What::Gone } else { What::New };
        }
    }
    match in_time(was_ms, now_ms, was_ms) {
        false => What::Same,
        true if difference < 0.0 => What::Better,
        true => What::Worse,
    }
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
        // Without templates and files, their time has no name.
        Kind::UnexplainedPhpTime => [Layer::Templates, Layer::Files]
            .iter()
            .all(|layer| measured(own, *layer) == measured(other, *layer)),
        _ => true,
    }
}
