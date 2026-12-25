//! Pairs of requests of which we know what changed. `gone` may never be said of a problem that is still there.

mod common;

use common::{Request, request};
use flatline_core::{Analysis, Comparison, What, compare};

const AUTHOR: &str = "select * from `authors` where `id` = ?";
const TAG: &str = "select * from `tags` where `id` = ?";

/// What is said: the headline, the summary, and `what kind pinned>now` for each row, with `!` when it is red.
fn said(pinned: &Request, now: &Request) -> (String, String, Vec<String>) {
    let (pinned, now) = (pinned.analyze(), now.analyze());
    let result = compare(&pinned, &now);
    let rows = result.changes.iter().map(|change| {
        let current = change.current.first().map(|i| &now.findings[*i]);
        let finding = current.unwrap_or_else(|| &pinned.findings[change.pinned[0]]);
        let ms = |ms: Option<f64>| ms.map_or("-".to_owned(), |ms| format!("{ms:.0}"));
        format!(
            "{:?}{} {} {}>{}",
            change.what,
            if change.alarm { "!" } else { "" },
            finding.kind.label(),
            ms(change.pinned_ms),
            ms(change.current_ms)
        )
    });
    let rows = rows.collect();
    (result.headline, result.summary, rows)
}

fn rows(pinned: &Request, now: &Request) -> Vec<String> {
    said(pinned, now).2
}

fn turn(r: &mut Request, times: usize, queries: &[&str], ms: f64) {
    for _ in 0..times {
        for sql in queries {
            r.query(sql, ms);
        }
        r.php(0.5);
    }
}

/// A page with one loop of queries.
fn looped(times: usize, sql: &str, ms: f64) -> Request {
    request(|r| {
        r.php(30.0);
        turn(r, times, &[sql], ms);
        r.php(30.0);
    })
}

fn quick(status: u16) -> Request {
    let mut r = request(|r| r.php(8.0));
    r.status = status;
    r
}

const SAME: &str = "The same findings as before.";

// ---------------------------------------------------------------- another outcome

#[test]
fn a_request_that_failed_is_no_fix() {
    let page = looped(40, AUTHOR, 5.0);
    let mut failed = request(|r| {
        r.php(30.0);
        let query = r.query("select * from `nope`", 1.0);
        r.fail(query, "SQLSTATE[42S02]: Base table or view not found");
    });
    failed.status = 500;
    let (headline, summary, found) = said(&page, &failed);
    assert_eq!(headline, "This request failed, the pinned one didn’t");
    assert_eq!(summary, "Status 500 instead of 200.");
    assert_eq!(found, ["New! Error ->0"]);

    for (status, expected) in [
        (302, "This request redirects, the pinned one didn’t"),
        (404, "This page wasn’t found, the pinned one was"),
        (403, "This request was refused, the pinned one wasn’t"),
        (500, "This request failed, the pinned one didn’t"),
    ] {
        let result = compare(&page.analyze(), &quick(status).analyze());
        assert_eq!(result.headline, expected);
        assert!(result.other_outcome && !result.summary.contains("gone"));
        assert!(result.changes.iter().all(|change| change.what == What::New), "{status}");
        assert!(result.figures.iter().all(|figure| figure.change.is_none()));
        assert_eq!(
            (result.figures[2].pinned, result.figures[2].current),
            (Some(40.0), Some(0.0))
        );
        let back = compare(&quick(status).analyze(), &page.analyze());
        assert!(
            back.headline.starts_with("The pinned ") && back.changes.is_empty(),
            "{status}"
        );
        assert!(
            back.note.contains("Pin this request") && result.note.contains("once it works"),
            "{status}"
        );
    }
}

#[test]
fn the_same_outcome_is_compared() {
    let result = |was, now| compare(&quick(was).analyze(), &quick(now).analyze());
    let same = |result: Comparison| !result.other_outcome;
    assert!(same(result(200, 201)) && same(result(200, 304)) && same(result(301, 302)));
    assert!(same(result(500, 503)) && same(result(404, 403)));
    let mut unknown = quick(200).analyze();
    unknown.request.status = None;
    assert!(same(compare(&unknown, &quick(200).analyze())));
}

// ---------------------------------------------------------------- around the limits

