//! Traces that are broken, half, or strange must give an answer and never a panic.

mod common;

use common::{answer, close, request, site};
use flatline_core::{Analysis, Framework, Kind, Outline, SpanCount, Trace, TraceError, compare, texts};
use serde_json::{Value, json};

fn analyze(spans: &[Value]) -> Analysis {
    let trace = Trace::from_json(&answer(spans)).unwrap();
    let analysis = Analysis::new(&trace, &site(Framework::Other("php".into())));
    // Everything a screen does with it has to work too.
    serde_json::to_string(&analysis).unwrap();
    analysis.list();
    compare(&analysis, &analysis);
    let mut open = vec![analysis.tree.tops()];
    let mut seen = 0;
    while let Some(spans) = open.pop() {
        seen += spans.len();
        open.extend(analysis.tree.fold(&spans).into_iter().map(|row| row.spans));
    }
    assert_eq!(
        seen,
        analysis.tree.spans.len(),
        "every span is somewhere in the tree, once"
    );
    analysis
}

fn page() -> common::Request {
    request(|r| {
        r.php(5.0);
        r.template("page.twig", |r| {
            for _ in 0..12 {
                r.prepared("select * from `a` where `id` = ?", 0.1, 0.5, 0.1);
            }
            r.php(120.0);
        });
        r.php(110.0);
    })
}

#[test]
fn answers_that_are_no_trace() {
    for json in ["", "nonsense", "7", "{\"result\":", "null"] {
        assert!(
            matches!(Trace::from_json(json.as_bytes()), Err(TraceError::Unreadable(_))),
            "{json}"
        );
    }
    for json in ["{}", "[]", "{\"result\":{}}", "{\"error\":{\"httpCode\":404}}"] {
        assert!(
            matches!(Trace::from_json(json.as_bytes()), Err(TraceError::Empty)),
            "{json}"
        );
    }
    assert!(matches!(Trace::from_json(&answer(&[])), Err(TraceError::Empty)));
}

#[test]
fn a_span_without_anything() {
    let analysis = analyze(&[json!({})]);
    assert_eq!((analysis.totals.spans, analysis.totals.queries), (1, 0));
    assert!(!analysis.request.page_load);
}

#[test]
fn a_trace_that_is_still_coming_in() {
    let mut spans = page().spans();
    spans.pop();
    let analysis = analyze(&spans);
    assert!(analysis.request.partial);
    assert!(
        close(analysis.totals.duration_ms, 128.4),
        "what has arrived so far: {}",
        analysis.totals.duration_ms
    );
    assert!(
        analysis.totals.files.is_none(),
        "the totals are on the span that is missing"
    );
    assert!(analysis.totals.templates.is_some());
    assert!(!common::kinds(&analysis).contains(&Kind::UnexplainedPhpTime));

    // Without the template around them, the queries have no parent.
    let analysis = analyze(&spans[1..]);
    assert!(analysis.request.partial);
    assert_eq!(common::kinds(&analysis), [Kind::NPlusOne]);
    // What a fix saves can only be said of the whole request.
    let promises = |analysis: &Analysis| {
        let finding = &analysis.findings[0];
        (!finding.gain.is_empty(), finding.prompt.contains("saves at most"))
    };
    assert_eq!(promises(&analysis), (false, false));
    assert_eq!(promises(&page().analyze()), (true, true));
}

#[test]
fn a_request_that_was_sent_with_a_traceparent_is_complete() {
    let mut spans = page().spans();
    let root = spans.last_mut().unwrap();
    root["parentSpanId"] = json!("00f067aa0ba902b7");
    root["flags"] = json!(769);
    // Laravel's own request span then stands beside it.
    let mut kernel = root.clone();
    kernel["spanId"] = json!("00000000000000ff");
    kernel["startTimeUnixNano"] = json!(common::nanoseconds(1.0));
    kernel["attributes"] = json!([]);
    spans.push(kernel);
    let analysis = analyze(&spans);
    assert!(!analysis.request.partial);
    assert_eq!(analysis.request.path, "/yarn");
    assert_eq!(analysis.tree.tops().len(), 1);
}

