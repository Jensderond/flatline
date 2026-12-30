//! Every type of finding, at its limit and just below it.

mod common;

use common::{close, kinds, large, only, request};
use flatline_core::{Analysis, Answer, Check, Evidence, Finding, Kind, Layer, ListItem, Place, Queries, Range, Trace};
use serde_json::json;

const AUTHOR: &str = "select * from `authors` where `id` = ? limit 1";

fn queries(finding: &Finding) -> &Queries {
    match &finding.evidence {
        Evidence::Queries(queries) => queries,
        other => panic!("{other:?}"),
    }
}

fn template(name: &str) -> Place {
    Place::Template {
        name: name.into(),
        others: 0,
        mostly: false,
    }
}

#[test]
fn a_quiet_request_has_no_findings_but_says_what_was_checked() {
    let analysis = request(|r| {
        r.php(20.0);
        r.query("select * from `a` where `id` = 1", 2.0);
        r.template("page.twig", |r| r.php(10.0));
    })
    .analyze();
    assert!(analysis.findings.is_empty());
    assert_eq!(analysis.checks.len(), 10);
    assert_eq!(analysis.checks[3].this_request, "slowest: 2.0 ms");
    assert_eq!(analysis.request.path, "/yarn");
    assert!(analysis.request.page_load && !analysis.request.partial);
}

#[test]
fn n_plus_one_from_ten_times_in_a_row() {
    let play = |times: usize| {
        request(|r| {
            for _ in 0..times {
                r.template("card.twig", |r| {
                    r.prepared(AUTHOR, 0.1, 0.5, 0.2);
                    r.php(1.0);
                });
            }
        })
        .analyze()
    };
    assert!(play(9).findings.is_empty());
    let analysis = play(10);
    let finding = only(&analysis);
    assert_eq!(
        (finding.kind, finding.count, finding.subject.as_str()),
        (Kind::NPlusOne, 10, "authors")
    );
    assert_eq!(finding.place, template("card.twig"));
    assert!(
        close(finding.cost_ms, 8.0),
        "prepare and fetch count too: {}",
        finding.cost_ms
    );
    // From the first query to the last: ten of 0.5 ms, with 1.3 ms in between.
    assert!(close(queries(finding).loop_ms.unwrap(), 16.7));
    assert!(
        close(finding.max_gain_ms, 17.0),
        "with the first prepare and the last fetch"
    );
    assert_eq!(finding.spans.len(), 10);
}

#[test]
fn repeated_query_from_ten_times_spread_out() {
    let play = |groups: usize, last: usize| {
        request(|r| {
            for group in 0..groups {
                for _ in 0..if group + 1 == groups { last } else { 5 } {
                    r.query(AUTHOR, 0.5);
                    r.php(0.1);
                }
                r.php(20.0);
            }
        })
        .analyze()
    };
    assert!(play(2, 4).findings.is_empty());
    let analysis = play(2, 5);
    assert_eq!((only(&analysis).kind, only(&analysis).count), (Kind::RepeatedQuery, 10));
    assert_eq!(only(&analysis).ranges.len(), 2);
}

#[test]
fn unrelated_queries_in_between_make_it_repeated() {
    let analysis = request(|r| {
        for i in 0..12 {
            r.query(AUTHOR, 0.5);
            r.query(&format!("select * from `t{i}` where `id` = ?"), 0.5);
        }
    })
    .analyze();
    assert_eq!(kinds(&analysis), [Kind::RepeatedQuery]);
    // What the loop itself does now and then is no interruption.
    let analysis = request(|r| {
        for i in 0..24 {
            r.query(AUTHOR, 0.5);
            if i % 3 == 0 {
                r.query("select * from `photos` where `id` = ?", 0.5);
            }
        }
    })
    .analyze();
    assert_eq!(kinds(&analysis), [Kind::NPlusOne]);
}

#[test]
fn one_loop_is_one_finding() {
    let analysis = request(|r| {
        for _ in 0..22 {
            r.query("select * from `authors` where `id` = ?", 2.0);
            r.query("select * from `images` where `id` = ?", 1.0);
            r.query("select * from `images` where `id` = ?", 1.0);
            r.php(1.0);
        }
        r.php(50.0);
        for _ in 0..12 {
            r.query("select * from `tags` where `id` = ?", 1.0);
        }
    })
    .analyze();
    assert_eq!(kinds(&analysis), [Kind::NPlusOne, Kind::NPlusOne]);
    let finding = &analysis.findings[0];
    assert_eq!(
        (finding.count, queries(finding).rounds, finding.subject.as_str()),
        (66, 22, "authors and 1 more")
    );
    assert!(close(finding.cost_ms, 88.0));
    assert!(
        finding
            .why
            .contains("The page runs 66 queries in 22 rounds of a loop, about 3 per round."),
        "{}",
        finding.why
    );
    assert_eq!(analysis.findings[1].subject, "tags");
}

#[test]
fn duplicate_query_needs_the_same_text_without_placeholders() {
    let play = |first: &'static str, second: &'static str| {
        request(|r| {
            r.query(first, 3.0);
            r.php(1.0);
            r.query(second, 1.0);
        })
        .analyze()
    };
    let same = "select count(*) from `posts` where `state` = 'live'";
    let analysis = play(same, same);
    let finding = only(&analysis);
    assert_eq!((finding.kind, finding.count), (Kind::DuplicateQuery, 2));
    assert!(
        close(finding.cost_ms, 4.0) && close(finding.max_gain_ms, 3.0),
        "the quickest run stays"
    );
    assert!(
        play(same, "select count(*) from `posts` where `state` = 'draft'")
            .findings
            .is_empty()
    );
    assert!(play(AUTHOR, AUTHOR).findings.is_empty());
    assert!(
        play("select 1 from `a` where `b` = :c", "select 1 from `a` where `b` = :c")
            .findings
            .is_empty()
    );
    assert!(play("SAVEPOINT a", "SAVEPOINT a").findings.is_empty());
}

#[test]
fn a_duplicate_is_found_beside_the_same_statement_with_other_values() {
    let play = |ids: &[u32]| {
        request(|r| {
            for id in ids {
                r.query(&format!("select * from `posts` where `id` = {id}"), 20.0);
                r.php(1.0);
            }
        })
        .analyze()
    };
    let analysis = play(&[6, 5, 5, 7, 5]);
    let finding = only(&analysis);
    assert_eq!((finding.kind, finding.count), (Kind::DuplicateQuery, 3));
    assert!(close(finding.cost_ms, 60.0) && close(finding.max_gain_ms, 40.0));
    let row = &queries(finding).statements[0];
    assert!(row.sql.ends_with("= 5") && row.identical, "{}", row.sql);
    assert_eq!(finding.fixes, ["Run it once and pass the result on."]);

    let analysis = play(&[5, 6, 5, 6]);
    assert_eq!(kinds(&analysis), [Kind::DuplicateQuery; 2]);
    assert_ne!(analysis.findings[0].id, analysis.findings[1].id);
    assert!(play(&[1, 2, 3, 4]).findings.is_empty());
}

/// The figures of a request without findings, with the limit of each. `None` when it isn't a figure.
fn over_the_limit(analysis: &Analysis) -> Vec<&Check> {
    let figure = |words: &str| {
        let mut words = words.split_whitespace();
        let number = words.find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
        let value: f64 = number.trim_end_matches(['×', ',']).replace(',', "").parse().ok()?;
        Some(if words.next() == Some("s") {
            value * 1000.0
        } else {
            value
        })
    };
    let is_over =
        |check: &&Check| figure(&check.this_request) >= figure(&check.limit) && figure(&check.limit).is_some();
    analysis.checks.iter().filter(is_over).collect()
}

