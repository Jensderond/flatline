//! Pin a request, keep it on disk, and compare it with a later one.
#![cfg(feature = "native")]

mod common;

use common::{close, request, site};
use flatline_core::{
    Analysis, Comparison, Evidence, Framework, Load, Pin, PinError, Pins, Unit, Verdict, What, changed_queries,
    compare, same_page,
};

const IMAGE: &str = "select * from `images` where `id` = ?";
const TAG: &str = "select * from `tags` where `id` = ?";

/// `images`: how long each of 12 queries takes, or `None` when the loop is fixed.
fn page(images: Option<f64>, slow: f64) -> Analysis {
    request(|r| {
        r.php(20.0);
        for _ in 0..12 {
            if let Some(ms) = images {
                r.query(IMAGE, ms);
            }
            r.php(1.0);
        }
        r.php(20.0);
        r.query("select * from `orders`", slow);
    })
    .analyze()
}

fn rows(comparison: &Comparison) -> Vec<(What, bool)> {
    comparison
        .changes
        .iter()
        .map(|change| (change.what, change.alarm))
        .collect()
}

#[test]
fn a_fixed_problem_is_gone() {
    let (before, after) = (page(Some(20.0), 60.0), page(None, 60.0));
    let result = compare(&before, &after);
    assert_eq!(result.headline, "240 ms faster");
    assert_eq!(result.summary, "N+1 query is gone.");
    assert_eq!(rows(&result), [(What::Gone, false), (What::Same, false)]);
    assert!(result.note.contains("noise"));
    let queries = &result.figures[2];
    assert_eq!((queries.pinned, queries.current), (Some(13.0), Some(1.0)));

    let back = compare(&after, &before);
    assert_eq!(
        (back.headline.as_str(), back.summary.as_str()),
        ("240 ms slower", "1 new finding.")
    );
    assert_eq!(rows(&back), [(What::New, true), (What::Same, false)]);
}

/// Cards that a list renders, each with an icon.
fn cards(count: usize, ms: f64) -> Analysis {
    request(|r| {
        r.php(10.0);
        r.template("list.twig", |r| {
            for _ in 0..count {
                r.template("icon.twig", |r| r.php(ms));
            }
        });
        for _ in 0..3 {
            r.template("icon.twig", |r| r.php(ms));
        }
    })
    .analyze()
}

#[test]
fn a_count_that_moved_is_a_change_however_little_time_it_takes() {
    let change = |before: &Analysis, after: &Analysis| rows(&compare(before, after))[0].0;
    assert_eq!(change(&cards(400, 0.02), &cards(20, 0.02)), What::Better);
    assert_eq!(change(&cards(20, 0.02), &cards(400, 0.02)), What::Worse);
    assert_eq!(change(&cards(400, 0.02), &cards(380, 0.02)), What::Same, "5% less");
    assert_eq!(change(&cards(20, 0.02), &cards(24, 0.02)), What::Same, "only 4 more");
    assert_eq!(
        change(&cards(60, 0.5), &cards(30, 3.0)),
        What::Worse,
        "time that clearly moved wins"
    );
}

#[test]
fn says_which_template_renders_another_one_so_often() {
    let analysis = cards(40, 1.0);
    let icons = &analysis.findings[0];
    let Evidence::Template(template) = &icons.evidence else {
        panic!("{icons:?}")
    };
    let caller = template.mostly_by.as_ref().unwrap();
    assert_eq!(
        (caller.template.as_str(), caller.count, icons.count),
        ("list.twig", 40, 43)
    );
    assert!(
        icons.why.ends_with("40 of them are rendered by list.twig."),
        "{}",
        icons.why
    );
    assert!(
        icons.prompt.contains("\nRendered by, 40×: list.twig\n"),
        "{}",
        icons.prompt
    );
}

/// Loads that took this long and did the same.
fn loads(times: &[f64]) -> Vec<Load> {
    let load = |ms: &f64| Load {
        trace_id: format!("{ms}"),
        duration_ms: *ms,
        queries: 1,
        schema_queries: 0,
        templates: None,
        files: None,
        started_at_ms: None,
        round: None,
    };
    times.iter().map(load).collect()
}