/// Nothing changed, but one of the two is just over a limit and the other just under it.
fn assert_noise(over: &Request, under: &Request, row: [&str; 2]) {
    assert_eq!(
        said(over, under),
        ("About as fast".into(), SAME.into(), vec![row[0].into()])
    );
    assert_eq!(
        said(under, over),
        ("About as fast".into(), SAME.into(), vec![row[1].into()])
    );
}

#[test]
fn noise_around_a_limit_is_neither_gone_nor_new() {
    let slow = |ms: f64| {
        request(|r| {
            r.php(60.0);
            r.query("select * from `orders` order by `x`", ms);
        })
    };
    assert_noise(
        &slow(52.0),
        &slow(49.0),
        ["Same Slow query 52>49", "Same Slow query 49>52"],
    );

    let (over, under) = (looped(10, AUTHOR, 12.0), looped(9, AUTHOR, 12.0));
    assert_noise(&over, &under, ["Same N+1 query 120>108", "Same N+1 query 108>120"]);

    let template = |ms: f64| {
        request(|r| {
            r.php(20.0);
            r.template("page.twig", |r| r.php(ms));
        })
    };
    let expected = ["Same Slow template 51>49", "Same Slow template 49>51"];
    assert_noise(&template(51.0), &template(49.0), expected);

    let often = |times: usize| {
        request(|r| {
            for _ in 0..times {
                r.template("row.twig", |r| r.php(1.0));
            }
        })
    };
    let expected = [
        "Same Template rendered often 21>19",
        "Same Template rendered often 19>21",
    ];
    assert_noise(&often(21), &often(19), expected);

    let lookups = |count: usize| {
        request(|r| {
            r.php(20.0);
            r.lookups("a.txt", 9, 1.0);
            for i in 0..count / 5 {
                r.lookups(&format!("{i}.txt"), 5, 0.1);
            }
        })
    };
    let expected = ["Same Many file lookups 5>5", "Same Many file lookups 5>5"];
    assert_noise(&lookups(200), &lookups(185), expected);

    let call = |ms: f64| {
        request(|r| {
            r.php(50.0);
            r.http("https://api.test/v1/x", ms, Some(200));
        })
    };
    let expected = ["Same Slow HTTP call 203>198", "Same Slow HTTP call 198>203"];
    assert_noise(&call(203.0), &call(198.0), expected);

    let gap = |ms: f64| {
        request(|r| {
            r.query("select * from `posts`", 2.0);
            r.php(ms);
            r.query("select * from `menu`", 1.0);
        })
    };
    let expected = ["Same Unexplained PHP time 103>98", "Same Unexplained PHP time 98>103"];
    assert_noise(&gap(103.0), &gap(98.0), expected);
}

#[test]
fn what_is_measured_in_time_needs_20_ms_to_be_gone_or_new() {
    let slow = |ms: f64| {
        request(|r| {
            r.php(60.0);
            r.query("select * from `orders` order by `x`", ms);
        })
    };
    assert_noise(
        &slow(52.0),
        &slow(37.0),
        ["Same Slow query 52>37", "Same Slow query 37>52"],
    );
    assert_eq!(rows(&slow(52.0), &slow(31.0)), ["Gone Slow query 52>31"]);
    assert_eq!(rows(&slow(52.0), &slow(12.0)), ["Gone Slow query 52>-"]);
    let template = |ms: f64| {
        request(|r| {
            r.php(60.0);
            r.template("page.twig", |r| r.php(ms));
        })
    };
    let expected = ["Same Slow template 50>37", "Same Slow template 37>50"];
    assert_noise(&template(50.0), &template(37.0), expected);
    assert_eq!(rows(&template(50.0), &template(25.0)), ["Gone Slow template 50>-"]);
}

#[test]
fn a_new_problem_is_not_taken_for_a_small_one_that_went() {
    let elements = |filter: &str, times: usize, ms: f64| {
        let sql =
            format!("SELECT `id` FROM (SELECT `id` FROM `elements` WHERE {filter}) `x` INNER JOIN `elements` ON a = b");
        looped(times, &sql, ms)
    };
    let was = elements("`folderId` = ?", 12, 2.0);
    let found = rows(&was, &elements("`sectionId` = ? AND `slug` = ?", 100, 8.0));
    assert_eq!(found, ["Gone N+1 query 24>-", "New! N+1 query ->800"]);
    // As large as the other one, it can be the same loop with another filter. Up to twice as long.
    assert_eq!(
        rows(&was, &elements("`sectionId` = ?", 12, 3.9)),
        ["Worse N+1 query 24>47"]
    );
    assert_eq!(rows(&was, &elements("`sectionId` = ?", 12, 4.1)).len(), 2);

    let with = |name: &'static str, ms: f64| {
        request(|r| {
            r.php(30.0);
            r.template("layout.twig", |r| {
                r.php(5.0);
                r.template(name, |r| r.php(ms));
            });
        })
    };
    let found = rows(&with("teaser.twig", 60.0), &with("filters.twig", 900.0));
    assert_eq!(found, ["Gone Slow template 60>-", "New! Slow template ->900"]);
}