#[test]
fn what_stayed_under_the_limits_shows_no_figure_over_one() {
    let transactions = request(|r| {
        for _ in 0..3 {
            r.query("BEGIN", 0.1);
            r.query("COMMIT", 0.1);
        }
    });
    let mut at_once = request(|r| {
        (0..12).for_each(|_| _ = r.query(AUTHOR, 0.0));
        r.php(60.0);
    });
    for i in 0..12 {
        beside(&mut at_once, i, 10.0, 40.0);
    }
    let calls = String::from_utf8(request(|r| r.template("page.twig", |r| r.php(5.0))).json()).unwrap();
    let calls = calls.replace(r#"\"count\":1,"#, r#"\"count\":60,"#);
    let calls = calls.replace(r#"\"kind\":\"render\""#, r#"\"kind\":\"macro\""#);
    let calls = Trace::from_json(calls.as_bytes()).unwrap();
    // A pause in a request that is still coming in says nothing.
    let mut spans = request(|r| {
        r.query("select 1 from `a`", 1.0);
        r.php(300.0);
        r.query("select 1 from `b`", 1.0);
    })
    .spans();
    spans.pop();
    let partial = Trace::from_json(&common::answer(&spans)).unwrap();

    let site = common::site(flatline_core::Framework::Craft);
    for (what, analysis) in [
        ("transactions", transactions.analyze()),
        ("queries at once", at_once.analyze()),
        ("macros", Analysis::new(&calls, &site)),
        ("partial", Analysis::new(&partial, &site)),
    ] {
        assert!(analysis.findings.is_empty(), "{what}: {:?}", kinds(&analysis));
        let over = over_the_limit(&analysis);
        assert!(over.is_empty(), "{what}: {over:?}");
    }
    assert_eq!(
        over_the_limit(&twelve_times()).len(),
        2,
        "this can see one that is over"
    );
}

/// N+1 and repeated queries have the same figure in the checks.
fn twelve_times() -> Analysis {
    request(|r| (0..12).for_each(|_| _ = r.query(AUTHOR, 1.0))).analyze()
}

#[test]
fn the_same_query_ten_times_in_a_row_is_a_loop_that_runs_it_once_too_often() {
    let analysis = request(|r| {
        for _ in 0..10 {
            r.query("select * from `settings`", 0.5);
        }
    })
    .analyze();
    let finding = only(&analysis);
    assert_eq!(finding.kind, Kind::NPlusOne);
    assert_eq!(
        finding.fixes,
        ["Ask settings once, before the loop. The query is the same every time."]
    );
}

#[test]
fn slow_query_from_50_ms() {
    let play = |ms: f64| request(|r| _ = r.query(AUTHOR, ms)).analyze();
    assert!(play(49.99).findings.is_empty());
    assert_eq!((only(&play(50.0)).kind, only(&play(50.0)).count), (Kind::SlowQuery, 1));
}

#[test]
fn slow_queries_of_a_loop_are_not_counted_twice() {
    let analysis = request(|r| {
        for _ in 0..10 {
            r.query(AUTHOR, 60.0);
        }
    })
    .analyze();
    assert_eq!(kinds(&analysis), [Kind::NPlusOne]);
}

#[test]
fn slow_template_from_50_ms_of_its_own() {
    let play = |own: f64| {
        request(|r| {
            r.template("page.twig", |r| {
                r.query(AUTHOR, 40.0);
                r.lookups("a.txt", 3, 5.0);
                r.php(own);
                r.template("part.twig", |r| r.php(30.0));
            });
        })
        .analyze()
    };
    assert!(play(49.99).findings.is_empty());
    let analysis = play(50.0);
    let finding = only(&analysis);
    assert_eq!(
        (finding.kind, &finding.place),
        (Kind::SlowTemplate, &template("page.twig"))
    );
    assert!(
        close(finding.cost_ms, 50.0),
        "without queries, lookups and other templates"
    );
    let Evidence::Template(evidence) = &finding.evidence else {
        panic!()
    };
    assert!(close(evidence.self_ms, 95.0) && close(evidence.query_ms, 40.0));
    assert_eq!(
        (evidence.path.as_str(), evidence.renders.as_slice()),
        ("templates/page.twig", &["part.twig".to_owned()][..])
    );
}

#[test]
fn template_rendered_often_from_20_times() {
    let play = |times: usize, each: f64| {
        request(|r| {
            r.template("page.twig", |r| {
                for _ in 0..times {
                    r.template("card.twig", |r| r.php(each));
                }
            });
        })
        .analyze()
    };
    assert!(play(19, 1.0).findings.is_empty());
    assert_eq!(
        (only(&play(20, 1.0)).kind, only(&play(20, 1.0)).count),
        (Kind::TemplateRenderedOften, 20)
    );
    // One finding for one template, also when both limits are passed.
    assert_eq!(kinds(&play(20, 10.0)), [Kind::TemplateRenderedOften]);
    assert_eq!(kinds(&play(20, 50.0)), [Kind::SlowTemplate]);
    assert_eq!(kinds(&play(10, 10.0)), [Kind::SlowTemplate]);
}

#[test]
fn many_file_lookups_from_200_or_10_of_one_path() {
    let play = |paths: usize, each: usize| {
        request(|r| {
            r.template("page.twig", |r| {
                for i in 0..paths {
                    r.lookups(&format!("cache/{i}.txt"), each, 0.1);
                }
            });
            r.php(1.0);
        })
        .analyze()
    };
    assert!(play(199, 1).findings.is_empty());
    assert_eq!(only(&play(200, 1)).kind, Kind::ManyFileLookups);
    assert!(play(1, 9).findings.is_empty());
    let analysis = play(1, 10);
    assert_eq!(
        (only(&analysis).count, &only(&analysis).place),
        (10, &template("page.twig"))
    );
}

#[test]
fn a_large_page_from_500_kb_of_html() {
    let play = |bytes: u64, kind: &'static str, status: u16| {
        request(|r| {
            r.php(20.0);
            r.status = status;
            r.answer = Some((bytes, kind));
        })
        .analyze()
    };
    const HTML: &str = "text/html; charset=UTF-8";
    assert!(play(499_999, HTML, 200).findings.is_empty());
    let analysis = play(1_048_576, HTML, 200);
    let finding = only(&analysis);
    assert_eq!((finding.kind, &finding.place), (Kind::LargePage, &Place::WholePage));
    // The time that the browser needs isn't in the trace, so there is no cost in ms and nothing to gain.
    assert_eq!(
        (finding.cost_ms, finding.gain.as_str(), finding.alarm),
        (0.0, "", false)
    );
    assert!(
        finding.why.starts_with("The HTML is 1.05 MB before compression."),
        "{}",
        finding.why
    );
    assert!(
        finding.prompt.contains("Problem: Large page, 1.05 MB."),
        "{}",
        finding.prompt
    );
    assert!(finding.prompt.contains("\nSize: 1.05 MB of HTML"), "{}", finding.prompt);
    for kind in ["Text/HTML", "application/xhtml+xml"] {
        assert_eq!(only(&play(500_000, kind, 201)).kind, Kind::LargePage, "{kind}");
    }
    // A download, an answer that doesn't say what it is, and the page of an error.
    for (kind, status) in [
        ("application/pdf", 200),
        ("application/json", 200),
        ("", 200),
        (HTML, 404),
    ] {
        assert!(play(9_000_000, kind, status).findings.is_empty(), "{kind} {status}");
    }
    assert!(!kinds(&play(900_000, HTML, 500)).contains(&Kind::LargePage));
}

#[test]
fn the_size_of_an_answer_is_only_there_when_it_was_sent() {
    let play = |answer| {
        request(|r| {
            r.php(20.0);
            r.answer = answer;
        })
        .analyze()
    };
    let checked = |analysis: &Analysis| {
        let mut checks = analysis.checks.iter();
        let check = checks.find(|check| check.what == "Large pages");
        check.map(|check| (check.limit.clone(), check.this_request.clone()))
    };
    let page = play(Some((48_200, "text/html")));
    let expected = Answer {
        bytes: 48_200,
        html: true,
    };
    assert_eq!(page.totals.answer, Some(expected));
    assert_eq!(checked(&page), Some(("500 kB of HTML".into(), "48 kB".into())));
    let empty = play(Some((0, "text/html"))).totals.answer;
    assert_eq!(
        empty.map(|answer| answer.bytes),
        Some(0),
        "nothing isn't the same as not known"
    );
    assert_eq!(checked(&play(Some((48_200, "image/png")))), None);

    let older = play(None);
    assert_eq!((older.totals.answer, checked(&older)), (None, None));
    assert!(!serde_json::to_string(&older.totals).unwrap().contains("answer"));
}

#[test]
fn http_calls_from_200_ms_or_failed() {
    let play = |ms: f64, status: Option<u16>, error: Option<&str>| {
        request(|r| {
            let call = r.http("https://api.example/v1/prices?token=secret", ms, status);
            if let Some(error) = error {
                r.fail(call, error);
            }
        })
        .analyze()
    };
    assert!(play(199.99, Some(200), None).findings.is_empty());
    assert!(play(5.0, Some(399), None).findings.is_empty());
    let slow = play(200.0, Some(200), None);
    assert_eq!(
        (only(&slow).kind, only(&slow).subject.as_str()),
        (Kind::SlowHttpCall, "api.example")
    );
    let failed = play(5.0, Some(500), Some("Internal Server Error"));
    assert_eq!(only(&failed).kind, Kind::FailedHttpCall);
    assert!(only(&failed).alarm);
    assert!(only(&failed).why.contains("status 500"), "{}", only(&failed).why);
    assert!(!only(&failed).prompt.contains("secret"));
    assert_eq!(
        only(&play(5.0, None, Some("Connection refused"))).kind,
        Kind::FailedHttpCall
    );
}

#[test]
fn one_call_with_two_spans_is_one_call() {
    // Laravel's HTTP client and curl below it both record the call.
    let analysis = request(|r| {
        let start = r.now();
        r.php(1.0);
        let curl = r.http("http://web:9/refused", 5.0, None);
        r.fail(curl, "Could not connect to server (7)");
        let name = json!({ "key": "code.function.name", "value": { "stringValue": "curl_exec" } });
        r.edit(curl)["attributes"].as_array_mut().unwrap().push(name);
        r.php(1.0);
        let laravel = r.span(
            "GET",
            3,
            start,
            &[
                ("http.request.method", json!("GET")),
                ("url.full", json!("http://web/refused")),
            ],
        );
        r.fail(laravel, "Connection failed");
    })
    .analyze();
    let finding = only(&analysis);
    assert_eq!(finding.count, 1);
    assert!(close(finding.cost_ms, 7.0));
    assert!(finding.why.contains("Could not connect"), "{}", finding.why);
}

#[test]
fn an_exception_is_one_error_and_comes_first() {
    let analysis = request(|r| {
        r.query(AUTHOR, 400.0);
        let query = r.query("select * from `missing`", 1.0);
        r.fail(query, "Table 'missing' doesn't exist");
        let kernel = r.span("GET /yarn", 2, 0.0, &[]);
        r.fail(kernel, "");
        r.edit(kernel)["events"] = json!([{ "name": "exception", "timeUnixNano": common::nanoseconds(401.0), "attributes": common::attributes(&[
            ("exception.type", json!("QueryException")),
            ("exception.message", json!("SQLSTATE[42S02]: Table 'missing' doesn't exist (SQL: …)")),
            ("exception.stacktrace", json!("QueryException: SQLSTATE\n\tat App.Repo.find(Repo.php:12)\n\tat {main}(index.php:3)")),
        ]) }]);
        r.status = 500;
    })
    .analyze();
    assert_eq!(kinds(&analysis), [Kind::Error, Kind::SlowQuery]);
    let error = &analysis.findings[0];
    assert_eq!(
        error.place,
        Place::Code {
            location: "Repo.php:12".into()
        }
    );
    assert!(error.alarm && error.gain.is_empty());
    assert!(error.prompt.starts_with("Fix an error"), "{}", error.prompt);
}

#[test]
fn a_failed_query_or_page_is_an_error() {
    let failed = request(|r| {
        let query = r.query("select * from `missing`", 1.0);
        r.fail(query, "Table 'missing' doesn't exist");
    })
    .analyze();
    let Evidence::Error(evidence) = &only(&failed).evidence else {
        panic!()
    };
    assert_eq!(evidence.sql.as_deref(), Some("select * from `missing`"));

    let page = |status: u16| request(|r| (r.php(5.0), r.status = status).1).analyze();
    assert!(page(404).findings.is_empty());
    let broken = page(500);
    assert_eq!(only(&broken).subject, "The page answers with status 500");
    // It must not speak of an exception that isn't there.
    assert!(only(&broken).fixes[0].contains("log of the site"));

    let image = request(|r| {
        r.php(5.0);
        (r.path, r.status) = ("/actions/assets/generate-transform".into(), 500);
    });
    let image = image.analyze();
    assert_eq!(
        only(&image).why,
        "Craft couldn’t make this image. It answers with status 500."
    );
    assert!(only(&image).fixes[0].contains("original image is missing here"));
}

#[test]
fn what_goes_wrong_in_a_called_site_belongs_to_the_call() {
    let mut r = request(|r| _ = r.http("https://api.example/x", 20.0, Some(500)));
    let mut inner = r.edit(0).clone();
    (inner["parentSpanId"], inner["spanId"]) = (inner["spanId"].clone(), json!("00000000000000aa"));
    (inner["kind"], inner["name"], inner["status"]) = (json!(2), json!("GET /x"), json!({ "code": 2 }));
    let mut spans = r.spans();
    spans.push(inner);
    let trace = flatline_core::Trace::from_json(&common::answer(&spans)).unwrap();
    let analysis = flatline_core::Analysis::new(&trace, &common::site(flatline_core::Framework::Laravel));
    assert_eq!(kinds(&analysis), [Kind::FailedHttpCall]);
}

#[test]
fn unexplained_time_from_100_ms_without_a_span() {
    let play = |ms: f64| {
        request(|r| {
            r.query("select * from `carts` where `id` = ?", 1.0);
            r.php(ms);
            r.http("https://api.example/x", 5.0, Some(200));
        })
        .analyze()
    };
    assert!(play(99.99).findings.is_empty());
    let analysis = play(100.0);
    let finding = only(&analysis);
    assert_eq!(finding.kind, Kind::UnexplainedPhpTime);
    assert_eq!(finding.place.to_string(), "after the query on carts");
    assert_eq!(
        finding.evidence,
        Evidence::Gap {
            before: "the query on carts".into(),
            after: "the call to api.example".into()
        }
    );
    assert_eq!(analysis.heartbeat.gaps, finding.ranges);
}

#[test]
fn development_work_is_marked_and_comes_last() {
    let analysis = request(|r| {
        for _ in 0..12 {
            r.query(
                "select column_name from information_schema.columns where table_name = ?",
                30.0,
            );
        }
        let vite = r.http("http://localhost:5173/@vite/client", 1.0, None);
        r.fail(vite, "Connection refused");
        r.query(AUTHOR, 55.0);
    })
    .analyze();
    assert_eq!(
        kinds(&analysis),
        [Kind::SlowQuery, Kind::SchemaLookups, Kind::FailedHttpCall]
    );
    let dev: Vec<bool> = analysis.findings.iter().map(|finding| finding.dev).collect();
    assert_eq!(dev, [false, true, true]);
    assert!(
        analysis.findings[1..]
            .iter()
            .all(|finding| !finding.alarm && finding.max_gain_ms == 0.0)
    );
    assert_eq!(analysis.heartbeat.starts.iter().sum::<u32>(), 1);
    assert_eq!(analysis.heartbeat.dev_starts.iter().sum::<u32>(), 13);
    let whole = analysis.heartbeat_in(Range {
        start_ms: 0.0,
        end_ms: analysis.totals.duration_ms,
    });
    assert_eq!(whole, analysis.heartbeat);
}

#[test]
fn the_heartbeat_of_a_part_is_as_fine_as_that_of_the_whole() {
    let analysis = request(|r| {
        for _ in 0..40 {
            r.query(AUTHOR, 1.0);
            r.php(9.0);
        }
    })
    .analyze();
    let places = |start_ms: f64, end_ms: f64| -> Vec<usize> {
        let beat = analysis.heartbeat_in(Range { start_ms, end_ms });
        (0..beat.starts.len()).filter(|i| beat.starts[*i] > 0).collect()
    };
    assert_eq!(places(0.0, analysis.totals.duration_ms).len(), 40);
    assert_eq!(places(95.0, 135.0), [125, 375, 625, 875]);
}

#[test]
fn alarm_needs_both_15_percent_and_100_ms() {
    let alarm = |query: f64, rest: f64| {
        let analysis = request(|r| {
            r.query(AUTHOR, query);
            for _ in 0..(rest / 40.0) as usize {
                r.php(39.0);
                r.query(&format!("select * from `t{}` where `id` = ?", r.now()), 1.0);
            }
        })
        .analyze();
        analysis.findings[0].alarm
    };
    assert!(alarm(100.0, 0.0));
    assert!(!alarm(99.0, 0.0));
    assert!(alarm(150.0, 840.0));
    assert!(!alarm(150.0, 880.0));
}

#[test]
fn layers_count_each_moment_once_and_add_up() {
    let analysis = request(|r| {
        r.php(10.0);
        r.template("page.twig", |r| {
            r.php(20.0);
            r.query(AUTHOR, 30.0);
            r.lookups("a.txt", 3, 5.0);
            r.template("part.twig", |r| {
                r.php(7.0);
                r.http("https://api.example/x", 20.0, Some(200));
            });
        });
        r.lookups("b.txt", 1, 3.0);
        r.php(5.0);
    })
    .analyze();
    let ms: Vec<f64> = analysis.layers.iter().map(|row| row.time.unwrap().ms).collect();
    let expected = [30.0, 27.0, 8.0, 20.0, 15.0];
    assert!(ms.iter().zip(expected).all(|(a, b)| close(*a, b)), "{ms:?}");
    let percent: Vec<u32> = analysis.layers.iter().map(|row| row.time.unwrap().percent).collect();
    assert_eq!(percent, [30, 27, 8, 20, 15]);
    assert!(close(analysis.totals.without_http_ms, 80.0));
}

#[test]
fn percentages_always_add_up_to_100() {
    for third in [1.0, 1.01, 2.7] {
        let analysis = request(|r| {
            r.query(AUTHOR, 1.0);
            r.http("https://api.example/x", 1.0, Some(200));
            r.php(third);
        })
        .analyze();
        assert_eq!(
            analysis
                .layers
                .iter()
                .filter_map(|row| row.time)
                .map(|time| time.percent)
                .sum::<u32>(),
            100
        );
    }
}

#[test]
fn not_measured_is_not_zero() {
    let play = |insights: bool| {
        let mut r = request(|r| {
            r.insights = insights;
            r.php(150.0);
            r.query(AUTHOR, 5.0);
        });
        r.insights = insights;
        r.analyze()
    };
    let without = play(false);
    assert!(without.totals.templates.is_none() && without.totals.files.is_none());
    let unknown: Vec<Layer> = without
        .layers
        .iter()
        .filter(|row| row.time.is_none())
        .map(|row| row.layer)
        .collect();
    assert_eq!(unknown, [Layer::Templates, Layer::Files]);
    assert!(
        without
            .checks
            .iter()
            .filter(|check| check.this_request == "not measured")
            .count()
            == 3
    );
    assert_eq!(
        without.findings[0].fixes,
        ["Measure templates first: ddev apm insights on"]
    );

    let with = play(true);
    assert_eq!(with.totals.templates.as_ref().unwrap().renders, 0);
    assert_eq!(with.totals.files.as_ref().unwrap().lookups, 0);
    assert_eq!(with.layers.iter().filter(|row| row.time.is_none()).count(), 0);
}

#[test]
fn templates_that_could_not_be_measured_are_reported() {
    let mut r = request(|r| r.template("page.twig", |r| r.php(5.0)));
    r.unmeasured = 3;
    assert_eq!(r.analyze().totals.templates.unwrap().unmeasured, 3);
}

#[test]
fn findings_of_a_template_in_a_loop_form_a_group() {
    let play = |renders: usize| {
        request(|r| {
            r.query(AUTHOR, 60.0);
            for _ in 0..renders {
                r.template("card.twig", |r| {
                    r.query("select * from `images` where `id` = ?", 2.0);
                    r.php(8.0);
                    r.lookups("a.txt", 12, 0.5);
                });
            }
        })
        .analyze()
    };
    let analysis = play(10);
    // The plain list is ranked by cost; the group puts the queries first.
    assert_eq!(
        kinds(&analysis),
        [
            Kind::SlowTemplate,
            Kind::SlowQuery,
            Kind::NPlusOne,
            Kind::ManyFileLookups
        ]
    );
    let [group] = analysis.groups.as_slice() else {
        panic!("{:?}", analysis.groups)
    };
    assert_eq!(
        (group.template.as_str(), group.renders, group.findings.as_slice()),
        ("card.twig", 10, &[2, 0, 3][..])
    );
    assert!(close(group.cost_ms, 105.0));
    let list: Vec<&str> = analysis
        .list()
        .iter()
        .map(|item| match item {
            ListItem::Group(group) => group.template.as_str(),
            ListItem::Finding(finding) => finding.kind.label(),
        })
        .collect();
    assert_eq!(
        list,
        [
            "card.twig",
            "N+1 query",
            "Slow template",
            "Many file lookups",
            "Slow query"
        ]
    );
    assert!(play(9).groups.is_empty());
}

#[test]
fn repeats_fold_into_one_row() {
    let analysis = request(|r| {
        r.template("list.twig", |r| {
            for _ in 0..30 {
                r.template("card.twig", |r| {
                    r.prepared(AUTHOR, 0.1, 0.2, 0.1);
                    r.php(0.5);
                });
            }
        });
    })
    .analyze();
    let tree = &analysis.tree;
    let row = |parents: &[u32]| {
        let rows = tree.fold(parents);
        assert_eq!(rows.len(), 1);
        rows.into_iter().next().unwrap()
    };
    let list = row(&tree.tops());
    let cards = row(&list.spans);
    let query = row(&cards.spans);
    assert_eq!((list.count, cards.count, query.count), (1, 30, 30));
    assert_eq!(tree.works[query.work as usize].label, "SELECT authors");
    assert!(close(cards.ms, 27.0) && close(cards.own_ms, 15.0) && close(query.ms, 12.0));
    assert_eq!(analysis.findings[0].spans.len(), 30);
}

#[test]
fn waiting_for_one_query_or_call_is_marked() {
    let waits = |ms: f64| {
        request(|r| (r.php(5.0), r.query(AUTHOR, ms)).0)
            .analyze()
            .heartbeat
            .waits
    };
    assert!(waits(49.99).is_empty());
    assert_eq!(waits(50.0).len(), 1);
    assert!(close(waits(50.0)[0].start_ms, 5.0));
}

#[test]
fn a_large_trace_has_the_expected_figures() {
    let analysis = large(5000).analyze();
    assert!(analysis.totals.spans > 4900);
    let finding = analysis
        .findings
        .iter()
        .find(|finding| finding.subject == "queue")
        .unwrap();
    assert_eq!(finding.kind, Kind::NPlusOne);
    assert_eq!(queries(finding).statements[0].count, analysis.totals.queries / 2);
}

#[test]
fn all_schema_lookups_are_one_finding() {
    let analysis = request(|r| {
        for table in ["info", "sites", "entries"] {
            r.query(&format!("SHOW FULL COLUMNS FROM `{table}`"), 60.0);
        }
        for _ in 0..12 {
            r.query("select * from information_schema.columns where table_name = ?", 1.0);
        }
    })
    .analyze();
    let finding = only(&analysis);
    assert_eq!(
        (finding.kind, finding.count, finding.dev),
        (Kind::SchemaLookups, 15, true)
    );
    assert!(close(finding.cost_ms, 192.0) && !finding.alarm);
    assert_eq!(
        finding.fixes,
        ["Nothing to fix. With dev mode off they come from the cache."]
    );
}

// ---------------------------------------------------------------- the same time isn't claimed twice

fn of(analysis: &flatline_core::Analysis, kind: Kind) -> Vec<&Finding> {
    analysis
        .findings
        .iter()
        .filter(|finding| finding.kind == kind)
        .collect()
}

/// A span with its own times, beside what the request plays.
fn beside(r: &mut common::Request, span: usize, start: f64, end: f64) {
    r.edit(span)["startTimeUnixNano"] = json!(common::nanoseconds(start));
    r.edit(span)["endTimeUnixNano"] = json!(common::nanoseconds(end));
}

#[test]
fn of_two_calls_at_the_same_time_fixing_one_saves_little() {
    let mut r = request(|r| {
        r.http("https://one.example/a", 0.0, Some(200));
        r.http("https://two.example/b", 0.0, Some(200));
        r.php(320.0);
    });
    beside(&mut r, 0, 5.0, 305.0);
    beside(&mut r, 1, 10.0, 260.0);
    let analysis = r.analyze();
    let calls = of(&analysis, Kind::SlowHttpCall);
    assert!(close(calls[0].cost_ms, 300.0) && close(calls[1].cost_ms, 250.0));
    assert!(close(calls[0].max_gain_ms, 50.0), "what the other doesn't cover");
    assert_eq!(calls[1].max_gain_ms, 0.0);
    assert!(
        calls[0]
            .gain
            .starts_with("Other work runs at the same time, so a fix saves at most 50 ms")
    );
    assert!(calls[1].gain.ends_with("saves almost nothing."), "{}", calls[1].gain);
    assert!(!calls[0].why.contains("nothing else"), "{}", calls[0].why);
    assert_eq!(analysis.heartbeat.waits.len(), 1);
}

#[test]
fn calls_to_one_address_at_the_same_time_are_all_counted() {
    let mut r = request(|r| {
        for _ in 0..2 {
            let call = r.http("https://one.example/a", 0.0, Some(200));
            let name = json!({ "key": "code.function.name", "value": { "stringValue": "curl_exec" } });
            r.edit(call)["attributes"].as_array_mut().unwrap().push(name);
        }
        r.php(320.0);
    });
    beside(&mut r, 0, 5.0, 305.0);
    beside(&mut r, 1, 10.0, 260.0);
    let analysis = r.analyze();
    assert_eq!(only(&analysis).count, 2);
    assert!(close(only(&analysis).cost_ms, 300.0) && close(only(&analysis).max_gain_ms, 300.0));
}

/// A page that calls another traced site, which renders and has a loop of queries.
fn page_that_calls_a_site() -> common::Request {
    let mut r = request(|r| {
        r.template("page.twig", |r| {
            r.http("https://api.example/x", 450.0, Some(200));
        });
        for _ in 0..12 {
            r.query("select * from `books` where `id` = ?", 0.0);
        }
        r.template("theirs.twig", |r| r.php(0.0));
        r.php(50.0);
    });
    let call = r.edit(1)["spanId"].clone();
    for i in 2..15 {
        let start = 5.0 + i as f64 * 30.0;
        beside(&mut r, i, start, start + 25.0);
        r.edit(i)["parentSpanId"] = call.clone();
    }
    r
}

#[test]
fn queries_of_a_called_site_are_not_those_of_the_page() {
    let analysis = page_that_calls_a_site().analyze_as(flatline_core::Framework::Laravel);
    let call = of(&analysis, Kind::SlowHttpCall)[0];
    assert!(
        close(call.max_gain_ms, 450.0),
        "the work of the called site goes away with the call: {}",
        call.max_gain_ms
    );
    let query = of(&analysis, Kind::NPlusOne)[0];
    assert!(queries(query).in_called_site);
    assert!(
        query
            .why
            .starts_with("A site that the page calls runs this query 12 times"),
        "{}",
        query.why
    );
    assert_eq!(query.fixes[0], "Fix it in the site that this page calls.");
    assert!(!query.fixes.concat().contains("with([") && query.max_gain_ms <= 450.0 && query.max_gain_ms > 300.0);
    let page = analysis.totals.templates.as_ref().unwrap();
    assert_eq!(page.renders, 2, "as the page itself counted");
    // Both are in one template, but together they are no more than the call.
    assert!(close(call.cost_ms, 450.0));
    assert!(analysis.groups.iter().all(|group| group.cost_ms <= 450.001));
}

/// Runs the same statement in the page and in a site that it calls.
fn here_and_there(sql: &str, here: usize, there: usize) -> flatline_core::Analysis {
    let mut r = request(|r| {
        r.http("https://loom.test/api", 150.0, Some(200));
        for _ in 0..there {
            r.query(sql, 0.0);
        }
        r.php(5.0);
        for _ in 0..here {
            r.query(sql, 2.0);
            r.php(1.0);
        }
    });
    let call = r.edit(0)["spanId"].clone();
    for i in 0..there {
        beside(&mut r, 1 + i, 1.0 + i as f64 * 5.0, 3.0 + i as f64 * 5.0);
        r.edit(1 + i)["parentSpanId"] = call.clone();
    }
    r.analyze_as(flatline_core::Framework::Laravel)
}

#[test]
fn a_page_cannot_reuse_the_answer_of_another_request() {
    let sql = "select * from `sites` where `enabled` = 1";
    assert!(here_and_there(sql, 1, 1).findings.is_empty());
    assert!(!queries(only(&here_and_there(sql, 2, 1))).in_called_site);
    assert!(queries(only(&here_and_there(sql, 1, 2))).in_called_site);
    let both = here_and_there(sql, 3, 2);
    let mut counts: Vec<(bool, usize)> = both
        .findings
        .iter()
        .map(|f| (queries(f).in_called_site, f.count))
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [(false, 3), (true, 2)]);
    assert_ne!(both.findings[0].id, both.findings[1].id);
}

