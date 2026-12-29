//! Findings of several pages together, files that are read again, and saved sets of loads.
#![cfg(feature = "native")]

mod common;

use common::{Request, request, site};
use flatline_core::{
    Analysis, Evidence, Finding, Framework, Kind, Load, SavedPage, SavedSet, Sets, What, add_up_changes,
    add_up_queries, changed_queries, compare, roll_up,
};

const IMAGE: &str = "select * from `images` where `id` = ?";
const ARROW: &str = "./dist/icons/arrow.svg";

/// A page with a list, of which every row shows an icon that is read from disk each time.
fn page(path: &str, icons: usize, images: usize) -> Request {
    let mut page = request(|r| {
        r.php(10.0);
        r.template("list.twig", |r| {
            for _ in 0..icons {
                r.template("icon.twig", |r| {
                    r.php(0.5);
                    r.reads(ARROW, 1, 0.02);
                });
            }
            for _ in 0..images {
                r.query(IMAGE, 1.0);
                r.php(0.1);
            }
        });
        r.lookups("vendor/autoload.php", 300, 1.0);
    });
    page.path = path.to_owned();
    page
}

fn of(analysis: &Analysis, kind: Kind) -> &Finding {
    analysis.findings.iter().find(|finding| finding.kind == kind).unwrap()
}

#[test]
fn a_file_that_is_read_again_and_again_is_named_with_who_does_it() {
    let analysis = page("/news", 40, 0).analyze();
    let files = of(&analysis, Kind::ManyFileLookups);
    let Evidence::Files(evidence) = &files.evidence else {
        panic!("{files:?}")
    };
    let rereads = evidence.rereads();
    assert_eq!(rereads.len(), 1, "{rereads:?}");
    assert_eq!((rereads[0].template, rereads[0].reads), (Some("icon.twig"), 40));
    assert_eq!((rereads[0].files[0].count, rereads[0].files[0].reads), (80, 40));
    assert!(
        files
            .why
            .contains("./dist/icons/arrow.svg is read 40 times, most of all by icon.twig"),
        "{}",
        files.why
    );
    assert!(files.fixes[0].contains("once per request"), "{:?}", files.fixes);
    assert!(files.fixes[1].contains("svg()"), "{:?}", files.fixes);
    assert!(
        files.fixes[2].starts_with("Leave the other lookups"),
        "{:?}",
        files.fixes
    );
    // The template itself says so too, before showing fewer items.
    let icon = of(&analysis, Kind::TemplateRenderedOften);
    assert!(
        icon.fixes[0].contains("./dist/icons/arrow.svg, which it uses, is read 40 times on this page"),
        "{:?}",
        icon.fixes
    );
    assert_eq!(icon.fixes.len(), 2);

    // In a prompt the names of files stand in the block with data only.
    for finding in [files, icon] {
        let (words, data) = finding.prompt.split_once("```text").unwrap();
        assert!(!words.contains("arrow") && !words.contains("icon.twig"), "{words}");
        assert!(data.contains("Read 40×: ./dist/icons/arrow.svg"), "{data}");
        assert!(words.contains("40 times"), "{words}");
    }
}

#[test]
fn only_files_of_the_site_that_are_really_read_count() {
    let said = |play: fn(&mut Request)| {
        let analysis = request(|r| {
            r.php(50.0);
            play(r);
        });
        let analysis = analysis.analyze();
        let files = of(&analysis, Kind::ManyFileLookups);
        let Evidence::Files(evidence) = &files.evidence else {
            panic!("{files:?}")
        };
        evidence.rereads().len()
    };
    assert_eq!(said(|r| r.reads("config/menu.json", 11, 1.0)), 1);
    assert_eq!(said(|r| r.reads("config/menu.json", 10, 1.0)), 0, "9 times again");
    assert_eq!(said(|r| r.lookups("web/uploads", 300, 1.0)), 0, "only checked");
    for path in [
        "vendor/a/icon.svg",
        "./vendor/a/icon.svg",
        "storage/runtime/a.bin",
        "templates/a.twig",
        "/etc/hosts",
    ] {
        let analysis = request(|r| {
            r.php(50.0);
            r.reads(path, 100, 1.0);
        });
        let analysis = analysis.analyze();
        let fixes = &of(&analysis, Kind::ManyFileLookups).fixes;
        assert!(fixes[0].starts_with("Mostly nothing to fix"), "{path}: {fixes:?}");
    }
}

