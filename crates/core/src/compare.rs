//! What changed between a pinned request and another one of the same page.

use serde::{Deserialize, Serialize};

use crate::analysis::{Analysis, Layer, Request};
use crate::finding::{Evidence, Finding, Kind};
use crate::limits;
use crate::texts::time;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    /// `0.58 s faster` or `About as fast`.
    pub headline: String,
    /// `N+1 query is gone. 1 new finding.`
    pub summary: String,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub what: What,
    /// Index in the findings of the pinned request, and of the current one.
    pub pinned: Option<usize>,
    pub current: Option<usize>,
    pub dev: bool,
    /// Asks for attention: new or much worse, and expensive.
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

/// Only requests of the same page can be compared.
pub fn same_page(a: &Request, b: &Request) -> bool {
    a.method == b.method && a.path == b.path
}

pub fn compare(pinned: &Analysis, current: &Analysis) -> Comparison {
    let changes = changes(pinned, current);
    let (was, now) = (pinned.totals.duration_ms, current.totals.duration_ms);
    let headline = if (now - was).abs() < was * limits::ABOUT_AS_FAST {
        "About as fast".to_owned()
    } else {
        let word = if now < was { "faster" } else { "slower" };
        format!("{} {word}", difference(was, now))
    };
    Comparison {
        headline,
        summary: summary(&changes, pinned),
        note: NOTE.to_owned(),
        figures: figures(pinned, current),
        changes,
    }
}

/// From the figures as they are shown, so that the sum is right on screen.
fn difference(a: f64, b: f64) -> String {
    if a.max(b) >= 999.5 {
        format!("{:.2} s", ((a / 10.0).round() - (b / 10.0).round()).abs() / 100.0)
    } else {
        time((a.round() - b.round()).abs())
    }
}

fn summary(changes: &[Change], pinned: &Analysis) -> String {
    let count = |what| {
        changes
            .iter()
            .filter(|change| change.what == what && !change.dev)
            .count()
    };
    let mut out = Vec::new();
    let gone = changes
        .iter()
        .find(|change| change.what == What::Gone && !change.dev)
        .and_then(|change| change.pinned);
    match (count(What::Gone), gone) {
        (1, Some(finding)) => out.push(format!("{} is gone.", pinned.findings[finding].kind.label())),
        (0, _) => {}
        (n, _) => out.push(format!("{n} findings are gone.")),
    }
    match count(What::New) {
        0 => {}
        1 => out.push("1 new finding.".to_owned()),
        n => out.push(format!("{n} new findings.")),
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
    let mut rest: Vec<usize> = (0..pinned.findings.len()).collect();
    let mut rows: Vec<(Change, f64)> = Vec::new();
    let mut match_up = |matches: fn(&Finding, &Finding) -> bool, open: &mut Vec<usize>| {
        open.retain(|i| {
            let finding = &current.findings[*i];
            let Some(at) = rest.iter().position(|old| matches(&pinned.findings[*old], finding)) else {
                return true;
            };
            let old = rest.remove(at);
            rows.push(changed(&pinned.findings[old], finding, old, *i));
            false
        });
    };
    let mut open: Vec<usize> = (0..current.findings.len()).collect();
    match_up(|old, new| old.id == new.id, &mut open);
    match_up(same_statements, &mut open);

    for i in open {
        // What the pinned request didn't measure isn't new.
        let finding = &current.findings[i];
        if measured(pinned, finding.kind) {
            let change = Change {
                what: What::New,
                pinned: None,
                current: Some(i),
                dev: finding.dev,
                alarm: finding.alarm,
            };
            rows.push((change, finding.cost_ms));
        }
    }
    for i in rest {
        let finding = &pinned.findings[i];
        if measured(current, finding.kind) {
            let change = Change {
                what: What::Gone,
                pinned: Some(i),
                current: None,
                dev: finding.dev,
                alarm: false,
            };
            rows.push((change, finding.cost_ms));
        }
    }
    rows.sort_by(|(a, a_size), (b, b_size)| (a.dev, a.what).cmp(&(b.dev, b.what)).then(b_size.total_cmp(a_size)));
    rows.into_iter().map(|(change, _)| change).collect()
}

fn changed(old: &Finding, new: &Finding, pinned: usize, current: usize) -> (Change, f64) {
    let difference = new.cost_ms - old.cost_ms;
    let share = if old.cost_ms > 0.0 {
        difference.abs() / old.cost_ms
    } else {
        f64::INFINITY
    };
    let what = if new.kind == Kind::Error || share < limits::CHANGED_SHARE || difference.abs() < limits::CHANGED_MS {
        What::Same
    } else if difference < 0.0 {
        What::Better
    } else {
        What::Worse
    };
    let alarm = new.alarm && what == What::Worse && share >= limits::MUCH_WORSE_SHARE;
    (
        Change {
            what,
            pinned: Some(pinned),
            current: Some(current),
            dev: new.dev,
            alarm,
        },
        difference.abs(),
    )
}

/// A loop stays the same problem when one of its statements is still repeated.
fn same_statements(old: &Finding, new: &Finding) -> bool {
    let repeats = |kind| matches!(kind, Kind::NPlusOne | Kind::RepeatedQuery | Kind::DuplicateQuery);
    match (&old.evidence, &new.evidence) {
        (Evidence::Queries(a), Evidence::Queries(b)) if repeats(old.kind) && repeats(new.kind) => a
            .statements
            .iter()
            .any(|a| b.statements.iter().any(|b| a.normalized == b.normalized)),
        _ => false,
    }
}

/// Whether this request could have had a finding of this kind.
fn measured(analysis: &Analysis, kind: Kind) -> bool {
    let layer = match kind {
        Kind::SlowTemplate | Kind::TemplateRenderedOften => Layer::Templates,
        Kind::ManyFileLookups => Layer::Files,
        _ => return true,
    };
    analysis
        .layers
        .iter()
        .any(|row| row.layer == layer && row.time.is_some())
}
