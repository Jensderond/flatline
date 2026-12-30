//! Two versions that were loaded in turns.

use flatline_core::{AllPages, Load, Rounds, Verdict, in_turns};

/// Loads of rounds, each with these times. Of round `n` they start at `n * 1000 + offset`.
fn side(rounds: &[&[f64]], offset: u64) -> Vec<Load> {
    let mut loads = Vec::new();
    for (round, times) in rounds.iter().enumerate() {
        for (at, ms) in times.iter().enumerate() {
            loads.push(Load {
                trace_id: format!("{offset}-{round}-{at}"),
                duration_ms: *ms,
                queries: 1,
                schema_queries: 0,
                templates: None,
                files: None,
                started_at_ms: Some(1000 * (round as u64 + 1) + offset + at as u64),
                round: Some(round),
            });
        }
    }
    loads.sort_by(|a, b| a.duration_ms.total_cmp(&b.duration_ms));
    loads
}

/// The computer gets busier with every round, and one load of each round has bad luck.
fn drifting(ms: f64, rounds: usize) -> Vec<Vec<f64>> {
    (0..rounds)
        .map(|round| ms + 4.0 * round as f64)
        .map(|ms| vec![ms + 30.0, ms, ms + 2.0])
        .collect()
}

fn rounds(before: &[Vec<f64>], after: &[Vec<f64>]) -> Option<Rounds> {
    let all = |rounds: &[Vec<f64>], offset| side(&rounds.iter().map(Vec::as_slice).collect::<Vec<_>>(), offset);
    Rounds::of(&all(before, 0), &all(after, 100))
}

#[test]
fn finds_a_small_gain_that_the_drift_hides() {
    let found = rounds(&drifting(100.0, 6), &drifting(97.0, 6)).unwrap();
    assert_eq!(found.verdict(), Verdict::Faster);
    assert_eq!((found.before_ms, found.after_ms), (110.0, 107.0));
    let slower = rounds(&drifting(97.0, 6), &drifting(100.0, 6)).unwrap();
    assert_eq!(slower.verdict(), Verdict::Slower);

    // Too few rounds agree by chance too often, and one that disagrees is enough.
    assert_eq!(
        rounds(&drifting(100.0, 5), &drifting(80.0, 5)).unwrap().verdict(),
        Verdict::NoDifference
    );
    let mut after = drifting(97.0, 6);
    after[3] = vec![140.0, 141.0, 142.0];
    assert_eq!(
        rounds(&drifting(100.0, 6), &after).unwrap().verdict(),
        Verdict::NoDifference
    );
    // Always a bit faster, but too little to speak of.
    assert_eq!(
        rounds(&drifting(100.0, 6), &drifting(99.5, 6)).unwrap().verdict(),
        Verdict::NoDifference
    );
}

#[test]
fn only_loads_that_took_turns_have_rounds() {
    let six = drifting(100.0, 6);
    assert_eq!(rounds(&six, &six[..5]), None);
    // One round has figures, but never says faster or slower.
    assert_eq!(
        rounds(&six[..1], &drifting(50.0, 1)).unwrap().verdict(),
        Verdict::NoDifference
    );
    let plain: Vec<&[f64]> = six.iter().map(Vec::as_slice).collect();
    let (before, after) = (side(&plain, 0), side(&plain, 100));
    // Of two captures: the rounds have the same numbers, but aren't of the same moment.
    let later: Vec<Load> = after
        .iter()
        .map(|load| Load {
            started_at_ms: load.started_at_ms.map(|at| at + 60_000),
            ..load.clone()
        })
        .collect();
    assert_eq!(Rounds::of(&before, &later), None);
    assert!(in_turns(&before, &after) && !in_turns(&before, &later));
    let unknown: Vec<Load> = after
        .iter()
        .map(|load| Load {
            started_at_ms: None,
            ..load.clone()
        })
        .collect();
    assert_eq!(Rounds::of(&before, &unknown), None);
    assert!(!in_turns(&before, &unknown));
}

#[test]
fn all_pages_together_count_as_one_sign_for_each_round() {
    let page = |ms: f64, factor: f64, odd: Option<usize>| {
        let mut after = drifting(ms * factor, 6);
        if let Some(round) = odd {
            after[round] = vec![ms * 2.0; 3];
        }
        rounds(&drifting(ms, 6), &after).unwrap()
    };
    // No page is faster in every round, but in every round the typical one is.
    let pages = [
        page(100.0, 0.95, Some(1)),
        page(200.0, 0.95, Some(2)),
        page(300.0, 0.95, Some(3)),
    ];
    assert!(pages.iter().all(|page| page.verdict() == Verdict::NoDifference));
    let all = AllPages::of(&pages.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(all.verdict, Verdict::Faster);
    assert!((-0.06..-0.04).contains(&all.change), "{all:?}");

    // Every page is faster in all rounds but one, and that was a bad round for all of them.
    let pages = [
        page(100.0, 0.95, Some(4)),
        page(200.0, 0.95, Some(4)),
        page(300.0, 0.95, Some(4)),
    ];
    let all = AllPages::of(&pages.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(all.verdict, Verdict::NoDifference);
    assert_eq!(AllPages::of(&[]), None);
}

#[test]
fn a_side_with_more_loads_has_no_advantage() {
    // The first load of each round takes as long on both sides. One side also has two later ones, which are quicker.
    let one = vec![vec![100.0]; 6];
    let three = vec![vec![100.0, 80.0, 90.0]; 6];
    for (before, after) in [(&one, &three), (&three, &one)] {
        let found = rounds(before, after).unwrap();
        assert_eq!(found.ratios, [1.0; 6]);
        assert_eq!(found.verdict(), Verdict::NoDifference);
    }
}

#[test]
fn sides_that_only_touch_are_not_in_turns() {
    let at = |moments: &[u64]| -> Vec<Load> {
        let one = side(&[&[100.0]], 0).remove(0);
        moments
            .iter()
            .map(|at| Load {
                started_at_ms: Some(*at),
                ..one.clone()
            })
            .collect()
    };
    for (before, after, is) in [
        (&[1, 4, 5, 8][..], &[2, 3, 6, 7][..], true), // A B B A A B B A
        (&[1, 3, 5, 7], &[2, 4, 6, 8], true),
        (&[1, 2, 7, 8], &[3, 4, 5, 6], true),
        (&[1, 2, 3, 5], &[4, 6, 7, 8], false),
        (&[1, 2, 3, 4], &[5, 6, 7, 8], false),
        (&[1], &[2], true),
        (&[], &[2], false),
    ] {
        assert_eq!(in_turns(&at(before), &at(after)), is, "{before:?} {after:?}");
    }
}