#[test]
fn small_findings_of_many_pages_add_up() {
    let pages = [page("/a", 40, 0), page("/b", 60, 12), page("/c", 30, 15)].map(|page| page.analyze());
    let all = roll_up(&pages);
    let icon = &all.findings[0];
    assert_eq!(icon.kind, Kind::TemplateRenderedOften);
    assert_eq!((icon.pages, icon.count), (3, 130));
    let sum: f64 = pages
        .iter()
        .map(|page| of(page, Kind::TemplateRenderedOften).cost_ms)
        .sum();
    assert!((icon.cost_ms - sum).abs() < 1e-6);
    // Where it costs the most.
    assert_eq!(icon.worst.0, 1);
    assert_eq!(pages[1].findings[icon.worst.1].kind, icon.kind);

    let queries = all.findings.iter().find(|total| total.kind == Kind::NPlusOne).unwrap();
    assert_eq!((queries.pages, queries.count), (2, 27));
    // What is mostly of the framework comes after what isn't, whatever it costs.
    let files = all.findings.last().unwrap();
    assert!(files.framework && files.kind == Kind::ManyFileLookups, "{files:?}");

    let icon = all
        .templates
        .iter()
        .find(|template| template.name == "icon.twig")
        .unwrap();
    assert_eq!((icon.pages, icon.count), (3, 130));
    assert_eq!(all.files.len(), 1);
    assert_eq!((all.files[0].pages, all.files[0].reads), (3, 130));
    assert_eq!(roll_up(&[]).findings, []);
}

#[test]
fn changes_of_all_pages_add_up() {
    let before = [page("/a", 40, 12), page("/b", 60, 0), page("/c", 30, 12)].map(|page| page.analyze());
    let after = [page("/a", 40, 0), page("/b", 25, 0), page("/c", 30, 0)].map(|page| page.analyze());
    let results: Vec<_> = before.iter().zip(&after).map(|(was, now)| compare(was, now)).collect();
    let pages: Vec<_> = before
        .iter()
        .zip(&after)
        .zip(&results)
        .map(|((was, now), result)| (was, now, result))
        .collect();
    let changes = add_up_changes(&pages);
    let find = |kind: Kind| changes.iter().find(|change| change.kind == kind).unwrap();
    let queries = find(Kind::NPlusOne);
    assert_eq!((queries.what, queries.pages), (What::Gone, 2));
    assert_eq!((queries.before_count, queries.after_count), (24, 0));
    // Better on one page only: the sums decide.
    let icon = find(Kind::TemplateRenderedOften);
    assert_eq!((icon.before_count, icon.after_count, icon.pages), (130, 95, 3));
    assert_eq!(icon.what, What::Better);

    let each: Vec<_> = before
        .iter()
        .zip(&after)
        .map(|(was, now)| changed_queries(was, now))
        .collect();
    let queries = add_up_queries(&each);
    assert_eq!(queries.len(), 1);
    assert_eq!((queries[0].before, queries[0].after), (24, 0));

    // A page that failed has no findings, but nothing is solved.
    let mut failed = page("/a", 0, 0);
    failed.status = 500;
    let failed = failed.analyze();
    let result = compare(&before[0], &failed);
    assert_eq!(add_up_changes(&[(&before[0], &failed, &result)]), []);
}

