//! A made-up museum site: the same pages, with the same figures, as in `mockups/index.html`.

use std::sync::Arc;

use flatline_core::{Analysis, JaegerAddress, Outline, Project, SpanCount, Trace};
use flatline_ui::{Listed, Snapshot};

use crate::recorder::Recorder;
use crate::sql;

const TABLES: &str = "info,sites,sitegroups,elements,elements_sites,entries,entrytypes,sections,sections_sites,structures,\
structureelements,categories,categorygroups,assets,assets_sites,volumes,volumefolders,relations,globalsets,fields,\
fieldlayouts,imagetransforms,imagetransformindex,users,usergroups,tags,taggroups,drafts,revisions,tokens,sessions,\
sitesettings,searchindex,queue";

const MANIFEST: &str = "/var/www/html/web/dist/.vite/manifest.json";
const HOT: &str = "/var/www/html/web/dist/hot";
const TRANSFORMS: &str = "/var/www/html/config/image-transforms.php";

pub fn snapshot(now_ms: u64) -> Snapshot {
    snapshot_in(now_ms, |recorder| recorder)
}

/// With every request recorded in this way.
pub fn snapshot_in(now_ms: u64, way: fn(Recorder) -> Recorder) -> Snapshot {
    let ago = |seconds: u64| now_ms - seconds * 1000;
    let record = |seed: u32, seconds: u64| way(Recorder::new(seed, ago(seconds)));
    let requests = [
        exhibitions_in(record(11, 12)),
        entry(record(5, 95)),
        about_in(record(3, 170)),
        whats_on(record(8, 260)),
        archive(record(4, 410)),
        collection(record(21, 900)),
        exhibitions_in(record(17, 1500)),
    ];
    let project = |name: &str, kind: &str, php: &str, newest_ms| Listed {
        project: Project {
            name: name.to_owned(),
            root: format!("/sites/{name}").into(),
            project_type: kind.to_owned(),
            php: php.to_owned(),
            url: Some(format!("https://{name}.ddev.site")),
            service: name.to_owned(),
            jaeger: Some(JaegerAddress {
                host: format!("{name}.ddev.site"),
                http_port: 16686,
                https_port: Some(16687),
            }),
            addon: true,
            tracing: true,
            insights: true,
        },
        newest_ms,
    };
    let mut projects = vec![
        project("harbour-museum", "craftcms", "8.3", Some(ago(12))),
        project("loom-and-thread", "laravel", "8.4", Some(ago(340))),
        project("tide-tables", "laravel", "8.3", None),
        project("ferry-times", "craftcms", "8.2", None),
        project("brick-and-beam", "craftcms", "8.2", None),
        project("old-lighthouse", "craftcms", "7.4", None),
    ];
    projects[3].project.tracing = false;
    projects[4].project.addon = false;
    Snapshot {
        projects,
        open: Some("harbour-museum".to_owned()),
        requests: requests.map(Arc::new).into(),
        problem: None,
        pinned: None,
        pin_problem: None,
    }
}

/// The newest page is pinned, and was loaded again after its loop was fixed.
#[allow(dead_code, reason = "not every test that has this file uses it")]
pub fn after_a_fix(now_ms: u64) -> Snapshot {
    let mut snapshot = snapshot(now_ms);
    snapshot.pinned = snapshot.requests.first().cloned();
    snapshot
        .requests
        .insert(0, Arc::new(exhibitions_fixed(500_000, now_ms)));
    snapshot
}

fn analyze(recorder: Recorder, path: &str, status: u16) -> Analysis {
    let site = flatline_core::Site {
        name: "harbour-museum".to_owned(),
        framework: flatline_core::Framework::Craft,
    };
    Analysis::new(&recorder.finish("GET", path, status), &site)
}

fn boot(r: &mut Recorder, route_ms: f64) {
    r.php(34.0);
    r.query(sql::INFO, 0.8);
    r.php(5.0);
    r.query(sql::CONFIG, 9.5);
    r.php(16.0);
    r.query(sql::PLUGINS, 0.9);
    r.php(11.0);
    r.query(sql::SITES, 0.8);
    r.php(9.0);
    r.query(sql::ROUTE, route_ms);
    r.php(6.0);
}