#[test]
fn says_first_what_is_certain() {
    let page = |queries: usize, ms: f64| {
        request(|r| {
            r.php(ms);
            for id in 0..queries {
                r.query(&format!("select {id} from `t{id}`"), 0.1);
            }
        })
        .analyze()
    };
    let result = compare(&page(107, 300.0), &page(101, 300.0));
    assert_eq!(result.counts_text(), "6 fewer queries (107 → 101).");
    assert_eq!(
        result.opening(),
        "6 fewer queries (107 → 101). About as fast. The same findings as before."
    );
    assert_eq!(
        compare(&page(100, 300.0), &page(101, 300.0)).counts_text(),
        "1 more query (100 → 101)."
    );
    assert_eq!(compare(&page(101, 300.0), &page(101, 300.0)).counts_text(), "");
    let faster = compare(&page(107, 300.0), &page(101, 100.0));
    assert!(
        faster.opening().starts_with("201 ms faster. 6 fewer queries"),
        "{}",
        faster.opening()
    );

    // Of sets, only when all loads agree on it. One load that filled a cache is enough to say nothing.
    let set = |queries: [usize; 3]| -> Vec<Load> {
        let each = loads(&[300.0, 301.0, 302.0]).into_iter().zip(queries);
        each.map(|(load, queries)| Load { queries, ..load }).collect()
    };
    let said = |before, after| result.clone().of_sets(&set(before), &set(after)).opening();
    assert!(
        said([107, 107, 107], [101, 101, 104]).starts_with("6 fewer queries (107 → 101). No clear difference in time."),
        "{}",
        said([107, 107, 107], [101, 101, 104])
    );
    assert!(said([107, 107, 100], [101, 101, 101]).starts_with("No clear difference in time."));
    // Nor when only the questions about tables, which come and go with a cache, make the difference.
    let with_schema = |queries: usize, schema_queries: usize| -> Vec<Load> {
        let each = set([queries; 3]).into_iter();
        each.map(|load| Load { schema_queries, ..load }).collect()
    };
    let result = result.of_sets(&with_schema(107, 6), &with_schema(101, 0));
    assert_eq!(result.counts, []);
    // They don't make a gain larger, and don't hide one.
    let result = result.of_sets(&with_schema(107, 50), &with_schema(56, 0));
    assert_eq!(result.counts_text(), "1 fewer query (57 → 56 without [dev]).");
    let result = result.of_sets(&with_schema(57, 0), &with_schema(70, 30));
    assert_eq!(result.counts_text(), "17 fewer queries (57 → 40 without [dev]).");
    let result = result.of_sets(&with_schema(58, 1), &with_schema(41, 1));
    assert_eq!(result.counts_text(), "17 fewer queries (58 → 41).");
}

#[test]
fn the_times_of_two_sets_say_whether_it_became_faster() {
    let (before, after) = (page(None, 100.0), page(None, 91.0));
    let one = || compare(&before, &after);
    assert_eq!(one().headline, "About as fast");
    let said = |before: &[f64], after: &[f64]| {
        let result = one().of_sets(&loads(before), &loads(after));
        (result.headline, result.note)
    };
    assert_eq!(said(&[90.0], &[81.0]), (one().headline, one().note));
    let (headline, note) = said(&[87.0, 90.0, 98.0], &[80.0, 81.0, 84.0]);
    assert_eq!(headline, "9.0 ms faster");
    // Nobody knows when these were loaded, so probably one side after the other.
    assert!(
        note.contains("don’t overlap") && note.contains("came before those of the other"),
        "{note}"
    );
    assert!(
        said(&[87.0, 90.0, 98.0], &[60.0, 61.0, 64.0])
            .1
            .contains("probably real")
    );
    assert_eq!(said(&[80.0, 81.0, 84.0], &[87.0, 90.0, 98.0]).0, "9.0 ms slower");
    let (headline, note) = said(&[87.0, 90.0, 98.0], &[70.0, 71.0, 87.0]);
    assert_eq!(headline, "No clear difference in time");
    assert!(note.contains(" overlap,"), "{note}");
    assert!(said(&[1.0, 2.0, 3.0], &[2.0]).1.contains("at least 3 loads"));
    // A difference within the noise isn't spoken of when the sets can be told apart.
    let (small, smaller) = (page(None, 20.0), page(None, 1.0));
    let result = compare(&small, &smaller);
    assert!(result.summary.contains("within the noise"), "{}", result.summary);
    let result = result.of_sets(&loads(&[60.0, 61.0, 62.0]), &loads(&[40.0, 41.0, 42.0]));
    assert_eq!(result.summary, "The same findings as before.");
}