#[test]
fn a_loop_here_and_in_a_called_site_says_so() {
    let analysis = here_and_there(AUTHOR, 12, 14);
    let finding = only(&analysis);
    assert_eq!(
        (
            finding.count,
            queries(finding).runs_in_called_site,
            queries(finding).in_called_site
        ),
        (26, 14, false)
    );
    assert_eq!(
        finding.why,
        "12 of these 26 queries run in the page itself, and 14 in a site that it calls."
    );
    assert!(!finding.fixes.concat().contains("with(["), "{:?}", finding.fixes);
}

#[test]
fn a_loop_during_a_call_says_why_it_saves_nothing() {
    let mut r = request(|r| {
        r.http("https://api.example/x", 0.0, Some(200));
        for _ in 0..12 {
            r.query(AUTHOR, 10.0);
            r.php(5.0);
        }
    });
    beside(&mut r, 0, 0.0, 180.0);
    let analysis = r.analyze();
    assert!(close(only(&analysis).cost_ms, 120.0) && only(&analysis).max_gain_ms == 0.0);
    assert_eq!(
        only(&analysis).gain,
        "Other work runs at the same time, so fixing only this saves almost nothing."
    );
}

#[test]
fn templates_of_a_called_site_are_not_those_of_the_page() {
    let mut r = page_that_calls_a_site();
    // Only the spans know the name, and the summary of the page doesn't.
    r.forget("theirs.twig");
    let own = common::attributes(&[
        ("template.name", json!("theirs.twig")),
        ("template.engine", json!("twig")),
        ("template.kind", json!("render")),
        ("template.self_ms", json!(300.0)),
    ]);
    r.edit(14)["attributes"] = own;
    assert!(of(&r.analyze(), Kind::SlowTemplate).is_empty());
}