fn head(r: &mut Recorder) {
    r.template("_partials/head.twig", |r| {
        r.php(4.0);
        let ms = r.about(2.4);
        r.call(
            "GET",
            "http://localhost:5173/@vite/client",
            ms,
            Err("Connection refused"),
        );
        r.lookups(14, 1.1, &[(MANIFEST, 2), (HOT, 2)]);
        r.php(5.0);
    });
}

fn navigation(r: &mut Recorder) {
    r.template("_partials/navigation.twig", |r| {
        r.php(3.0);
        r.query(sql::NAV, 8.6);
        r.php(11.0);
        r.query(sql::NAV, 8.2);
        r.php(7.0);
    });
}

fn footer(r: &mut Recorder) {
    r.template("_partials/footer.twig", |r| {
        r.php(5.0);
        r.query(sql::NAV, 8.3);
        r.php(6.0);
        r.query(sql::HOURS, 1.7);
        r.php(4.0);
    });
}

/// A list of cards that each ask for their own relations.
#[allow(dead_code, reason = "only the tests ask for one page")]
pub fn exhibitions(seed: u32, at: u64) -> Analysis {
    exhibitions_in(Recorder::new(seed, at))
}

pub fn exhibitions_in(r: Recorder) -> Analysis {
    cards(r, false)
}

/// The same page when those are asked for at once.
pub fn exhibitions_fixed(seed: u32, at: u64) -> Analysis {
    cards(Recorder::new(seed, at), true)
}

/// The same page with a mistake in the fix.
pub fn exhibitions_failed(at: u64) -> Analysis {
    let mut r = Recorder::new(5, at);
    boot(&mut r, 2.1);
    r.php(42.0);
    analyze(r, "/exhibitions", 500)
}

/// The page before or after the fix.
pub fn cards(mut r: Recorder, fixed: bool) -> Analysis {
    boot(&mut r, 2.1);
    for table in TABLES.split(',') {
        r.query(&format!("SHOW FULL COLUMNS FROM `{table}`"), 1.7);
    }
    r.php(42.0);
    r.query(sql::LISTING, 186.0);
    r.php(22.0);
    if fixed {
        r.query_exactly(
            &sql::RELATED.replace("`sourceId` = :qp0", "`sourceId` IN (:qp0, :qp1)"),
            61.4,
        );
        r.php(14.0);
        let assets = sql::ASSET.replace("= :qp0", "IN (:qp0, :qp1, :qp2, :qp3)");
        r.query(&assets.replace(" LIMIT 1", ""), 11.2);
        r.php(5.0);
        r.query(sql::TRANSFORMS, 7.6);
        r.php(9.0);
    }
    r.template("_layouts/base.twig", |r| {
        r.php(7.0);
        head(r);
        navigation(r);
        r.template("exhibitions/_index.twig", |r| {
            r.php(18.0);
            r.template("_blocks/timeline.twig", |r| {
                r.php(96.0);
                r.query(sql::SETTING, 1.1);
                r.php(118.0);
            });
            r.php(12.0);
            for i in 0..22 {
                r.template("_components/exhibition-card.twig", |r| {
                    r.php(2.4);
                    if !fixed {
                        r.query(sql::RELATED, 5.9);
                        r.query(sql::VENUE, 5.2);
                        r.query(sql::ASSET, 3.6);
                        r.query(sql::TRANSFORM, 2.2);
                        r.query(sql::TRANSFORM, 2.1);
                    }
                    let small = format!("/var/www/html/web/uploads/_card/exhibition-{}.webp", i + 1);
                    let large = format!("/var/www/html/web/uploads/_card@2x/exhibition-{}.webp", i + 1);
                    let (lookups, ms, each) = if fixed { (4, 1.1, 1) } else { (19, 8.2, 6) };
                    r.lookups(lookups, ms, &[(TRANSFORMS, 1), (&small, each), (&large, each)]);
                    r.php(if fixed { 4.2 } else { 11.0 } + if i % 5 == 3 { 9.0 } else { 0.0 });
                });
                r.php(0.8);
            }
            r.php(9.0);
        });
        footer(r);
        r.php(6.0);
    });
    r.php(18.0);
    analyze(r, "/exhibitions", 200)
}