#[test]
fn a_call_that_lost_the_span_around_it_leaves_the_request_complete() {
    let mut r = common::request(|r| {
        r.query("select 1 from `yarn`", 2.0);
        r.http("http://search:7700/multi-search", 20.0, Some(200));
    });
    r.edit(1)["parentSpanId"] = json!("00f067aa0ba902b7");
    let analysis = r.analyze();
    assert!(!analysis.request.partial);
    assert_eq!(analysis.tree.tops().len(), 1);
    // A query without its parent says that a part never came in.
    r.edit(0)["parentSpanId"] = json!("00f067aa0ba902b8");
    assert!(r.analyze().request.partial);
    // And without the request's own span more is still to come.
    let mut spans = r.spans();
    spans.pop();
    spans.remove(0);
    assert!(analyze(&spans).request.partial);
}

#[test]
fn spans_that_are_each_others_parent() {
    let mut spans = page().spans();
    let ids: Vec<Value> = spans.iter().map(|span| span["spanId"].clone()).collect();
    spans[1]["parentSpanId"] = ids[2].clone();
    spans[2]["parentSpanId"] = ids[3].clone();
    spans[3]["parentSpanId"] = ids[1].clone();
    spans[4]["parentSpanId"] = ids[4].clone();
    analyze(&spans);
    let root = spans.len() - 1;
    spans[root]["parentSpanId"] = ids[0].clone();
    analyze(&spans);
}

#[test]
fn the_same_span_id_twice() {
    let mut spans = page().spans();
    spans.push(spans[3].clone());
    spans.push(spans[spans.len() - 2].clone());
    analyze(&spans);
}

#[test]
fn clocks_that_disagree() {
    let mut spans = page().spans();
    spans[2]["startTimeUnixNano"] = json!(common::nanoseconds(-500.0));
    spans[3]["endTimeUnixNano"] = json!("0"); // ends before it starts
    spans[5]["endTimeUnixNano"] = json!(u64::MAX.to_string());
    spans[6]["startTimeUnixNano"] = json!("not a number");
    spans[7]["startTimeUnixNano"] = json!(-5);
    let analysis = analyze(&spans);
    let percent: u32 = analysis
        .layers
        .iter()
        .filter_map(|row| row.time)
        .map(|time| time.percent)
        .sum();
    assert_eq!(percent, 100);
    assert!(
        analysis
            .layers
            .iter()
            .filter_map(|row| row.time)
            .all(|time| time.ms >= 0.0)
    );
}

#[test]
fn a_request_that_took_no_time() {
    let mut spans = page().spans();
    for span in &mut spans {
        span["startTimeUnixNano"] = json!("5");
        span["endTimeUnixNano"] = json!("5");
    }
    let analysis = analyze(&spans);
    assert!(analysis.findings.iter().all(|finding| finding.share.is_finite()));
}

#[test]
fn attributes_with_the_wrong_contents() {
    let mut spans = page().spans();
    let root = spans.len() - 1;
    spans[root]["attributes"] = common::attributes(&[
        ("insights.parts", json!("templates,files")),
        (
            "template.summary",
            json!("[{\"name\":\"a.twig\",\"count\":-1},{\"name\":\"b.twig\",\"count\":3},{\"na"),
        ),
        (
            "file.top_paths",
            json!("[{\"path\":\"a\"},7,{\"path\":\"b\",\"count\":12}]"),
        ),
        ("template.total_ms", json!("NaN")),
        ("file.ms", json!(-3.5)),
        ("http.response.status_code", json!("many")),
    ]);
    let analysis = analyze(&spans);
    assert_eq!(analysis.request.status, None);
    // The rows that can be read are used, the others are left out.
    assert!(common::kinds(&analysis).contains(&Kind::ManyFileLookups));
    spans[root]["attributes"] = json!([{ "key": "url.path" }, { "value": { "arrayValue": {} } }, { "key": "a", "value": { "boolValue": true } }]);
    analyze(&spans);
}

