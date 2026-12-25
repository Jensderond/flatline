//! Stretches of time in nanoseconds, and sums that count each moment once.

/// Start and end, with start ≤ end.
pub(crate) type Interval = (u64, u64);

/// Sorted, with overlapping and touching stretches joined.
pub(crate) fn merge(mut intervals: Vec<Interval>) -> Vec<Interval> {
    intervals.sort_unstable();
    let mut out: Vec<Interval> = Vec::new();
    for (start, end) in intervals {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// The time covered by at least one of the stretches.
pub(crate) fn covered(intervals: Vec<Interval>) -> u64 {
    merge(intervals).iter().map(|(start, end)| end - start).sum()
}

/// Only what lies within `window`.
pub(crate) fn clip(intervals: impl IntoIterator<Item = Interval>, window: Interval) -> Vec<Interval> {
    intervals
        .into_iter()
        .map(|(start, end)| (start.max(window.0), end.min(window.1)))
        .filter(|(start, end)| start < end)
        .collect()
}

/// The stretches of `window` that none of the intervals covers.
pub(crate) fn gaps(intervals: Vec<Interval>, window: Interval) -> Vec<Interval> {
    let mut out = Vec::new();
    let mut cursor = window.0;
    for (start, end) in merge(clip(intervals, window)) {
        if start > cursor {
            out.push((cursor, start));
        }
        cursor = end;
    }
    if cursor < window.1 {
        out.push((cursor, window.1));
    }
    out
}

/// The stretches in which something repeated really ran: its runs, split where the pause is far
/// longer than usual (5 times the median, at least 1 ms). The same rule as `bursts()` in analyze.php.
/// Gives index ranges into `runs`, which must be sorted by start.
pub(crate) fn bursts(runs: &[Interval]) -> Vec<std::ops::Range<usize>> {
    let pauses: Vec<u64> = runs.windows(2).map(|w| w[1].0.saturating_sub(w[0].1)).collect();
    let mut sorted = pauses.clone();
    sorted.sort_unstable();
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0);
    let limit = median.saturating_mul(5).max(1_000_000);
    let mut out = Vec::new();
    let mut first = 0;
    for (i, pause) in pauses.iter().enumerate() {
        if *pause > limit {
            out.push(first..i + 1);
            first = i + 1;
        }
    }
    if first < runs.len() {
        out.push(first..runs.len());
    }
    out
}

/// The bursts as stretches of time.
pub(crate) fn burst_intervals(runs: &[Interval]) -> Vec<Interval> {
    bursts(runs).into_iter().map(|range| hull(&runs[range])).collect()
}

/// From the first start to the last end.
pub(crate) fn hull(intervals: &[Interval]) -> Interval {
    let start = intervals.iter().map(|i| i.0).min().unwrap_or(0);
    let end = intervals.iter().map(|i| i.1).max().unwrap_or(0);
    (start, end)
}

pub(crate) fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_moment_once() {
        assert_eq!(covered(vec![(5, 9), (0, 4), (3, 6), (20, 21)]), 10);
        assert_eq!(covered(vec![]), 0);
    }

    #[test]
    fn finds_the_gaps_in_a_window() {
        assert_eq!(gaps(vec![(0, 12), (15, 20), (18, 40)], (10, 30)), [(12, 15)]);
        assert_eq!(gaps(vec![], (10, 30)), [(10, 30)]);
        assert_eq!(gaps(vec![(12, 14)], (10, 30)), [(10, 12), (14, 30)]);
    }

    #[test]
    fn splits_bursts_at_long_pauses() {
        let ms = 1_000_000;
        let runs: Vec<Interval> = [0, 1, 2, 3, 30, 31, 32]
            .iter()
            .map(|t| (t * ms, t * ms + ms / 2))
            .collect();
        assert_eq!(bursts(&runs), [0..4, 4..7]);
        assert_eq!(bursts(&runs[..1]).len(), 1);
        assert!(bursts(&[]).is_empty());
    }
}