#[test]
fn a_loop_that_became_one_slow_query_is_gone() {
    let fixed = request(|r| {
        r.php(30.0);
        r.query("select * from `authors` where `id` in (?, ?, ?)", 60.0);
        r.php(30.0);
    });
    let found = rows(&looped(15, AUTHOR, 6.0), &fixed);
    assert_eq!(found, ["Gone N+1 query 90>-", "New Slow query ->60"]);
}

#[test]
fn a_template_that_was_there_already_is_not_a_renamed_one() {
    let page = |teaser: bool, list: f64| {
        request(|r| {
            r.php(30.0);
            if teaser {
                r.template("teaser.twig", |r| r.php(80.0));
            }
            r.template("list.twig", |r| r.php(list));
        })
    };
    let found = rows(&page(true, 5.0), &page(false, 90.0));
    assert_eq!(found, ["Gone Slow template 80>-", "New Slow template ->90"]);
}

#[test]
fn a_dev_server_that_does_not_answer_is_no_other_outcome() {
    let page = |vite: bool| {
        request(|r| {
            r.php(50.0);
            if vite {
                let call = r.http("http://localhost:5173/@vite/client", 2.0, None);
                r.fail(call, "refused");
            }
        })
    };
    let (headline, summary, found) = said(&page(false), &page(true));
    assert_eq!((headline.as_str(), summary.as_str()), ("About as fast", SAME));
    assert_eq!(found, ["New Failed HTTP call ->2"]);
}

#[test]
fn each_problem_goes_with_the_one_that_looks_most_like_it() {
    let filter = |column: &str| format!("select * from `authors` where `{column}` = ?");
    let page = |loops: [(&str, f64); 2]| {
        request(|r| {
            for (column, ms) in loops {
                turn(r, 20, &[&filter(column)], ms);
                r.php(50.0);
            }
        })
    };
    let expected = ["Same N+1 query 160>158", "Same N+1 query 100>102"];
    for now in [[("c", 5.1), ("d", 7.9)], [("d", 7.9), ("c", 5.1)]] {
        let mut found = rows(&page([("a", 5.0), ("b", 8.0)]), &page(now));
        found.sort_by_key(|row| std::cmp::Reverse(row.clone()));
        assert_eq!(found, expected);
    }
}

#[test]
fn a_query_of_a_called_site_is_not_one_of_the_page() {
    let page = |called: bool| {
        request(|r| {
            r.php(30.0);
            if called {
                let call = r.http("https://api.test/v1/x", 150.0, Some(200));
                let start = 30.0;
                for i in 0..12 {
                    let at = start + 10.0 * f64::from(i);
                    let query = r.query(AUTHOR, 0.0);
                    let span = r.edit(query);
                    span["parentSpanId"] = format!("{:016x}", call + 2).into();
                    span["startTimeUnixNano"] = common::nanoseconds(at).into();
                    span["endTimeUnixNano"] = common::nanoseconds(at + 8.0).into();
                }
            } else {
                turn(r, 12, &[AUTHOR], 8.0);
            }
        })
    };
    assert_eq!(
        rows(&page(false), &page(true)),
        ["Gone N+1 query 96>-", "New N+1 query ->96"]
    );
}

#[test]
fn what_stays_under_the_limits_in_both_is_not_listed() {
    let page = |sql: &str| {
        request(|r| {
            r.php(30.0);
            r.query(sql, 40.0);
            turn(r, 8, &[AUTHOR], 1.0);
        })
    };
    let (was, now) = (page("select * from `a`"), page("select * from `a` limit 1"));
    assert_eq!((said(&was, &now).1.as_str(), rows(&was, &now).len()), (SAME, 0));
}

