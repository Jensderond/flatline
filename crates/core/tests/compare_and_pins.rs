//! Pin a request, keep it on disk, and compare it with a later one.
#![cfg(feature = "native")]

mod common;

use common::{close, request, site};
use flatline_core::{Analysis, Comparison, Framework, Pin, PinError, Pins, What, compare, same_page};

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

#[test]
fn small_steps_count_as_the_same() {
    let change = |before: f64, after: f64| rows(&compare(&page(None, before), &page(None, after)))[0];
    assert_eq!(change(100.0, 124.0), (What::Same, false));
    assert_eq!(change(100.0, 125.0), (What::Worse, false));
    assert_eq!(change(100.0, 150.0), (What::Worse, true));
    assert_eq!(change(100.0, 75.0), (What::Better, false));
    // A quarter more, but not even 5 ms.
    let small = |ms: f64| page(Some(ms), 1.0);
    assert_eq!(rows(&compare(&small(1.0), &small(1.3))), [(What::Same, false)]);
    let result = compare(&page(None, 100.0), &page(None, 105.0));
    assert_eq!(
        (result.headline.as_str(), result.summary.as_str()),
        ("About as fast", "The same findings as before.")
    );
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
}

#[test]
fn something_else_than_a_trace_is_not_pinned() {
    assert!(Pin::new(site(Framework::Craft), b"404 page not found").is_err());
}