#[test]
fn a_group_counts_calls_at_the_same_time_once() {
    let mut r = request(|r| {
        for _ in 0..12 {
            r.template("card.twig", |r| {
                r.http("https://one.example/a", 0.0, Some(500));
                r.http("https://two.example/b", 0.0, Some(500));
                r.php(10.0);
            });
        }
    });
    for i in 0..12 {
        for call in [3 * i + 1, 3 * i + 2] {
            beside(&mut r, call, i as f64 * 10.0, i as f64 * 10.0 + 9.0);
        }
    }
    let analysis = r.analyze();
    assert_eq!(of(&analysis, Kind::FailedHttpCall).len(), 2);
    assert!(
        close(analysis.groups[0].cost_ms, 108.0),
        "{}",
        analysis.groups[0].cost_ms
    );
}

#[test]
fn a_gap_says_that_lookups_can_be_in_it() {
    let analysis = request(|r| {
        r.query(AUTHOR, 1.0);
        r.lookups("a.txt", 300, 250.0);
        r.php(139.0);
        r.query("select * from `b` where `id` = ?", 1.0);
    })
    .analyze();
    let gap = of(&analysis, Kind::UnexplainedPhpTime)[0];
    assert!(close(gap.cost_ms, 389.0));
    assert!(
        gap.why
            .ends_with("Up to 250 ms of it can be file lookups outside templates."),
        "{}",
        gap.why
    );
    assert!(!gap.why.contains("nothing was measured"));
}