#[test]
fn what_really_went_is_gone_and_what_really_came_is_new() {
    let fixed = request(|r| {
        r.php(30.0);
        r.query("select * from `authors` where `id` in (?, ?, ?)", 6.0);
        r.php(50.0);
    });
    let page = looped(40, AUTHOR, 5.0);
    assert_eq!(rows(&page, &fixed), ["Gone N+1 query 200>-"]);
    assert_eq!(rows(&fixed, &page), ["New! N+1 query ->200"]);
    // The statement is still needed in a few other places.
    assert_eq!(rows(&page, &looped(4, AUTHOR, 5.0)), ["Gone N+1 query 200>-"]);
    // Few rounds are no loop, however long they take. One slow run is another problem.
    assert_eq!(rows(&page, &looped(7, AUTHOR, 28.0)), ["Gone N+1 query 200>-"]);
    assert_eq!(
        rows(&looped(11, AUTHOR, 8.0), &looped(8, AUTHOR, 8.0)),
        ["Gone N+1 query 88>64"]
    );

    let count = "select count(*) from `b`";
    let twice = |times: usize| {
        request(|r| {
            r.php(30.0);
            for _ in 0..times {
                r.query(count, 40.0);
                r.php(1.0);
            }
        })
    };
    assert_eq!(rows(&twice(2), &twice(1)), ["Gone Duplicate query 80>40"]);

    let call = |ms: f64| request(|r| _ = r.http("https://api.test/v1/x", ms, Some(200)));
    assert_eq!(rows(&call(420.0), &call(120.0)), ["Gone Slow HTTP call 420>-"]);
    // Under the limit, and by more than noise.
    assert_eq!(rows(&call(420.0), &call(190.0)), ["Gone Slow HTTP call 420>190"]);
    assert_eq!(rows(&call(190.0), &call(420.0)), ["New! Slow HTTP call 190>420"]);

    let many = |table: &str| {
        request(|r| {
            for i in 0..20 {
                r.query(&format!("select * from `{table}{i}`"), 60.0);
            }
        })
    };
    let (_, summary, found) = said(&many("t"), &many("u"));
    assert_eq!(
        (summary.as_str(), found.len()),
        ("20 findings are gone. 20 new findings.", 40)
    );
}

// ---------------------------------------------------------------- the same problem in another form

#[test]
fn loops_that_merge_or_split_count_together() {
    let one = request(|r| {
        r.php(30.0);
        turn(r, 30, &[AUTHOR, TAG], 3.0);
        r.php(60.0);
    });
    let two = request(|r| {
        r.php(30.0);
        turn(r, 30, &[AUTHOR], 3.0);
        r.php(20.0);
        turn(r, 30, &[TAG], 3.0);
        r.php(40.0);
    });
    assert_eq!(said(&one, &two).1, SAME);
    assert_eq!(rows(&one, &two), ["Same N+1 query 180>180"]);
    assert_eq!(rows(&two, &one), ["Same N+1 query 180>180"]);
    let changes = compare(&two.analyze(), &one.analyze()).changes;
    assert_eq!((changes[0].pinned.len(), changes[0].current.len()), (2, 1));
    // Also when one of the two loops is just too short to be a finding.
    let short = request(|r| {
        r.php(30.0);
        turn(r, 10, &[AUTHOR], 9.0);
        r.php(20.0);
        turn(r, 9, &[TAG], 9.0);
    });
    let both = request(|r| turn(r, 10, &[AUTHOR, TAG], 9.0));
    assert_eq!(rows(&both, &short), ["Same N+1 query 180>171"]);
}

#[test]
fn a_changed_statement_is_the_same_loop() {
    let page = looped(40, AUTHOR, 5.0);
    for sql in [
        "select `id`, `name`, `email` from `authors` where `id` = ?",
        "select * from `authors` where `id` = ? limit 1",
        "select * from `authors` where `id` = ? order by `name` limit 1",
        "select * from `authors` where `id` = 12",
    ] {
        let now = looped(40, sql, 5.0);
        assert_eq!(said(&page, &now).1, SAME, "{sql}");
        assert_eq!(rows(&page, &now), ["Same N+1 query 200>200"], "{sql}");
    }

    // Another table, or writing instead of reading, is something else.
    let other = looped(40, "update `authors` set `seen` = ? where `id` = ?", 5.0);
    assert_eq!(rows(&page, &other), ["Gone N+1 query 200>-", "New! N+1 query ->200"]);
}