#[test]
fn shows_which_queries_took_the_place_of_a_loop() {
    let together = "select * from `images` where `id` in (?, ?)";
    let fixed = request(|r| {
        r.query(together, 5.0);
        r.query("select * from `orders`", 60.0);
        r.query("SHOW FULL COLUMNS FROM `images`", 1.0);
    });
    let changes = changed_queries(&page(Some(5.0), 60.0), &fixed.analyze());
    let changes: Vec<(&str, usize, usize)> = changes
        .iter()
        .map(|change| (change.sql.as_str(), change.before, change.after))
        .collect();
    assert_eq!(changes, [(IMAGE, 12, 0), (together, 0, 1)]);
}

#[test]
fn compares_the_size_of_a_page() {
    let page = |bytes: Option<u64>, ms: f64| {
        request(|r| {
            r.php(ms);
            r.answer = bytes.map(|bytes| (bytes, "text/html"));
        })
        .analyze()
    };
    let change = |before: u64, after: u64| {
        let result = compare(&page(Some(before), 50.0), &page(Some(after), 50.0));
        result
            .changes
            .first()
            .map(|change| (change.what, change.bytes, change.pinned_ms))
    };
    let expected = |what, before, after| Some((what, Some([before, after]), None));
    assert_eq!(change(1_000_000, 400_000), expected(What::Gone, 1_000_000, 400_000));
    // Under the limit, but more than half of it is left.
    assert_eq!(change(900_000, 460_000), expected(What::Better, 900_000, 460_000));
    assert_eq!(change(510_000, 490_000), expected(What::Same, 510_000, 490_000));
    assert_eq!(change(200_000, 800_000), expected(What::New, 200_000, 800_000));
    assert_eq!(change(600_000, 760_000), expected(What::Worse, 600_000, 760_000));
    assert_eq!(change(100_000, 300_000), None);

    let result = compare(&page(Some(1_000_000), 50.0), &page(Some(400_000), 50.0));
    assert_eq!(result.summary, "Large page is gone.");
    let size = result.figures.last().unwrap();
    assert_eq!((size.name.as_str(), size.unit), ("Size", Unit::Bytes));
    assert_eq!(size.change.map(|change| (change * 100.0).round()), Some(-60.0));

    // Less HTML is no reason why PHP would be 12% faster, so that stays noise.
    let result = compare(&page(Some(1_000_000), 100.0), &page(Some(400_000), 88.0));
    assert_eq!(result.headline, "About as fast");

    // An older add-on doesn't send it: then it isn't gone, and there is no figure.
    for (before, after) in [(Some(900_000), None), (None, Some(900_000)), (None, None)] {
        let result = compare(&page(before, 50.0), &page(after, 50.0));
        assert!(result.changes.is_empty(), "{:?}", result.changes);
        assert_eq!(result.figures.len(), 5);
    }
}

#[test]
fn small_steps_count_as_the_same() {
    let change = |before: f64, after: f64| rows(&compare(&page(None, before), &page(None, after)))[0];
    assert_eq!(change(100.0, 124.0), (What::Same, false));
    assert_eq!(change(100.0, 125.0), (What::Worse, false));
    assert_eq!(change(100.0, 150.0), (What::Worse, true));
    assert_eq!(change(100.0, 75.0), (What::Better, false));
    // Twice as much, but not 20 ms. What is gone or new always shows.
    let small = |ms: f64| page(Some(ms), 1.0);
    assert_eq!(rows(&compare(&small(1.5), &small(3.0))), [(What::Same, false)]);
    assert_eq!(rows(&compare(&small(1.5), &small(3.2))), [(What::Worse, false)]);
    assert_eq!(rows(&compare(&small(0.1), &page(None, 1.0))), [(What::Gone, false)]);
    assert_eq!(rows(&compare(&page(None, 1.0), &small(0.1))), [(What::New, false)]);
    let result = compare(&page(None, 100.0), &page(None, 105.0));
    assert_eq!(
        (result.headline.as_str(), result.summary.as_str()),
        ("About as fast", "The same findings as before.")
    );
}