#[test]
fn a_query_that_ends_after_the_request_counts_as_far_as_the_request_goes() {
    let mut r = request(|r| {
        r.query(AUTHOR, 100.0);
        r.php(100.0);
    });
    beside(&mut r, 0, 50.0, 950.0);
    let analysis = r.analyze();
    let finding = only(&analysis);
    assert!(close(finding.cost_ms, 150.0) && close(finding.share, 0.75) && close(finding.max_gain_ms, 150.0));
    assert!(close(finding.ranges[0].end_ms, 200.0));
}

#[test]
fn a_loop_does_not_count_the_other_work_in_it() {
    let analysis = request(|r| {
        for i in 0..12 {
            r.query(AUTHOR, 1.0);
            r.php(1.0);
            if i % 4 == 0 {
                r.http("https://api.example/x", 1.0, Some(200));
                r.query("select * from `x` where `id` = ?", 1.0);
            }
        }
    })
    .analyze();
    let finding = only(&analysis);
    assert!(
        close(queries(finding).loop_ms.unwrap(), 29.0),
        "{:?}",
        queries(finding).loop_ms
    );
    assert!(close(finding.max_gain_ms, 23.0), "{}", finding.max_gain_ms);
}

#[test]
fn a_duplicate_saves_all_but_the_quickest_run() {
    let analysis = request(|r| {
        r.query("select count(*) from `p`", 1.0);
        r.php(5.0);
        r.query("select count(*) from `p`", 99.0);
    })
    .analyze();
    assert!(close(only(&analysis).max_gain_ms, 99.0));
}