#[test]
fn a_loop_that_moved_to_another_template_is_not_gone() {
    let in_template = |name: &'static str, sql: &'static str| {
        request(|r| {
            r.php(30.0);
            r.template(name, |r| turn(r, 40, &[sql], 5.0));
        })
    };
    let was = in_template("list.twig", AUTHOR);
    assert_eq!(
        rows(&was, &in_template("card.twig", AUTHOR)),
        ["Same N+1 query 200>200"]
    );
    let changed = "select `id` from `authors` where `id` = ?";
    assert_eq!(
        rows(&was, &in_template("list.twig", changed)),
        ["Same N+1 query 200>200"]
    );
    let elsewhere = rows(&was, &in_template("card.twig", changed));
    assert_eq!(elsewhere, ["Gone N+1 query 200>-", "New! N+1 query ->200"]);
}

#[test]
fn a_renamed_template_is_not_gone() {
    let page = |name: &'static str| {
        request(|r| {
            r.php(20.0);
            r.template(name, |r| r.php(120.0));
        })
    };
    let changed = rows(&page("blog/list.twig"), &page("blog/index.twig"));
    assert_eq!(changed, ["Same Slow template 120>120"]);

    // Both templates were there all along: one got quicker and the other slower.
    let both = |a: f64, b: f64| {
        request(|r| {
            r.template("a.twig", |r| r.php(a));
            r.template("b.twig", |r| r.php(b));
        })
    };
    let changed = rows(&both(120.0, 5.0), &both(5.0, 120.0));
    assert_eq!(changed, ["Gone Slow template 120>-", "New! Slow template ->120"]);

    // One slow render more or less doesn't make it another problem.
    let often = |slow: f64| {
        request(|r| {
            for i in 0..25 {
                r.template("row.twig", |r| r.php(if i == 7 { slow } else { 2.0 }));
            }
        })
    };
    assert_eq!(rows(&often(51.0), &often(47.0)), ["Same Template rendered often 99>95"]);
}

#[test]
fn a_stretch_without_work_survives_other_queries_around_it() {
    let page = |before: &[&str], pieces: &[f64], after: &[&str]| {
        request(|r| {
            before.iter().for_each(|sql| _ = r.query(sql, 1.0));
            for (i, ms) in pieces.iter().enumerate() {
                if i > 0 {
                    r.query(&format!("select * from `between{i}`"), 1.0);
                }
                r.php(*ms);
            }
            after.iter().for_each(|sql| _ = r.query(sql, 1.0));
        })
    };
    let (posts, users, menu) = ("select * from `posts`", "select * from `users`", "select * from `menu`");
    let was = page(&[posts], &[180.0], &[menu]);
    let same = ["Same Unexplained PHP time 180>180"];
    assert_eq!(rows(&was, &page(&[posts], &[180.0], &[users, menu])), same);
    assert_eq!(rows(&was, &page(&[posts, users], &[180.0], &[menu])), same);
    assert_eq!(rows(&was, &page(&[posts], &[90.0, 90.0], &[menu])), same, "cut in two");
    assert_eq!(rows(&page(&[posts], &[90.0, 90.0], &[menu]), &was), same, "joined");

    let shorter = page(&[posts], &[110.0], &[users, menu]);
    assert_eq!(rows(&was, &shorter), ["Better Unexplained PHP time 180>110"]);

    let elsewhere = page(&[users], &[180.0], &["select * from `footer`"]);
    assert_eq!(rows(&was, &elsewhere), same);
    // Cut into many pieces, PHP still does the same work. That is no fix, and the other way round no new problem.
    let pieces = page(&[posts], &[45.0; 4], &[menu]);
    assert_eq!(rows(&was, &pieces), ["Changed Unexplained PHP time 180>-"]);
    assert_eq!(rows(&pieces, &was), ["Changed Unexplained PHP time ->180"]);
    assert_eq!(
        rows(&was, &page(&[posts], &[10.0], &[menu])),
        ["Gone Unexplained PHP time 180>-"]
    );
}