#[test]
fn a_difference_that_no_finding_explains_has_to_be_larger() {
    let play = |php: f64, loops: usize| {
        request(|r| {
            r.php(php);
            for _ in 0..loops {
                r.query(IMAGE, 1.0);
            }
        })
        .analyze()
    };
    let headline = |was: &Analysis, now: &Analysis| compare(was, now).headline;
    assert_eq!(headline(&play(80.0, 0), &play(99.0, 0)), "About as fast");
    assert_eq!(headline(&play(60.0, 0), &play(84.0, 0)), "About as fast");
    assert_eq!(headline(&play(60.0, 0), &play(86.0, 0)), "26 ms slower");
    assert_eq!(headline(&play(80.0, 12), &play(80.0, 0)), "12 ms faster");
    // A loop that is gone doesn't make a page slower.
    assert_eq!(headline(&play(60.0, 12), &play(88.0, 0)), "About as fast");
    // With a finding that explains it 5 ms is enough.
    assert_eq!(headline(&play(6.0, 12), &play(14.0, 0)), "About as fast");
    assert_eq!(headline(&play(6.0, 12), &play(12.0, 0)), "6.0 ms faster");
}

#[test]
fn a_large_share_of_a_small_page_is_called_noise() {
    let play = |php: f64| request(|r| r.php(php)).analyze();
    let said = |was: f64, now: f64| {
        let result = compare(&play(was), &play(now));
        format!("{}. {}", result.headline, result.summary)
    };
    let noise = "About as fast. The same findings as before. A difference of 23 ms is within the noise.";
    assert_eq!(said(19.0, 42.0), noise);
    assert_eq!(said(42.0, 19.0), noise);
    assert_eq!(said(300.0, 323.0), "About as fast. The same findings as before.");
    assert_eq!(said(19.0, 49.0), "30 ms slower. The same findings as before.");
}

#[test]
fn a_loop_with_one_fixed_statement_is_the_same_problem() {
    let play = |both: bool| {
        request(|r| {
            for _ in 0..12 {
                r.query(IMAGE, 5.0);
                if both {
                    r.query(TAG, 5.0);
                }
            }
        })
        .analyze()
    };
    assert_eq!(rows(&compare(&play(true), &play(false))), [(What::Better, false)]);
}

#[test]
fn what_was_not_measured_is_neither_new_nor_gone() {
    let play = |insights: bool| {
        let mut r = request(|r| {
            r.insights = insights;
            r.template("page.twig", |r| r.php(80.0));
        });
        r.insights = insights;
        r.analyze()
    };
    let result = compare(&play(false), &play(true));
    assert!(result.changes.is_empty());
    assert_eq!(result.figures[3].pinned, None);
    assert!(compare(&play(true), &play(false)).changes.is_empty());
}

#[test]
fn only_the_same_page_can_be_compared() {
    let one = page(None, 1.0).request;
    let mut other = one.clone();
    assert!(same_page(&one, &other));
    other.path = "/cart".into();
    assert!(!same_page(&one, &other));
    let mut sent = one.clone();
    sent.method = "POST".into();
    assert!(!same_page(&one, &sent));
}

#[test]
fn a_pin_comes_back_from_disk_as_it_was() {
    let folder = tempfile::tempdir().unwrap();
    let pins = Pins::at(folder.path().join("Flatline/pins"));
    assert!(pins.load("loom").unwrap().is_none());

    let r = request(|r| _ = r.query("select 'é' from `orders`", 60.0));
    let pin = Pin::new(site(Framework::Craft), &r.json()).unwrap();
    pins.save(&pin).unwrap();
    let loaded = pins.load("loom").unwrap().unwrap();
    assert_eq!(loaded.pinned_at_ms, pin.pinned_at_ms);
    assert_eq!(loaded.analysis().unwrap(), r.analyze());

    // Pinning again replaces it, and nothing else is left behind.
    let r = request(|r| _ = r.query("select * from `orders`", 70.0));
    pins.save(&Pin::new(site(Framework::Craft), &r.json()).unwrap())
        .unwrap();
    let again = pins.load("loom").unwrap().unwrap().analysis().unwrap();
    assert!(close(again.totals.duration_ms, 70.0));
    assert_eq!(
        std::fs::read_dir(folder.path().join("Flatline/pins")).unwrap().count(),
        1
    );

    pins.remove("loom").unwrap();
    pins.remove("loom").unwrap();
    assert!(pins.load("loom").unwrap().is_none());
}