#[test]
fn paths_and_names_that_are_not_utf8() {
    let mut r = request(|r| {
        for i in 0..210 {
            r.lookups(&format!("uploads/caf@@/{i}"), 1, 0.01);
        }
        r.template("br@@d.twig", |r| r.php(60.0));
    });
    r.path = "/caf@@".into();
    // A lone 0xE9 is é in Latin-1, and no UTF-8.
    let json = r
        .json()
        .split(|byte| *byte == b'@')
        .map(<[u8]>::to_vec)
        .collect::<Vec<_>>()
        .join(&0xE9);
    let trace = Trace::from_json(&json).unwrap();
    let analysis = Analysis::new(&trace, &site(Framework::Craft));
    assert_eq!(common::kinds(&analysis), [Kind::SlowTemplate, Kind::ManyFileLookups]);
    assert!(analysis.request.path.starts_with("/caf\u{FFFD}"));
}

#[test]
fn ten_thousand_spans_flat_and_deep() {
    let started = std::time::Instant::now();
    let analysis = common::large(10_000).analyze();
    assert!(analysis.totals.spans > 9_900);

    // Each span inside the one before it: nothing may use the stack for every level.
    let id = |n: usize| format!("{n:016x}");
    let deep: Vec<Value> = (1..=10_000)
        .map(|n| {
            json!({ "spanId": id(n), "parentSpanId": if n == 1 { String::new() } else { id(n - 1) }, "name": format!("f{}", n % 7), "kind": 1,
                "startTimeUnixNano": common::nanoseconds(n as f64 * 0.001), "endTimeUnixNano": common::nanoseconds(100.0 - n as f64 * 0.001) })
        })
        .collect();
    let analysis = analyze(&deep);
    assert_eq!(analysis.tree.spans.len(), 10_000);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn what_runs_at_the_same_time_or_after_the_end_counts_once_in_a_row() {
    let mut r = request(|r| {
        r.php(10.0);
        for _ in 0..3 {
            r.http("https://prices.test/all", 300.0, Some(200));
        }
        r.php(10.0);
    });
    for (call, start) in [(0, 10.0), (1, 60.0), (2, 800.0)] {
        r.edit(call)["startTimeUnixNano"] = json!(common::nanoseconds(start));
        r.edit(call)["endTimeUnixNano"] = json!(common::nanoseconds(start + 300.0));
    }
    let analysis = analyze(&r.spans());
    let row = &analysis.tree.fold(&analysis.tree.tops())[0];
    // From 10 to 360, and from 800 until the end at 920.
    assert!(
        row.count == 3 && close(row.ms, 470.0) && close(row.own_ms, 470.0),
        "{row:?}"
    );
    let call = &analysis.findings[0];
    assert_eq!((call.kind, call.count), (Kind::SlowHttpCall, 3));
    assert!(close(call.cost_ms, row.ms), "{} {}", call.cost_ms, row.ms);
    let stretches = analysis.tree.stretches(&row.spans);
    assert_eq!(stretches.len(), 2);
    assert!(close(stretches[0].start_ms, 10.0) && close(stretches[0].end_ms, 360.0));
}

#[test]
fn a_query_of_no_time_stays_where_it_was() {
    let mut r = request(|r| {
        r.php(40.0);
        r.query("select * from `a` where `id` = ?", 0.0);
        r.php(10.0);
    });
    let analysis = analyze(&r.spans());
    let tree = &analysis.tree;
    assert_eq!(tree.request, Some(0));
    assert!(close(tree.spans[1].start_ms, 40.0) && tree.spans[1].ms == 0.0);
    // Without the request's own span nothing is taken for it.
    r.edit(0)["parentSpanId"] = json!("00000000000000aa");
    let spans = r.spans();
    let analysis = analyze(&spans[..1]);
    assert_eq!((analysis.tree.request, analysis.tree.tops().len()), (None, 1));
}

#[test]
fn renders_that_share_a_span_take_as_long_as_they_really_ran() {
    // 40 renders of 1 ms with an icon of 0.5 ms in each, and 9 ms of other work after each. After the 25th the add-on
    // records them together.
    let mut r = request(|r| {
        r.template("page.twig", |r| {
            for _ in 0..24 {
                r.template("card.twig", |r| (r.php(1.0), r.template("icon.twig", |r| r.php(0.5))).1);
                r.php(9.0);
            }
            r.template("card.twig", |r| {
                r.template("icon.twig", |r| r.php(8.0));
                r.php(16.0);
            });
        });
    });
    // The last card and its icon stand for 16 renders each, spread over 160 ms.
    let spans = r.spans().len() - 1;
    for (span, end) in [(spans - 2, 1.0), (spans - 1, 0.5)] {
        let calls = json!({ "key": "template.calls", "value": { "intValue": "16" } });
        r.edit(span)["attributes"].as_array_mut().unwrap().push(calls);
        r.edit(span)["endTimeUnixNano"] = json!(common::nanoseconds(r.now() + 136.0 - 1.5 + end));
    }
    r.edit(0)["endTimeUnixNano"] = json!(common::nanoseconds(r.now() + 136.0));
    r.php(136.0);
    let analysis = analyze(&r.spans());
    let tree = &analysis.tree;
    let page = tree.fold(&tree.tops()).remove(0);
    let cards = tree.fold(&page.spans).remove(0);
    let icons = tree.fold(&cards.spans).remove(0);
    assert_eq!((cards.count, icons.count), (40, 40));
    assert!(
        close(cards.ms, 60.0) && close(cards.own_ms, 40.0),
        "{} {}",
        cards.ms,
        cards.own_ms
    );
    assert!(
        close(icons.ms, 20.0) && close(icons.own_ms, 20.0),
        "{} {}",
        icons.ms,
        icons.own_ms
    );
    // Between two renders nothing says that one of them ran.
    let last = cards.spans[24];
    assert!(tree.spans[last as usize].shared_ms.is_some());
    let between = tree.running(tree.spans[last as usize].start_ms + 100.0);
    assert_eq!(between.last(), Some(&page.spans[0]));
    assert_eq!(
        tree.running(tree.spans[cards.spans[3] as usize].start_ms + 0.9).last(),
        Some(&cards.spans[3])
    );
}

#[test]
fn renders_that_share_a_span_do_not_get_the_templates_of_a_called_site() {
    let mut call = 0;
    let mut r = request(|r| {
        r.template("card.twig", |r| {
            call = r.http("https://prices.example/", 100.0, Some(200));
            r.php(8.0);
        });
        r.template("elsewhere.twig", |r| r.php(50.0));
        r.php(300.0);
    });
    // The card stands for 16 renders, and the other template ran in the site that it called.
    let calls = json!({ "key": "template.calls", "value": { "intValue": "16" } });
    let caller = r.edit(call)["spanId"].clone();
    r.edit(call - 1)["attributes"].as_array_mut().unwrap().push(calls);
    r.edit(call - 1)["endTimeUnixNano"] = json!(common::nanoseconds(400.0));
    r.edit(call + 1)["parentSpanId"] = caller;
    let analysis = analyze(&r.spans());
    let shared = analysis.tree.spans.iter().find_map(|span| span.shared_ms);
    assert!(close(shared.unwrap(), 108.0), "{shared:?}");
}

#[test]
fn a_trace_that_is_too_large_says_what_is_known_of_it() {
    let trace = common::request(|r| r.php(1500.0)).trace();
    let outline = |spans, count, request| Outline {
        trace_id: "5f".into(),
        start: common::START,
        end: common::START + 1_500_000_000,
        spans,
        count,
        request,
    };
    let done = Analysis::too_large(&outline(650_001, SpanCount::Exact, Some(trace)));
    assert_eq!((done.request.path.as_str(), done.request.status), ("/yarn", Some(200)));
    assert!(done.findings.is_empty() && !done.request.partial);
    assert_eq!(done.totals.duration_ms, 1500.0);
    let [why, _] = texts::too_large(&done);
    assert!(
        why.starts_with("This request has 650,001 spans. Flatline reads up to 50,000,"),
        "{why}"
    );

    let growing = Analysis::too_large(&outline(50_176, SpanCount::AtLeast, None));
    assert!(growing.request.partial && growing.request.is_web());
    assert_eq!(texts::spans(&growing), "more than 50,176 spans");
    let [why, _] = texts::too_large(&Analysis::too_large(&outline(0, SpanCount::Unknown, None)));
    assert!(why.contains("too many spans to count. Flatline reads up to"), "{why}");
    // Few spans with very long texts.
    let [why, _] = texts::too_large(&Analysis::too_large(&outline(9_000, SpanCount::Exact, None)));
    assert!(
        why.contains("9,000 spans. Together they hold more than Flatline reads."),
        "{why}"
    );
}