fn collection(mut r: Recorder) -> Analysis {
    boot(&mut r, 1.9);
    r.php(24.0);
    r.query(&sql::LISTING.replace("LIMIT 22", "LIMIT 412"), 141.0);
    r.php(48.0);
    r.template("_layouts/base.twig", |r| {
        r.php(6.0);
        head(r);
        navigation(r);
        r.template("collection/_index.twig", |r| {
            r.php(26.0);
            for i in 0..412 {
                r.template("_components/object-tile.twig", |r| {
                    r.php(0.7);
                    r.query(sql::ASSET, 2.6);
                    r.query(sql::TRANSFORM, 1.7);
                    r.query(sql::COUNT, 1.3);
                    let tile = format!("/var/www/html/web/uploads/_tile/object-{}.webp", 1000 + i);
                    r.lookups(7, 0.9, &[(&tile, 3), (TRANSFORMS, 1)]);
                    r.php(0.9 + if i % 24 == 23 { 24.0 } else { 0.0 });
                });
                r.php(0.1);
            }
            r.php(20.0);
        });
        footer(r);
        r.php(5.0);
    });
    r.php(16.0);
    analyze(r, "/collection", 200)
}

fn whats_on(mut r: Recorder) -> Analysis {
    boot(&mut r, 1.8);
    r.php(18.0);
    r.query(&sql::LISTING.replace("LIMIT 22", "LIMIT 12"), 31.0);
    r.php(9.0);
    r.call("GET", "https://api.ticketbox.example/v1/sessions", 486.2, Ok(200));
    r.php_exactly(163.7);
    r.template("_layouts/base.twig", |r| {
        r.php(6.0);
        head(r);
        navigation(r);
        r.template("whats-on/_index.twig", |r| {
            r.php(14.0);
            for _ in 0..12 {
                r.template("_components/session-row.twig", |r| r.php(1.9));
            }
            r.php(8.0);
        });
        footer(r);
    });
    r.php(12.0);
    analyze(r, "/whats-on", 200)
}

/// A quick page without findings.
#[allow(dead_code, reason = "only the tests ask for one page")]
pub fn about(seed: u32, at: u64) -> Analysis {
    about_in(Recorder::new(seed, at))
}

/// What a page asks for when the site has none of its uploads, newest first.
#[allow(dead_code, reason = "not every test that has this file uses it")]
pub fn missing_media(at: u64) -> Vec<Analysis> {
    let one = |seed: u32, path: &str, query: Option<&str>, status: u16| {
        let mut r = Recorder::new(seed, at + 600 - u64::from(seed) * 5);
        boot(&mut r, 1.6);
        let mut analysis = analyze(r, path, status);
        analysis.request.query = query.map(str::to_owned);
        analysis
    };
    let transform = "/actions/assets/generate-transform";
    vec![
        one(31, transform, Some("transformId=104"), 500),
        one(32, transform, Some("transformId=99"), 500),
        one(33, transform, Some("transformId=74"), 500),
        one(34, transform, Some("transformId=94"), 500),
        one(35, transform, Some("transformId=109"), 500),
        one(36, "/uploads/images/harbour-at-dawn.mp4", None, 404),
        one(37, "/uploads/images/model-ship.jpg", None, 404),
        one(38, "/uploads/images/lighthouse.svg", None, 404),
    ]
}