#[test]
fn a_damaged_pin_is_reported_and_can_be_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let pins = Pins::at(folder.path());
    let r = request(|r| r.php(5.0));
    let pin = Pin::new(site(Framework::Craft), &r.json()).unwrap();
    pins.save(&pin).unwrap();
    let file = folder.path().join("loom.json");
    let whole = std::fs::read(&file).unwrap();
    let half = &whole[..whole.len() / 2];
    for damaged in [
        half,
        b"",
        b"\xFF\xFE",
        b"{}",
        br#"{"site":{"name":"loom","framework":"craft"},"pinned_at_ms":1,"trace":{}}"#,
    ] {
        std::fs::write(&file, damaged).unwrap();
        assert!(matches!(pins.load("loom"), Err(PinError::Damaged(_))));
    }
    pins.save(&pin).unwrap();
    assert!(pins.load("loom").unwrap().is_some());
}

#[test]
fn pins_are_private_and_stay_in_their_folder() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let pins = Pins::at(folder.path().join("pins"));
    let mut site = site(Framework::Craft);
    site.name = "../../Émile".into();
    pins.save(&Pin::new(site, &request(|r| r.php(5.0)).json()).unwrap())
        .unwrap();
    assert!(pins.load("../../Émile").unwrap().is_some());
    let files: Vec<_> = std::fs::read_dir(folder.path().join("pins"))
        .unwrap()
        .map(|file| file.unwrap())
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let inside = folder.path().join("pins").metadata().unwrap();
    assert_eq!(inside.permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_pin_that_cannot_be_saved_leaves_nothing_behind() {
    let folder = tempfile::tempdir().unwrap();
    // Something else is where the file should be.
    std::fs::create_dir(folder.path().join("loom.json")).unwrap();
    let pin = Pin::new(site(Framework::Craft), &request(|r| r.php(5.0)).json()).unwrap();
    assert!(matches!(Pins::at(folder.path()).save(&pin), Err(PinError::Disk(_))));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn something_else_than_a_trace_is_not_pinned() {
    assert!(Pin::new(site(Framework::Craft), b"404 page not found").is_err());
}

#[test]
fn a_duplicate_is_gone_when_only_other_values_are_left() {
    let page = |ids: &[u32]| {
        request(|r| {
            for id in ids {
                r.query(&format!("select * from `posts` where `id` = {id}"), 30.0);
                r.php(1.0);
            }
        })
        .analyze()
    };
    let (twice, once) = (page(&[5, 5, 6]), page(&[5, 6]));
    let said = |pinned, now| compare(pinned, now).summary;
    assert_eq!(said(&twice, &once), "Duplicate query is gone.");
    assert_eq!(said(&once, &twice), "1 new finding.");
    // With placeholders nobody knows whether these two are the same.
    let unknown = request(|r| {
        for _ in 0..2 {
            r.query("select * from `posts` where `id` = ?", 30.0);
            r.php(1.0);
        }
    });
    assert_eq!(said(&twice, &unknown.analyze()), "The same findings as before.");
}

#[test]
fn says_which_values_in_the_address_differ() {
    let said = |pinned: &str, now: &str| {
        let page = |query: &str| {
            let mut r = request(|r| r.php(10.0));
            r.path = format!("/blog{query}");
            r.analyze()
        };
        let (pinned, now) = (page(pinned), page(now));
        assert!(same_page(&pinned.request, &now.request));
        compare(&pinned, &now).other_values
    };
    assert_eq!(said("", ""), None);
    assert_eq!(said("?a=1&page=2", "?page=2&a=1"), None);
    for (pinned, now, expected) in [
        (
            "?a=1&page=2",
            "?a=1&page=3",
            "This address has ?page=3, the pinned one ?page=2.",
        ),
        ("", "?fixed=1", "This address has ?fixed=1, the pinned one doesn’t."),
        ("?page=2", "", "The pinned address has ?page=2, this one doesn’t."),
    ] {
        assert_eq!(said(pinned, now).as_deref(), Some(expected));
    }
    // Two secrets aren't shown, not even that they differ.
    assert_eq!(said("?token=abcdef", "?token=ghijkl"), None);
}

#[test]
fn an_address_shows_its_query_but_no_secrets() {
    let mut r = request(|r| r.php(1.0));
    r.path = "/blog?page=2&token=abcdef".into();
    let request = r.analyze().request;
    assert_eq!(
        (request.path.as_str(), request.query.as_deref()),
        ("/blog", Some("page=2&token=***"))
    );
    assert_eq!(request.address(), "/blog?page=2&token=***");
}

/// Two sides in turns, six rounds of three loads. The first load of each round has bad luck.
fn in_turns(ms: f64, offset: u64) -> Vec<Load> {
    let mut all = Vec::new();
    for round in 0..6 {
        for (at, more) in [60.0, 0.0, 30.0].into_iter().enumerate() {
            let load = loads(&[ms + more + round as f64]).remove(0);
            let started_at_ms = Some(1000 * (round as u64 + 1) + offset + at as u64);
            all.push(Load {
                started_at_ms,
                round: Some(round),
                ..load
            });
        }
    }
    all.sort_by(|a, b| a.duration_ms.total_cmp(&b.duration_ms));
    all
}

#[test]
fn loads_in_turns_are_judged_by_their_rounds() {
    let (before, after) = (page(None, 100.0), page(None, 100.0));
    let said = |was: f64, now: f64| compare(&before, &after).of_sets(&in_turns(was, 0), &in_turns(now, 500));
    // The times of all loads overlap, and the figures don't contradict the headline.
    let result = said(100.0, 96.0);
    assert_eq!(
        (result.verdict, result.headline.as_str()),
        (Verdict::Faster, "4.0 ms faster")
    );
    assert!(
        result.note.contains("in all 6 rounds") && result.note.contains("once in 32"),
        "{}",
        result.note
    );
    let duration = result.figures.iter().find(|figure| figure.name == "Duration").unwrap();
    assert_eq!((duration.pinned, duration.current), (Some(102.5), Some(98.5)));
    let result = said(100.0, 99.5);
    assert_eq!(result.verdict, Verdict::NoDifference);
    assert!(result.note.contains("under 1%"), "{}", result.note);
}

#[test]
fn a_set_from_before_counts_other_queries_so_those_are_not_compared() {
    let (before, after) = (page(None, 100.0), page(None, 100.0));
    let set = |queries: usize, schema_queries: usize, started_at_ms: Option<u64>| -> Vec<Load> {
        let all = loads(&[100.0, 101.0, 102.0]).into_iter();
        all.map(|load| Load {
            queries,
            schema_queries,
            started_at_ms,
            ..load
        })
        .collect()
    };
    let old = set(23, 3, None);
    let counts = |other: &[Load]| compare(&before, &after).of_sets(&old, other).counts;
    assert_eq!(counts(&set(23, 0, Some(5))), []);
    assert_eq!(counts(&set(12, 3, None)).len(), 1);
}

#[test]
fn one_round_never_says_faster() {
    let (before, after) = (page(None, 100.0), page(None, 20.0));
    // Without rounds two single loads that are this far apart do.
    assert_eq!(compare(&before, &after).verdict, Verdict::Faster);
    let one = |ms: f64, at: u64| {
        let load = loads(&[ms]).remove(0);
        vec![Load {
            started_at_ms: Some(at),
            round: Some(0),
            ..load
        }]
    };
    let result = compare(&before, &after).of_sets(&one(100.0, 1), &one(20.0, 2));
    assert_eq!(result.verdict, Verdict::NoDifference);
    assert!(result.note.contains("1 round is too few"), "{}", result.note);
}