/// Neither has a time that can be added up.
#[test]
fn errors_and_large_pages_that_are_solved_on_some_pages_are_better() {
    let failing = |path: &str, fails: bool, bytes: u64| {
        let mut page = request(|r| {
            r.php(20.0);
            let query = r.query("select * from `gone`", 0.0);
            if fails {
                r.fail(query, "Table gone is missing");
            }
        });
        page.path = path.to_owned();
        page.answer = Some((bytes, "text/html"));
        page.analyze()
    };
    let sum = |now: [(bool, u64); 3], kind: Kind| {
        let paths = ["/a", "/b", "/c"];
        let before = paths.map(|path| failing(path, kind == Kind::Error, 3_000_000));
        let mut after = Vec::new();
        for (path, (fails, bytes)) in paths.into_iter().zip(now) {
            after.push(failing(path, fails, bytes));
        }
        let both = |swap: bool| {
            let sides = before
                .iter()
                .zip(&after)
                .map(|(a, b)| if swap { (b, a) } else { (a, b) });
            let sides: Vec<(&Analysis, &Analysis)> = sides.collect();
            let results: Vec<_> = sides.iter().map(|(was, now)| compare(was, now)).collect();
            let pages: Vec<_> = sides
                .iter()
                .zip(&results)
                .map(|((was, now), result)| (*was, *now, result))
                .collect();
            add_up_changes(&pages).into_iter().find(|change| change.kind == kind)
        };
        (both(false), both(true))
    };
    let large = sum([(false, 60_000), (false, 60_000), (false, 3_000_000)], Kind::LargePage);
    let better = large.0.unwrap();
    assert_eq!((better.what, better.pages), (What::Better, 3));
    assert_eq!(better.bytes, Some([9_000_000, 3_120_000]));
    assert_eq!(large.1.unwrap().what, What::Worse);
    let errors = sum([(false, 60_000), (false, 60_000), (true, 60_000)], Kind::Error);
    let better = errors.0.unwrap();
    assert_eq!(
        (better.what, better.before_count, better.after_count),
        (What::Better, 3, 1)
    );
    let same = sum([(true, 3_000_000); 3], Kind::Error).0.unwrap();
    assert_eq!(same.what, What::Same);
}

#[test]
fn a_saved_set_stays() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let sets = Sets::at(folder.path().join("sets"));
    let set = |name: &str, saved_at_ms: u64| {
        let page = page("/news", 40, 12);
        let load = Load::of(&page.analyze());
        SavedSet {
            name: name.to_owned(),
            site: site(Framework::Craft),
            saved_at_ms,
            pages: vec![SavedPage::new(vec![load.clone(), load], 7, &page.json()).unwrap()],
        }
    };
    assert_eq!(sets.list("shop").unwrap().sets, []);
    assert!(sets.load("shop", "before").unwrap().is_none());
    sets.save("shop", &set("before", 1)).unwrap();
    sets.save("shop", &set("after.2", 2)).unwrap();
    assert!(sets.exists("shop", "before") && !sets.exists("other", "before"));

    let read = sets.load("shop", "before").unwrap().unwrap();
    assert_eq!((read.pages[0].loads.len(), read.pages[0].newest_ms), (2, 7));
    let analysis = read.pages[0].analysis(&read.site).unwrap();
    assert_eq!(Load::of(&analysis), read.pages[0].loads[0]);

    let found = sets.list("shop").unwrap().sets;
    let names: Vec<(&str, usize, usize)> = found
        .iter()
        .map(|set| (set.name.as_str(), set.pages, set.loads))
        .collect();
    assert_eq!(names, [("after.2", 1, 2), ("before", 1, 2)]);

    // A trace can hold customer data.
    let file = folder.path().join("sets/shop/before.json");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let mode = std::fs::metadata(folder.path().join("sets/shop"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);

    std::fs::write(&file, "{").unwrap();
    let problem = sets.load("shop", "before").unwrap_err().to_string();
    assert!(problem.contains("before is damaged"), "{problem}");
    // It doesn't hide the others.
    let found = sets.list("shop").unwrap();
    assert_eq!((found.sets.len(), found.damaged), (1, vec!["before".to_owned()]));
    assert!(sets.remove("shop", "before").unwrap());
    assert!(!sets.remove("shop", "before").unwrap());
    assert_eq!(sets.list("shop").unwrap().sets.len(), 1);
}

#[test]
fn a_set_has_a_name_that_is_no_trace_and_no_path() {
    for good in ["before", "after-2", "php8.4", "0-start", "with_cache"] {
        assert!(Sets::is_name(good), "{good}");
    }
    for bad in [
        "",
        "a1",
        "BEEF",
        "pinned",
        "Pinned",
        "../x",
        "a/b",
        ".hidden",
        "-x",
        "é",
        "a b",
        "a,b",
        &"x".repeat(61),
    ] {
        assert!(!Sets::is_name(bad), "{bad}");
    }
}