/// Craft's queue that ran over the web, with a trace that is too large to read. While it runs, its address isn't known.
#[allow(dead_code, reason = "not every test that has this file uses it")]
pub fn queue_run(now_ms: u64, done: bool) -> Analysis {
    let (start, end) = ((now_ms - 190_000) * 1_000_000, (now_ms - 4_000) * 1_000_000);
    let text = |key: &str, value: &str| serde_json::json!({ "key": key, "value": { "stringValue": value } });
    let own = serde_json::json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": [{
        "traceId": "c4a5", "spanId": "1", "kind": 2, "startTimeUnixNano": start, "endTimeUnixNano": end,
        "attributes": [
            text("http.request.method", "POST"),
            text("url.path", "/actions/queue/run"),
            text("http.response.status_code", "200"),
        ],
    }] }] }] } });
    let own = Trace::from_json(own.to_string().as_bytes()).expect("a trace");
    Analysis::too_large(&Outline {
        trace_id: "c4a5".to_owned(),
        start,
        end,
        spans: if done { 648_213 } else { 50_688 },
        count: if done { SpanCount::Exact } else { SpanCount::AtLeast },
        request: done.then_some(own),
    })
}

fn about_in(mut r: Recorder) -> Analysis {
    r.php(28.0);
    r.query(sql::INFO, 0.7);
    r.php(6.0);
    r.query(sql::CONFIG, 7.2);
    r.php(13.0);
    r.query(sql::PLUGINS, 0.8);
    r.php(8.0);
    r.query(sql::SITES, 0.7);
    r.php(7.0);
    r.query(sql::ROUTE, 1.4);
    r.php(8.0);
    r.template("_layouts/base.twig", |r| {
        r.php(5.0);
        r.template("_partials/head.twig", |r| {
            r.php(5.0);
            r.lookups(12, 0.9, &[(MANIFEST, 2)]);
        });
        r.template("_partials/navigation.twig", |r| {
            r.php(3.0);
            r.query(sql::NAV, 7.4);
            r.php(8.0);
        });
        r.template("about/_entry.twig", |r| {
            r.php(9.0);
            r.query(sql::ASSET, 1.8);
            r.php(11.0);
        });
        r.template("_partials/footer.twig", |r| {
            r.php(4.0);
            r.query(sql::HOURS, 1.3);
            r.php(3.0);
        });
    });
    r.php(7.0);
    analyze(r, "/about", 200)
}

fn entry(mut r: Recorder) -> Analysis {
    boot(&mut r, 1.7);
    r.php(12.0);
    r.query(sql::RELATED, 4.4);
    r.php(8.0);
    r.template("_layouts/base.twig", |r| {
        r.php(6.0);
        head(r);
        navigation(r);
        r.template("exhibitions/_entry.twig", |r| {
            r.php(21.0);
            r.query(sql::VENUE, 3.7);
            r.php(9.0);
            r.template("_blocks/gallery.twig", |r| {
                for i in 0..14 {
                    r.php(3.6);
                    r.query(sql::ASSET, 2.9);
                    r.query(sql::TRANSFORM, 1.9);
                    let image = format!("/var/www/html/web/uploads/_gallery/salt-{}.webp", i + 1);
                    r.lookups(6, 1.2, &[(&image, 3)]);
                }
                r.php(9.0);
            });
            r.php(16.0);
        });
        footer(r);
    });
    r.php(14.0);
    analyze(r, "/exhibitions/salt-and-steam", 200)
}

fn archive(mut r: Recorder) -> Analysis {
    boot(&mut r, 1.9);
    r.php(17.0);
    r.query_exactly(&sql::LISTING.replace("LIMIT 22", "LIMIT 24 OFFSET 2352"), 74.6);
    r.php(8.0);
    r.template("_layouts/base.twig", |r| {
        r.php(6.0);
        head(r);
        navigation(r);
        r.template("exhibitions/_archive.twig", |r| {
            r.php(12.0);
            r.fail(
                "Twig\\Error\\RuntimeError",
                "Impossible to access an attribute (\"title\") on a null variable.",
                "Twig\\Error\\RuntimeError: Impossible to access an attribute\n\
                 \tat __TwigTemplate_4f1c.doDisplay(exhibitions/_archive.twig:38)\n\tat __TwigTemplate_9b2e.doDisplay(_layouts/base.twig:21)\n\
                 \tat craft.web.View.renderPageTemplate(View.php:512)\n\tat craft.web.Controller.renderTemplate(Controller.php:239)",
            );
        });
    });
    r.php(31.0);
    analyze(r, "/exhibitions/archive", 500)
}