// ---------------------------------------------------------------- loops

#[test]
fn a_burst_halfway_a_spread_statement_is_another_loop() {
    let mut r = request(|r| {
        for _ in 0..10 {
            r.query(AUTHOR, 1.0);
        }
        for _ in 0..10 {
            r.query("select * from `tags` where `id` = ?", 1.0);
        }
        r.php(1980.0);
    });
    for i in 0..10 {
        beside(&mut r, i, i as f64 * 200.0, i as f64 * 200.0 + 1.0);
        beside(&mut r, 10 + i, 950.0 + i as f64 * 1.5, 951.0 + i as f64 * 1.5);
    }
    let analysis = r.analyze();
    let loops: Vec<&Finding> = analysis
        .findings
        .iter()
        .filter(|f| f.subject == "authors" || f.subject == "tags")
        .collect();
    assert_eq!(loops.len(), 2, "{:?}", kinds(&analysis));
    let tags = loops.iter().find(|finding| finding.subject == "tags").unwrap();
    assert!(tags.max_gain_ms < 15.0);
}

#[test]
fn loops_one_after_another_are_not_one() {
    let loops = |second: usize| {
        let analysis = request(|r| {
            for _ in 0..12 {
                r.query(AUTHOR, 1.0);
            }
            for _ in 0..second {
                r.query("select * from `tags` where `id` = ?", 1.0);
            }
        })
        .analyze();
        analysis.findings.len()
    };
    assert_eq!(loops(12), 2);
    assert_eq!(loops(24), 2, "also when one runs twice as often");
}

#[test]
fn a_statement_in_two_loops_belongs_to_neither() {
    let analysis = request(|r| {
        for table in ["images", "tags"] {
            for _ in 0..12 {
                r.query(AUTHOR, 1.0);
                r.php(2.0);
                r.query(&format!("select * from `{table}` where `id` = ?"), 1.0);
                r.php(2.0);
            }
        }
    })
    .analyze();
    let mut found: Vec<(&str, usize)> = analysis
        .findings
        .iter()
        .map(|f| (f.subject.as_str(), f.count))
        .collect();
    found.sort_unstable();
    assert_eq!(found, [("authors", 24), ("images", 12), ("tags", 12)]);
    for finding in &analysis.findings {
        assert!(!finding.why.contains("rounds"), "{}", finding.why);
    }
}

#[test]
fn the_order_within_a_round_does_not_matter() {
    for order in [[0, 0, 1, 2], [2, 1, 0, 0], [0, 1, 0, 2], [1, 0, 0, 2]] {
        let analysis = request(|r| {
            for _ in 0..12 {
                for statement in order {
                    r.query(&format!("select * from `t{statement}` where `id` = ?"), 1.0);
                }
            }
        })
        .analyze();
        let finding = only(&analysis);
        assert_eq!((finding.count, queries(finding).rounds), (48, 12), "{order:?}");
        assert!(
            finding
                .why
                .starts_with("The page runs 48 queries in 12 rounds of a loop, about 4 per round."),
            "{}",
            finding.why
        );
    }
}

#[test]
fn a_statement_can_skip_a_round_or_run_a_few_times_in_it() {
    let play = |skipped: usize, inner: usize| {
        request(|r| {
            for i in 0..12 {
                r.query(AUTHOR, 1.0);
                if i >= skipped {
                    for _ in 0..inner {
                        r.query("select * from `tags` where `id` = ?", 1.0);
                    }
                }
            }
        })
        .analyze()
    };
    let analysis = play(2, 1);
    assert_eq!((only(&analysis).count, queries(only(&analysis)).rounds), (22, 12));
    assert!(
        only(&analysis)
            .why
            .starts_with("The page runs 22 queries in 12 rounds of a loop, about 2 per round.")
    );
    assert_eq!(play(3, 1).findings.len(), 1, "nine runs are no loop of their own");
    assert_eq!(only(&play(0, 5)).count, 72);
    assert_eq!(play(0, 6).findings.len(), 2);
    // Not a whole number of times per round.
    let analysis = request(|r| {
        for i in 0..12 {
            r.query(AUTHOR, 1.0);
            for _ in 0..1 + i % 2 {
                r.query("select * from `tags` where `id` = ?", 1.0);
            }
        }
    })
    .analyze();
    assert_eq!(analysis.findings.len(), 2);
}

#[test]
fn queries_that_overlap_are_no_loop() {
    let mut r = request(|r| {
        for _ in 0..12 {
            r.query(AUTHOR, 1.0);
        }
        r.php(8.0);
    });
    for i in 0..12 {
        beside(&mut r, i, i as f64, i as f64 + 5.0);
    }
    assert!(r.analyze().findings.is_empty());
}

// ---------------------------------------------------------------- where

#[test]
fn mostly_is_from_80_percent() {
    let place = |counts: &[(&str, usize)]| {
        let queries = request(|r| {
            for (name, count) in counts {
                for _ in 0..*count {
                    if name.is_empty() {
                        r.query(AUTHOR, 1.0);
                    } else {
                        r.template(name, |r| _ = r.query(AUTHOR, 1.0));
                    }
                }
            }
        });
        let files = request(|r| {
            for (name, count) in counts {
                if name.is_empty() {
                    r.lookups("x", *count, 1.0);
                } else {
                    r.template(name, |r| r.lookups("x", *count, 1.0));
                }
            }
        });
        let (queries, files) = (queries.analyze(), files.analyze());
        assert_eq!(queries.findings[0].place, files.findings[0].place, "{counts:?}");
        if let Place::Template { others, mostly, .. } = &files.findings[0].place {
            assert!(*others == 0 || !mostly, "{counts:?}");
        }
        files.findings[0].place.to_string()
    };
    assert_eq!(place(&[("a", 10)]), "a");
    assert_eq!(place(&[("a", 8), ("b", 2)]), "mostly a");
    assert_eq!(place(&[("a", 8), ("", 2)]), "mostly a");
    assert_eq!(place(&[("a", 7), ("b", 3)]), "a and 1 more");
    assert_eq!(place(&[("a", 5), ("", 5)]), "a and 1 more");
    assert_eq!(place(&[("", 4), ("x", 3), ("y", 3)]), "x and 2 more");
    assert_eq!(place(&[("", 8), ("x", 2)]), "outside templates");
    let many: Vec<String> = (0..40).map(|i| format!("part{i}")).collect();
    let many: Vec<(&str, usize)> = many.iter().map(|name| (name.as_str(), 6)).collect();
    assert_eq!(place(&many), "part0 and 39 more");
}

#[test]
fn a_group_needs_80_percent_of_a_finding() {
    let play = |elsewhere: usize| {
        request(|r| {
            for _ in 0..12 {
                r.template("card.twig", |r| {
                    r.lookups("a.txt", 20, 1.0);
                    r.php(6.0);
                });
            }
            // As many lookups as in the group is little, but they take long.
            r.template("other.twig", |r| r.lookups("b.txt", 1, elsewhere as f64));
        })
        .analyze()
    };
    assert_eq!(play(3).groups.len(), 1);
    assert_eq!(play(3).groups[0].findings.len(), 2);
    assert!(close(play(3).groups[0].cost_ms, 84.0), "only the part in the template");
    assert!(play(4).groups.is_empty(), "75% of the time");
}

#[test]
fn the_rows_of_a_group_add_up_to_its_total() {
    let analysis = request(|r| {
        for _ in 0..12 {
            r.template("card.twig", |r| {
                r.query("select * from `images` where `id` = ?", 2.0);
                r.lookups("a.txt", 20, 1.0);
                r.php(6.0);
            });
        }
        r.template("other.twig", |r| r.lookups("b.txt", 7, 2.0));
        r.query("select * from `images` where `id` = ?", 1.5);
    })
    .analyze();
    let group = &analysis.groups[0];
    let rows = || group.findings.iter().map(|i| &analysis.findings[*i]);
    assert!(close(rows().map(|row| row.cost_in_place_ms).sum(), group.cost_ms));
    let counts: Vec<(Kind, usize, usize)> = rows().map(|row| (row.kind, row.count, row.count_in_place)).collect();
    assert_eq!(
        counts,
        [
            (Kind::NPlusOne, 13, 12),
            (Kind::SlowTemplate, 12, 12),
            (Kind::ManyFileLookups, 247, 240)
        ]
    );
}