#[test]
fn an_error_is_the_same_with_another_number_in_it() {
    let broken = |message: &'static str| {
        let mut r = request(|r| {
            let query = r.query("select * from `posts`", 1.0);
            r.fail(query, message);
        });
        r.status = 500;
        r
    };
    let was = broken("No query results for model [Post] 41");
    let now = broken("No query results for model [Post] 42");
    assert_eq!(
        (said(&was, &now).1, rows(&was, &now)),
        (SAME.into(), vec!["Same Error 0>0".into()])
    );
    let other = broken("Undefined variable $title");
    assert_eq!(rows(&was, &other), ["New! Error ->0"]);
}

#[test]
fn a_call_that_was_slow_and_now_fails_is_not_gone() {
    let call = |url: &'static str, ms: f64, status: u16| {
        request(|r| {
            r.php(50.0);
            let call = r.http(url, ms, Some(status));
            if status >= 400 {
                r.fail(call, "no");
            }
        })
    };
    let was = call("https://api.test/v1/x/41", 420.0, 200);
    let now = call("https://api.test/v1/x/42?page=2", 20.0, 500);
    let (headline, _, found) = said(&was, &now);
    assert_eq!(headline, "This request has an error that the pinned one doesn’t");
    assert_eq!(found, ["New! Failed HTTP call ->20"]);
    assert_eq!(
        rows(&now, &was),
        ["Gone Failed HTTP call 20>-", "New! Slow HTTP call ->420"]
    );
    let now = call("https://api.test/v1/x/42?page=2", 415.0, 200);
    assert_eq!(rows(&was, &now), ["Same Slow HTTP call 420>415"]);
    // Sending something is another call than asking for it.
    let mut sent = request(|r| {
        r.php(50.0);
        let call = r.http("https://api.test/v1/x/41", 420.0, Some(200));
        r.edit(call)["attributes"][0]["value"]["stringValue"] = "POST".into();
    });
    sent.method = "GET";
    assert_eq!(rows(&was, &sent).len(), 2);
}

/// A page with a loop, and with an exception that has this stack.
fn thrown(status: u16, class: &str, message: &str, stack: &str, before_loop: bool) -> Request {
    let mut r = request(|r| {
        if !before_loop {
            turn(r, 40, &[AUTHOR], 5.0);
        }
        let query = r.query("select * from `nope`", 1.0);
        r.fail(query, message);
        r.edit(query)["events"] = serde_json::json!([{
            "name": "exception",
            "timeUnixNano": common::nanoseconds(1.0),
            "attributes": common::attributes(&[
                ("exception.type", class.into()),
                ("exception.message", message.into()),
                ("exception.stacktrace", stack.into()),
            ]),
        }]);
    });
    r.status = status;
    r
}

const STACK: &str = "X: x\n\tat Illuminate.Database.Connection.run(Connection.php:829)\n\tat App.Blog.show(Blog.php:3)";

#[test]
fn an_error_is_the_same_with_the_same_type_message_and_place() {
    let sql = "Illuminate\\Database\\QueryException";
    let was = thrown(500, sql, "Unknown column 'title' in 41", STACK, false);
    let moved = STACK.replace("Blog.php:3", "Blog.php:7");
    let same = said(&was, &thrown(500, sql, "Unknown column 'title' in 42", &moved, false));
    assert_eq!((same.0.as_str(), same.1.as_str()), ("About as fast", SAME));

    for (class, message, stack) in [
        (sql, "Table 'db.tags' doesn't exist", STACK),
        ("ErrorException", "Unknown column 'title' in 41", STACK),
        (
            sql,
            "Unknown column 'title' in 41",
            &STACK.replace("Blog.php", "News.php"),
        ),
        (sql, "Unknown column 'title' in 41", &STACK[..60]),
    ] {
        let (headline, summary, found) = said(&was, &thrown(500, class, message, stack, true));
        assert_eq!(
            headline, "This request has another error than the pinned one",
            "{message}"
        );
        assert_eq!(summary, "Both have status 500.");
        assert_eq!(found, ["New! Error ->0"], "the loop that wasn't reached isn't gone");
    }
}

#[test]
fn a_page_that_breaks_off_with_status_200_is_no_fix() {
    let page = looped(40, AUTHOR, 5.0);
    let broken = thrown(200, "Error", "Class Foo not found", STACK, true);
    let (headline, summary, found) = said(&page, &broken);
    assert_eq!(headline, "This request has an error that the pinned one doesn’t");
    assert_eq!(
        (summary.as_str(), found),
        ("Both have status 200.", vec!["New! Error ->0".to_owned()])
    );
    // And when it is solved, that is a fix.
    let broken = thrown(200, "Error", "Class Foo not found", STACK, false);
    assert_eq!(rows(&broken, &page), ["Gone Error 0>-", "Same N+1 query 200>200"]);
}

