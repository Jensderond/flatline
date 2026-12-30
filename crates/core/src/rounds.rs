//! Two versions of the code that were loaded in turns: what else the computer does then slows down both.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::compare::{Load, Verdict};
use crate::limits;

/// How one page did in each round.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rounds {
    /// The quickest load of each round, the one in the middle of those.
    pub before_ms: f64,
    pub after_ms: f64,
    /// Of each round, in order: the time of its quickest load after, as a part of the one before. Other work on the computer
    /// only ever adds time, so the quickest load has the least of it.
    pub ratios: Vec<f64>,
}

impl Rounds {
    /// `None` unless both sides have loads in the same rounds, and each round was over before the next one started: two sets
    /// that were made at another time say nothing about each other's rounds.
    pub fn of(before: &[Load], after: &[Load]) -> Option<Self> {
        let (before, after) = (by_round(before)?, by_round(after)?);
        if before.len() < 2 || !before.keys().eq(after.keys()) {
            return None;
        }
        let mut last = 0;
        for (was, now) in before.values().zip(after.values()) {
            if was.first.min(now.first) <= last {
                return None;
            }
            last = was.last.max(now.last);
        }
        let quickest = |rounds: &BTreeMap<usize, Round>| rounds.values().map(|round| round.quickest_ms).collect();
        let (before, after): (Vec<f64>, Vec<f64>) = (quickest(&before), quickest(&after));
        Some(Self {
            ratios: before.iter().zip(&after).map(|(was, now)| now / was).collect(),
            before_ms: middle(before)?,
            after_ms: middle(after)?,
        })
    }

    /// Whether all rounds went the same way, however little that was.
    pub fn agree(&self) -> bool {
        let all = |is: fn(&f64) -> bool| self.ratios.iter().all(is);
        all(|ratio| *ratio < 1.0) || all(|ratio| *ratio > 1.0)
    }

    pub fn verdict(&self) -> Verdict {
        verdict(&self.ratios)
    }
}

/// How the typical page did in each round. Drift moves all pages together, so the rounds count and not the pages: many pages
/// that are a bit faster in one round are one sign, and not many.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AllPages {
    pub verdict: Verdict,
    /// Of the page in the middle, in each round.
    pub ratios: Vec<f64>,
    /// The typical change of a page: a part of its time, below 0 when it became faster.
    pub change: f64,
    pub change_ms: f64,
}

impl AllPages {
    /// `None` when these pages weren't loaded in the same rounds.
    pub fn of(pages: &[&Rounds]) -> Option<Self> {
        let rounds = pages.first()?.ratios.len();
        if pages.iter().any(|page| page.ratios.len() != rounds) {
            return None;
        }
        let of_round = |round: usize| middle(pages.iter().map(|page| page.ratios[round]).collect());
        let ratios: Vec<f64> = (0..rounds).map(of_round).collect::<Option<_>>()?;
        Some(Self {
            verdict: verdict(&ratios),
            change: middle(ratios.clone())? - 1.0,
            change_ms: middle(pages.iter().map(|page| page.after_ms - page.before_ms).collect())?,
            ratios,
        })
    }
}

/// Faster or slower only when every round says so. By chance `n` rounds do that once in `2^(n - 1)` times.
fn verdict(ratios: &[f64]) -> Verdict {
    let typical = middle(ratios.to_vec()).unwrap_or(1.0);
    if ratios.len() < limits::ROUNDS || (typical - 1.0).abs() < limits::SAME_FIGURE {
        Verdict::NoDifference
    } else if ratios.iter().all(|ratio| *ratio < 1.0) {
        Verdict::Faster
    } else if ratios.iter().all(|ratio| *ratio > 1.0) {
        Verdict::Slower
    } else {
        Verdict::NoDifference
    }
}

struct Round {
    quickest_ms: f64,
    /// When its loads started.
    first: u64,
    last: u64,
}

fn by_round(loads: &[Load]) -> Option<BTreeMap<usize, Round>> {
    let mut rounds: BTreeMap<usize, Round> = BTreeMap::new();
    for load in loads {
        let started = load.started_at_ms?;
        let round = rounds.entry(load.round?).or_insert(Round {
            quickest_ms: f64::INFINITY,
            first: u64::MAX,
            last: 0,
        });
        round.quickest_ms = round.quickest_ms.min(load.duration_ms);
        round.first = round.first.min(started);
        round.last = round.last.max(started);
    }
    // One of 0 ms can't be compared.
    rounds.values().all(|round| round.quickest_ms > 0.0).then_some(rounds)
}

/// Of an even number the average of the two.
fn middle(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let half = values.len() / 2;
    match values.len() {
        0 => None,
        n if n % 2 == 1 => Some(values[half]),
        _ => Some(f64::midpoint(values[half - 1], values[half])),
    }
}