#[test]
fn lookups_in_several_templates_mark_all_of_them() {
    let analysis = request(|r| {
        for name in ["a.twig", "b.twig", "c.twig"] {
            r.template(name, |r| r.lookups(name, 80, 5.0));
            r.php(30.0);
        }
        r.template("none.twig", |r| r.php(5.0));
    })
    .analyze();
    let finding = only(&analysis);
    assert_eq!((finding.spans.len(), finding.ranges.len()), (3, 1));
    assert!(
        close(finding.ranges[0].start_ms, 0.0) && close(finding.ranges[0].end_ms, 75.0),
        "{:?}",
        finding.ranges
    );
}

#[test]
fn renders_that_share_a_span_are_not_one_slow_render() {
    let mut r = request(|r| {
        for _ in 0..30 {
            r.template("card.twig", |r| r.php(5.0));
        }
    });
    // The add-on gives the 25th and later ones a span together.
    let shared = common::attributes(&[
        ("template.name", json!("card.twig")),
        ("template.engine", json!("twig")),
        ("template.kind", json!("render")),
        ("template.self_ms", json!(60.0)),
        ("template.calls", json!(12)),
    ]);
    r.edit(29)["attributes"] = shared;
    assert_eq!(only(&r.analyze()).kind, Kind::TemplateRenderedOften);
}

#[test]
fn each_finding_has_its_own_id_and_keeps_it() {
    let play = || {
        request(|r| {
            for _ in 0..3 {
                r.query(AUTHOR, 1.0);
                r.php(150.0);
            }
        })
        .analyze()
    };
    let analysis = play();
    let ids: std::collections::HashSet<&str> = analysis.findings.iter().map(|finding| finding.id.as_str()).collect();
    assert_eq!((analysis.findings.len(), ids.len()), (3, 3));
    assert!(
        play()
            .findings
            .iter()
            .zip(&analysis.findings)
            .all(|(a, b)| a.id == b.id)
    );
    let result = flatline_core::compare(&analysis, &play());
    assert!(result.changes.iter().all(|change| change.pinned == change.current));
    // Another place is another problem.
    let other = request(|r| {
        r.php(150.0);
        r.query(AUTHOR, 1.0);
    })
    .analyze();
    assert!(!ids.contains(only(&other).id.as_str()));
}

#[test]
fn a_finding_marks_when_it_happened() {
    let analysis = request(|r| {
        r.php(10.0);
        for _ in 0..20 {
            r.template("card.twig", |r| r.php(2.0));
        }
    })
    .analyze();
    let [range] = only(&analysis).ranges.as_slice() else {
        panic!()
    };
    assert!(close(range.start_ms, 10.0) && close(range.end_ms, 50.0));
}

// ---------------------------------------------------------------- templates and errors

#[test]
fn one_slow_render_among_many_quick_ones_is_a_slow_template() {
    let play = |slow: f64| {
        request(|r| {
            for i in 0..20 {
                r.template("card.twig", |r| {
                    r.query(AUTHOR, if i == 7 { 40.0 } else { 0.1 });
                    r.lookups("a.txt", 1, 1.0);
                    r.php(if i == 7 { slow } else { 1.0 });
                });
            }
        })
        .analyze()
    };
    assert_eq!(
        of(&play(49.0), Kind::TemplateRenderedOften).len(),
        1,
        "without its query and lookups"
    );
    let analysis = play(600.0);
    let finding = of(&analysis, Kind::SlowTemplate)[0];
    let Evidence::Template(evidence) = &finding.evidence else {
        panic!()
    };
    assert!(close(evidence.slowest_ms, 600.0));
    assert!(
        finding
            .why
            .ends_with("That is in 20 renders, of which the slowest takes 600 ms."),
        "{}",
        finding.why
    );
}

#[test]
fn own_time_in_the_tree_leaves_out_what_is_inside() {
    let analysis = request(|r| {
        r.template("page.twig", |r| {
            r.php(5.0);
            r.query(AUTHOR, 30.0);
            r.http("https://api.example/x", 10.0, Some(200));
            r.lookups("a.txt", 1, 2.0);
        });
    })
    .analyze();
    let page = &analysis.tree.spans[1];
    assert!(close(page.own_ms, 5.0) && close(page.files_ms, 2.0), "{page:?}");
}

#[test]
fn the_largest_remainders_are_rounded_up() {
    let analysis = request(|r| {
        r.query(AUTHOR, 33.8);
        r.http("https://api.example/x", 33.7, Some(200));
        r.php(32.5);
    })
    .analyze();
    let percent: Vec<u32> = analysis
        .layers
        .iter()
        .filter_map(|row| row.time)
        .map(|time| time.percent)
        .collect();
    assert_eq!(percent, [34, 0, 0, 34, 32]);
}

#[test]
fn a_call_knows_the_status_that_only_curl_saw() {
    let mut r = request(|r| {
        r.http("https://api.example/x", 10.0, None);
        r.http("https://api.example/x", 0.0, Some(503));
    });
    let name = json!({ "key": "code.function.name", "value": { "stringValue": "curl_exec" } });
    r.edit(1)["attributes"].as_array_mut().unwrap().push(name);
    beside(&mut r, 1, 1.0, 9.0);
    let analysis = r.analyze();
    let Evidence::Http(call) = &only(&analysis).evidence else {
        panic!()
    };
    assert_eq!((only(&analysis).count, call.status), (1, Some(503)));
}

fn exception(r: &mut common::Request, span: usize, message: &str) {
    r.edit(span)["events"] = json!([{ "name": "exception", "timeUnixNano": common::nanoseconds(1.0), "attributes": common::attributes(&[
        ("exception.type", json!("RuntimeException")),
        ("exception.message", json!(message)),
        ("exception.stacktrace", json!("RuntimeException: x\n\tat App.Foo.bar(Foo.php:12)")),
    ]) }]);
}

#[test]
fn an_exception_on_a_page_that_answers_is_no_failed_request() {
    let play = |status: u16| {
        let mut r = request(|r| {
            r.php(5.0);
            r.span("App.Foo.bar", 1, 0.0, &[]);
        });
        exception(&mut r, 0, "cache miss");
        r.status = status;
        only(&r.analyze()).why.clone()
    };
    assert_eq!(
        play(200),
        "An exception is recorded at Foo.php:12. The page still answers with status 200."
    );
    assert_eq!(play(500), "The request fails at Foo.php:12.");
}

#[test]
fn the_same_failure_twelve_times_is_one_error_with_its_count() {
    let play = |message: &str, wrapped: bool| {
        let mut r = request(|r| {
            for _ in 0..12 {
                let query = r.query("update `stock` set `a` = ?", 1.0);
                r.fail(query, message);
                r.php(1.0);
            }
            r.span("GET /yarn", 2, 0.0, &[]);
        });
        if wrapped {
            exception(&mut r, 12, &format!("SQLSTATE: {message} (SQL: update)"));
        }
        r.analyze()
    };
    for wrapped in [false, true] {
        let analysis = play("Deadlock found when trying to get lock", wrapped);
        let error = of(&analysis, Kind::Error)[0];
        assert_eq!((of(&analysis, Kind::Error).len(), error.count), (1, 12), "{wrapped}");
        assert!(
            error.fixes[0].starts_with("Another transaction held the same rows."),
            "{}",
            error.fixes[0]
        );
        assert!(error.why.contains("fails 12 times"), "{}", error.why);
    }
    let fix = |message: &str| of(&play(message, false), Kind::Error)[0].fixes[0].clone();
    assert!(fix("Table 'x' doesn't exist").contains("tables of this database"));
    assert!(fix("Data too long for column").starts_with("Start with the message"));
}

#[test]
fn schema_lookups_outside_craft_promise_no_cache() {
    let play = |framework| {
        let r = request(|r| _ = r.query("select 1 from information_schema.columns where table_name = ?", 1.0));
        let analysis = r.analyze_as(framework);
        format!("{} {}", analysis.findings[0].why, analysis.findings[0].fixes[0])
    };
    assert!(play(flatline_core::Framework::Craft).contains("cache"));
    assert!(!play(flatline_core::Framework::Laravel).contains("cache"));
}