// ---------------------------------------------------------------- what wasn't measured

#[test]
fn time_without_a_name_is_not_new_when_templates_were_not_measured() {
    let page = |insights: bool| {
        let mut r = request(|r| {
            r.insights = insights;
            r.php(20.0);
            r.template("page.twig", |r| {
                r.php(120.0);
                turn(r, 12, &[AUTHOR], 4.0);
                r.lookups("x", 300, 9.0);
            });
        });
        r.insights = insights;
        r
    };
    for (was, now) in [(true, false), (false, true)] {
        let (_, summary, found) = said(&page(was), &page(now));
        assert_eq!(
            (summary.as_str(), found),
            (SAME, vec!["Same N+1 query 48>48".to_owned()])
        );
    }
}

#[test]
fn a_template_that_could_not_be_measured_now_is_not_gone() {
    let page = |unmeasured: usize| {
        let mut r = request(|r| {
            r.php(5.0);
            if unmeasured == 0 {
                r.template("slow.twig", |r| r.php(120.0));
            }
            r.query("select * from `z`", 1.0);
        });
        r.unmeasured = unmeasured;
        r
    };
    assert!(rows(&page(0), &page(1)).is_empty());
}

// ---------------------------------------------------------------- the rest of the rules

#[test]
fn what_only_happens_in_development_explains_and_counts_nothing() {
    let page = |lookups: usize, php: f64| {
        request(|r| {
            r.php(php);
            for i in 0..lookups {
                r.query(&format!("SHOW FULL COLUMNS FROM `t{i}`"), 3.0);
            }
        })
    };
    let (headline, summary, found) = said(&page(4, 80.0), &page(0, 80.0));
    assert_eq!((headline.as_str(), summary.as_str()), ("About as fast", SAME));
    assert_eq!(found, ["Gone Schema lookups 12>-"]);
}

#[test]
fn the_summary_names_what_moved() {
    let summary = |was: &Request, now: &Request| said(was, now).1;
    assert_eq!(
        summary(&looped(60, AUTHOR, 3.0), &looped(30, AUTHOR, 3.0)),
        "N+1 query got better."
    );
    assert_eq!(
        summary(&looped(30, AUTHOR, 3.0), &looped(60, AUTHOR, 3.0)),
        "N+1 query got worse."
    );
    let two = |a: f64, b: f64| {
        request(|r| {
            turn(r, 30, &[AUTHOR], a);
            r.php(50.0);
            turn(r, 20, &[TAG], b);
        })
    };
    assert_eq!(summary(&two(2.0, 2.0), &two(4.0, 5.0)), "2 findings got worse.");
    assert_eq!(
        summary(&two(2.0, 5.0), &two(4.0, 2.0)),
        "N+1 query got worse. N+1 query got better."
    );
}

#[test]
fn the_largest_change_comes_first() {
    let costs = [(1000.0, 700.0), (500.0, 100.0), (900.0, 650.0)];
    let page = |costs: [f64; 3]| {
        request(|r| {
            for (table, ms) in ["a", "b", "c"].iter().zip(costs) {
                r.query(&format!("select * from `{table}`"), ms);
            }
        })
    };
    // Not what costs most, whatever the order in the page.
    let expected = ["500>100", "1000>700", "900>650"].map(|costs| format!("Better Slow query {costs}"));
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [0, 2, 1]] {
        let [a, b, c] = order.map(|i| costs[i]);
        assert_eq!(rows(&page([a.0, b.0, c.0]), &page([a.1, b.1, c.1])), expected);
    }
}

/// Whatever two requests are compared, a problem that is still over a limit with the same work isn't gone.
#[test]
fn a_request_beside_itself_has_nothing_gone_or_new() {
    let same = |analysis: &Analysis| {
        let result = compare(analysis, analysis);
        result.changes.iter().all(|change| change.what == What::Same) && result.summary == SAME
    };
    for times in [7, 8, 10, 40] {
        assert!(same(&looped(times, AUTHOR, 5.0).analyze()), "{times}");
    }
    assert!(same(&common::large(2000).analyze()));
}