#[test]
fn a_span_keeps_its_own_values() {
    let analysis = request(|r| {
        for id in [7, 7, 8] {
            r.query(&format!("select * from `posts` where `id` = {id}"), 1.0);
        }
        r.http("https://prices.test/all?page=1", 5.0, Some(200));
        r.http("https://prices.test/all?page=2", 5.0, Some(200));
    })
    .analyze();
    let tree = &analysis.tree;
    let own: Vec<_> = tree
        .fold(&tree.tops())
        .iter()
        .flat_map(|row| row.spans.clone())
        .collect();
    let own: Vec<_> = own
        .iter()
        .map(|span| tree.spans[*span as usize].detail.as_deref())
        .collect();
    let other = Some("select * from `posts` where `id` = 8");
    assert_eq!(own, [None, None, other, None, Some("https://prices.test/all?page=2")]);
}

#[test]
fn rows_say_the_same_as_the_finding_about_them() {
    let analysis = request(|r| {
        for i in 0..12 {
            r.prepared(AUTHOR, 0.3, 1.0, 0.4);
            // PHP works between executing and fetching.
            let fetch = r.spans().len() - 2;
            r.php(2.0);
            r.edit(fetch)["endTimeUnixNano"] = json!(common::nanoseconds(r.now()));
            r.edit(fetch)["startTimeUnixNano"] = json!(common::nanoseconds(r.now() - 0.2));
            r.php(f64::from(i % 2));
        }
    })
    .analyze();
    let row = &analysis.tree.fold(&analysis.tree.tops())[0];
    let finding = only(&analysis);
    assert_eq!((finding.kind, finding.count), (Kind::NPlusOne, row.count));
    assert!(
        close(finding.cost_ms, row.ms) && close(row.ms, 18.0),
        "{} {}",
        finding.cost_ms,
        row.ms
    );
}

/// Its SQL is lost when OpenTelemetry sent the prepare away before the query ran.
fn unrecorded(r: &mut common::Request, ms: f64) {
    let start = r.now();
    r.php(ms);
    r.span("PDOStatement::execute", 3, start, &[("db.system.name", json!("mysql"))]);
}

#[test]
fn queries_without_their_sql_are_not_called_the_same_and_get_no_advice_about_sql() {
    let analysis = request(|r| {
        for _ in 0..12 {
            unrecorded(r, 1.0);
            r.php(0.5);
        }
    })
    .analyze();
    let finding = only(&analysis);
    assert_eq!(
        (finding.kind, finding.subject.as_str()),
        (Kind::RepeatedQuery, "unknown SQL")
    );
    assert!(
        finding
            .why
            .contains("12 queries of which the trace doesn’t have the SQL")
            && finding.why.contains("can be different"),
        "{}",
        finding.why
    );
    // Not the work between them, as in a loop.
    assert!(close(finding.max_gain_ms, 12.0), "{}", finding.max_gain_ms);

    let analysis = request(|r| unrecorded(r, 150.0)).analyze();
    let slow = only(&analysis);
    assert_eq!(slow.kind, Kind::SlowQuery);
    assert!(
        slow.why
            .contains("150 ms for one query, of which the trace doesn’t have the SQL"),
        "{}",
        slow.why
    );
    for finding in [finding, slow] {
        assert_eq!(finding.fixes.len(), 1);
        assert!(
            finding.fixes[0].starts_with("Find out first which SQL this is"),
            "{:?}",
            finding.fixes
        );
        assert!(!finding.prompt.contains("index") && !finding.prompt.contains("once in every round"));
    }
}

#[test]
fn asking_which_tables_exist_is_not_only_for_development() {
    let play = |framework| {
        let r = request(|r| {
            r.query("SHOW FULL TABLES WHERE Table_type = 'BASE TABLE'", 0.8);
            r.query("SHOW FULL COLUMNS FROM `entries`", 1.0);
        });
        r.analyze_as(framework)
    };
    let analysis = play(flatline_core::Framework::Craft);
    let kinds: Vec<(Kind, usize, bool)> = analysis.findings.iter().map(|f| (f.kind, f.count, f.dev)).collect();
    assert_eq!(kinds, [(Kind::TableCheck, 1, false), (Kind::SchemaLookups, 1, true)]);
    // It counts as a query of the site itself.
    assert_eq!((analysis.totals.queries, analysis.totals.schema_queries), (2, 1));
    let finding = &analysis.findings[0];
    assert!(
        finding.why.contains("live site") && finding.max_gain_ms > 0.0,
        "{finding:?}"
    );
    assert!(finding.fixes[0].contains("migration") && finding.fixes[0].contains("tableExists"));
    assert!(play(flatline_core::Framework::Laravel).findings[0].fixes[0].contains("hasTable"));
}

#[test]
fn a_loop_of_table_checks_is_one_finding() {
    let r = request(|r| {
        for i in 0..12 {
            r.query(
                "select exists (select 1 from information_schema.tables where table_name = ?)",
                1.0,
            );
            r.query(&format!("select * from `posts` where `id` = {i}"), 1.0);
        }
    });
    let analysis = r.analyze_as(flatline_core::Framework::Laravel);
    let mut found: Vec<(Kind, usize)> = analysis.findings.iter().map(|f| (f.kind, f.count)).collect();
    found.sort_by_key(|(kind, _)| format!("{kind:?}"));
    assert_eq!(found, [(Kind::NPlusOne, 12), (Kind::TableCheck, 12)]);
}

#[test]
fn one_slow_lock_is_no_loop() {
    let r = request(|r| _ = r.query("SELECT GET_LOCK('sync', 5)", 3000.0));
    let analysis = r.analyze_as(flatline_core::Framework::Craft);
    let finding = only(&analysis);
    assert_eq!((finding.kind, finding.subject.as_str()), (Kind::SlowQuery, "locks"));
    assert!(finding.why.contains("waits 3.00 s for it"), "{}", finding.why);
    assert_eq!(finding.fixes.len(), 1);
    assert!(finding.fixes[0].contains("what holds the lock"));
}

#[test]
fn locks_have_their_name() {
    let play = |framework| {
        let r = request(|r| {
            for i in 0..29 {
                r.query(&format!("SELECT GET_LOCK('bundle{i}', 3)"), 0.04);
                r.query(&format!("SELECT RELEASE_LOCK('bundle{i}')"), 0.03);
            }
        });
        r.analyze_as(framework)
    };
    let analysis = play(flatline_core::Framework::Craft);
    let finding = only(&analysis);
    assert_eq!(
        (finding.kind, finding.subject.as_str(), finding.count),
        (Kind::NPlusOne, "locks", 58)
    );
    assert!(finding.why.contains("lock"), "{}", finding.why);
    assert!(finding.fixes[1].contains("linkAssets"), "{:?}", finding.fixes);
    assert_eq!(only(&play(flatline_core::Framework::Laravel)).fixes.len(), 1);
}

#[test]
fn a_missing_file_needs_no_whole_page() {
    let play = |path: &str, status: u16, renders: usize| {
        let mut r = request(|r| {
            for i in 0..renders {
                r.template(&format!("part{i}"), |r| r.php(1.0));
            }
        });
        (r.path, r.status) = (path.to_owned(), status);
        let analysis = r.analyze();
        let found = analysis
            .findings
            .iter()
            .find(|finding| finding.kind == Kind::MissingFilePage)
            .cloned();
        found.map(|finding| (finding.why, finding.cost_ms))
    };
    for path in [
        "/uploads/a.jpg",
        "/.env",
        "/.git/config",
        "/wp-content/x.css",
        "/wp-login.php",
    ] {
        let (why, cost) = play(path, 404, 25).unwrap_or_else(|| panic!("{path}"));
        assert!(why.contains("25 templates") && close(cost, 25.0), "{why} {cost}");
    }
    // A page that a visitor can want, a short answer, and a file that is there.
    for (path, status, renders) in [
        ("/news/old", 404, 25),
        ("/blog/new-in-5.3", 404, 25),
        ("/downloads/manual.pdf", 404, 25),
        ("/a.jpg", 404, 3),
        ("/a.jpg", 200, 25),
        ("/.well-known/x", 404, 25),
    ] {
        assert_eq!(play(path, status, renders), None, "{path}");
    }
}

#[test]
fn the_same_lock_twice_is_no_duplicate_query() {
    let r = request(|r| {
        for _ in 0..2 {
            r.query("SELECT GET_LOCK('sync', 5)", 0.1);
            r.query("SELECT RELEASE_LOCK('sync')", 0.1);
        }
    });
    assert_eq!(r.analyze().findings, []);
}
