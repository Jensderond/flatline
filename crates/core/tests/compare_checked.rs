//! Pairs of requests that were made up to find mistakes in the comparison, each with what has to be said about it.
//! `compare_pairs.rs` has the rules one by one.

mod common;

use common::{Request, request, said};

const A: &str = "select * from `authors` where `id` = ?";
const B: &str = "select * from `tags` where `id` = ?";

fn check(name: &str, pinned: &Request, now: &Request, expected: &str) {
    let (headline, summary, rows) = said(pinned, now);
    // Equal rows once, with how many there are.
    let rows = rows.chunk_by(|a, b| a == b).map(|same| match same.len() {
        1 => same[0].clone(),
        n => format!("{n} × {}", same[0]),
    });
    let found = format!("{headline}. {summary} [{}]", rows.collect::<Vec<_>>().join(", "));
    assert_eq!(found, expected, "{name}");
}

fn lp(r: &mut Request, n: usize, qs: &[(&str, f64)]) {
    for _ in 0..n {
        for (q, ms) in qs {
            r.query(q, *ms);
        }
        r.php(0.5);
    }
}
#[test]
fn first_round() {
    let slow = |ms: f64| {
        request(|r| {
            r.php(60.0);
            r.query("select * from `orders` order by `x`", ms);
            r.php(60.0);
        })
    };
    check(
        "1 slow query 52 -> 49 ms, nothing changed",
        &slow(52.0),
        &slow(49.0),
        "About as fast. The same findings as before. [Same Slow query 52>49]",
    );
    check(
        "2 slow query 49 -> 52 ms",
        &slow(49.0),
        &slow(52.0),
        "About as fast. The same findings as before. [Same Slow query 49>52]",
    );
    let n = |n: usize, ms: f64| {
        request(|r| {
            r.php(30.0);
            lp(r, n, &[(A, ms)]);
            r.php(30.0);
        })
    };
    check(
        "3 loop of 10 -> 9 (one post fewer)",
        &n(10, 12.0),
        &n(9, 12.0),
        "About as fast. The same findings as before. [Same N+1 query 120>108]",
    );
    check(
        "4 loop of 60 -> 30",
        &n(60, 3.0),
        &n(30, 3.0),
        "105 ms faster. N+1 query got better. [Better N+1 query 180>90]",
    );
    let t = |ms: f64| {
        request(|r| {
            r.php(20.0);
            r.template("page.twig", |r| r.php(ms));
            r.php(20.0);
        })
    };
    check(
        "5 slow template 51 -> 49 ms",
        &t(51.0),
        &t(49.0),
        "About as fast. The same findings as before. [Same Slow template 51>49]",
    );
    let full = |code: u16| {
        let mut r = request(|r| {
            r.php(30.0);
            lp(r, 40, &[(A, 5.0)]);
            r.php(80.0);
        });
        r.status = code;
        r
    };
    let broke = |code: u16| {
        let mut r = request(|r| {
            r.php(30.0);
            let q = r.query("select * from `nope`", 1.0);
            r.fail(q, "SQLSTATE[42S02]: Base table or view not found");
            r.php(10.0);
        });
        r.status = code;
        r
    };
    check(
        "6 now a 500 with a failed query",
        &full(200),
        &broke(500),
        "This request failed, the pinned one didn’t. Status 500 instead of 200. [New! Error ->0]",
    );
    let empty = |code: u16| {
        let mut r = request(|r| r.php(8.0));
        r.status = code;
        r
    };
    check(
        "7 now a 302 to the login page",
        &full(200),
        &empty(302),
        "This request redirects, the pinned one didn’t. Status 302 instead of 200. []",
    );
    check(
        "8 now a 500 without an exception span",
        &full(200),
        &empty(500),
        "This request failed, the pinned one didn’t. Status 500 instead of 200. [New! Error ->0]",
    );
    check(
        "9 now a 404",
        &full(200),
        &empty(404),
        "This page wasn’t found, the pinned one was. Status 404 instead of 200. []",
    );
    let sql = |q: &'static str| {
        request(|r| {
            r.php(30.0);
            lp(r, 40, &[(q, 5.0)]);
            r.php(30.0);
        })
    };
    check(
        "10 same loop, a column added",
        &sql(A),
        &sql("select `id`, `name`, `email` from `authors` where `id` = ?"),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    check(
        "11 same loop, limit 1 added",
        &sql(A),
        &sql("select * from `authors` where `id` = ? limit 1"),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    check(
        "12 same loop, values instead of ?",
        &sql(A),
        &sql("select * from `authors` where `id` = 12"),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    let one = request(|r| {
        r.php(30.0);
        lp(r, 30, &[(A, 3.0), (B, 3.0)]);
        r.php(60.0);
    });
    let two = request(|r| {
        r.php(30.0);
        lp(r, 30, &[(A, 3.0)]);
        r.php(20.0);
        lp(r, 30, &[(B, 3.0)]);
        r.php(40.0);
    });
    check(
        "13 one loop of two statements, now two loops; same queries",
        &one,
        &two,
        "About as fast. The same findings as before. [Same N+1 query 180>180]",
    );
    check(
        "14 two loops, now one loop; same queries",
        &two,
        &one,
        "About as fast. The same findings as before. [Same N+1 query 180>180]",
    );
    let gap = |fixed: bool| {
        request(|r| {
            r.php(5.0);
            r.query("select * from `posts`", 2.0);
            if !fixed {
                lp(r, 40, &[(A, 3.0)]);
            } else {
                r.query("select * from `authors` where `id` in (?, ?)", 3.0);
            }
            r.php(180.0);
            r.query("select * from `menu`", 1.0);
            r.php(3.0);
        })
    };
    check(
        "15 loop fixed, the gap after it stays 180 ms",
        &gap(false),
        &gap(true),
        "137 ms faster. N+1 query is gone. [Gone N+1 query 120>-, Same Unexplained PHP time 180>180]",
    );
    let gap2 = |extra: bool| {
        request(|r| {
            r.php(5.0);
            r.query("select * from `posts`", 2.0);
            r.php(180.0);
            if extra {
                r.query("select * from `users`", 1.0);
            }
            r.query("select * from `menu`", 1.0);
            r.php(3.0);
        })
    };
    check(
        "16 same gap, one more query after it",
        &gap2(false),
        &gap2(true),
        "About as fast. The same findings as before. [Same Unexplained PHP time 180>180]",
    );
    let tpl = |name: &'static str| {
        request(|r| {
            r.php(20.0);
            r.template(name, |r| {
                lp(r, 20, &[(A, 4.0)]);
                r.php(120.0);
            });
        })
    };
    check(
        "17 template renamed",
        &tpl("blog/list.twig"),
        &tpl("blog/index.twig"),
        "About as fast. The same findings as before. [Same Slow template 130>130, Same N+1 query 80>80]",
    );
    let order = |flip: bool| {
        request(|r| {
            r.php(20.0);
            let mut p: Vec<&str> = vec!["a.twig", "b.twig"];
            if flip {
                p.reverse();
            }
            for t in p {
                r.template(t, |r| r.php(if t == "a.twig" { 90.0 } else { 70.0 }));
            }
            r.query("select * from `z`", 60.0);
        })
    };
    check(
        "18 order of templates changed",
        &order(false),
        &order(true),
        "About as fast. The same findings as before. [Same Slow template 90>90, Same Slow template 70>70, Same Slow query 60>60]",
    );
    let ins = |i: bool| {
        let mut r = request(|r| {
            r.insights = i;
            r.php(20.0);
            r.template("page.twig", |r| {
                r.php(80.0);
                lp(r, 12, &[(A, 4.0)]);
                r.lookups("x", 300, 9.0);
            });
        });
        r.insights = i;
        r
    };
    check(
        "19 now without template and file data",
        &ins(true),
        &ins(false),
        "About as fast. The same findings as before. [Same N+1 query 48>48]",
    );
    check(
        "20 pinned without template and file data",
        &ins(false),
        &ins(true),
        "About as fast. The same findings as before. [Same N+1 query 48>48]",
    );
    let h = |ms: f64, code: u16| {
        request(|r| {
            r.php(50.0);
            let s = r.http("https://api.test/v1/x", ms, Some(code));
            if code >= 400 {
                r.fail(s, "500");
            }
            r.php(50.0);
        })
    };
    check(
        "21 slow http 420 -> 190",
        &h(420.0, 200),
        &h(190.0, 200),
        "230 ms faster. Slow HTTP call is gone. [Gone Slow HTTP call 420>190]",
    );
    check(
        "22 slow http now fails fast",
        &h(420.0, 200),
        &h(20.0, 500),
        "This request has an error that the pinned one doesn’t. Both have status 200. [New! Failed HTTP call ->20]",
    );
    let tiny = request(|r| {
        r.php(9.0);
        r.query("select 1 from `a`", 1.0);
    });
    let huge = request(|r| {
        r.php(100.0);
        lp(r, 200, &[(A, 45.0)]);
        r.php(900.0);
    });
    check(
        "23 10 ms -> 10 s",
        &tiny,
        &huge,
        "10.09 s slower. 3 new findings. [New! N+1 query ->9000, New Unexplained PHP time ->900, New Unexplained PHP time ->100]",
    );
    check(
        "24 10 s -> 10 ms",
        &huge,
        &tiny,
        "10.09 s faster. 3 findings are gone. [Gone N+1 query 9000>-, Gone Unexplained PHP time 900>-, Gone Unexplained PHP time 100>-]",
    );
    check(
        "25 same",
        &n(40, 3.0),
        &n(40, 3.0),
        "About as fast. The same findings as before. [Same N+1 query 120>120]",
    );
    let err = |m: &'static str| {
        let mut r = request(|r| {
            r.php(30.0);
            let q = r.query("select * from `nope`", 1.0);
            r.fail(q, m);
            r.php(100.0);
        });
        r.status = 500;
        r
    };
    check(
        "26 error with another id in its message",
        &err("No query results for model [Post] 41"),
        &err("No query results for model [Post] 42"),
        "About as fast. The same findings as before. [Same Error 0>0, Same Unexplained PHP time 100>100]",
    );
    let inn = |k: usize| {
        request(|r| {
            r.php(30.0);
            let q = format!("select * from `t` where `id` in ({})", vec!["?"; k].join(", "));
            r.query(&q, 80.0);
        })
    };
    check(
        "27 IN list of 3 -> 5",
        &inn(3),
        &inn(5),
        "About as fast. The same findings as before. [Same Slow query 80>80]",
    );
    check(
        "28 dup query 2x120 -> 1",
        &request(|r| {
            r.php(30.0);
            r.query("select count(*) from `b`", 40.0);
            r.php(1.0);
            r.query("select count(*) from `b`", 40.0);
        }),
        &request(|r| {
            r.php(30.0);
            r.query("select count(*) from `b`", 40.0);
            r.php(1.0);
        }),
        "40 ms faster. Duplicate query is gone. [Gone Duplicate query 80>40]",
    );
    check(
        "29 repeated loop 60x: threshold share, 80 -> 101 (26%, 21 ms)",
        &n(40, 2.0),
        &n(40, 2.525),
        "21 ms slower. N+1 query got worse. [Worse N+1 query 80>101]",
    );
    check(
        "30 unchanged findings, PHP got 200 ms slower in small pieces",
        &request(|r| {
            for _ in 0..10 {
                r.php(20.0);
                r.query("select 2 from `q1`", 1.0);
                r.query(A, 0.1);
            }
        }),
        &request(|r| {
            for _ in 0..10 {
                r.php(40.0);
                r.query("select 2 from `q1`", 1.0);
                r.query(A, 0.1);
            }
        }),
        "200 ms slower. The same findings as before. [Same N+1 query 11>11]",
    );

    let long = |ms: f64| {
        let mut r = request(|r| {
            r.php(30.0);
            r.template("_components/very/deeply/nested/folder/structure/that/goes/on/product-configurator-option-group-with-a-long-name.twig", |r| { r.php(ms); lp(r, 30, &[("select * from `a_very_long_table_name_for_product_configurator_option_group_translations` where `id` = ?", 4.0)]); });
            r.http(
                "https://a-very-long-subdomain-name.of-some-external-service.example.com/api/v1/x",
                300.0,
                Some(200),
            );
        });
        r.path = "/nl/producten/categorie/een-heel-erg-lange-categorienaam/subcategorie/nog-een-lange-naam/product-12345678/configurator-ünïcode-日本語".into();
        r
    };
    check(
        "31 long",
        &long(90.0),
        &long(300.0),
        "210 ms slower. Slow template got worse. [Worse! Slow template 105>315, Same Slow HTTP call 300>300, Same N+1 query 120>120]",
    );
    let mut other = long(90.0);
    other.path =
        "/en/another/very/long/path/that/does/not/match/the/pinned/one/at/all/because/it/is/another/page/of/the/site"
            .into();
    check(
        "32 other long",
        &long(90.0),
        &other,
        "About as fast. The same findings as before. [Same Slow HTTP call 300>300, Same N+1 query 120>120, Same Slow template 105>105]",
    );
    check(
        "33 twenty findings",
        &request(|r| {
            for i in 0..20 {
                r.query(&format!("select * from `t{i}`"), 60.0);
            }
        }),
        &request(|r| {
            for i in 0..20 {
                r.query(&format!("select * from `u{i}`"), 60.0);
            }
        }),
        "About as fast. 20 findings are gone. 20 new findings. [20 × Gone Slow query 60>-, 20 × New Slow query ->60]",
    );
    let mut post = n(40, 3.0);
    post.method = "POST";
    check(
        "34 post",
        &n(40, 3.0),
        &post,
        "About as fast. The same findings as before. [Same N+1 query 120>120]",
    );
    check(
        "41 slow http 198 -> 203 ms, nothing changed",
        &h(198.0, 200),
        &h(203.0, 200),
        "About as fast. The same findings as before. [Same Slow HTTP call 198>203]",
    );
    check(
        "42 PHP gap 98 -> 103 ms, nothing changed",
        &gap3(98.0),
        &gap3(103.0),
        "About as fast. The same findings as before. [Same Unexplained PHP time 98>103]",
    );
    check(
        "43 loop of 9 -> 10 (one post more)",
        &n(9, 12.0),
        &n(10, 12.0),
        "About as fast. The same findings as before. [Same N+1 query 108>120]",
    );
    check(
        "44 one 302 more: 200 -> 200 but short",
        &full(200),
        &empty(200),
        "322 ms faster. N+1 query is gone. [Gone N+1 query 200>-]",
    );
}
fn gap3(ms: f64) -> Request {
    request(|r| {
        r.php(5.0);
        r.query("select * from `posts`", 2.0);
        r.php(ms);
        r.query("select * from `menu`", 1.0);
        r.php(3.0);
    })
}

#[test]
fn second_round() {
    let q = |sql: &'static str, n: usize, ms: f64| {
        request(|r| {
            r.php(30.0);
            lp(r, n, &[(sql, ms)]);
            r.php(60.0);
        })
    };
    let slow = |ms: f64| {
        request(|r| {
            r.php(60.0);
            r.query("select * from `orders` order by `x`", ms);
            r.php(60.0);
        })
    };
    let t = |ms: f64| {
        request(|r| {
            r.php(20.0);
            r.template("page.twig", |r| r.php(ms));
            r.php(20.0);
        })
    };
    check(
        "50 slow query 52 -> 37 (15 ms less)",
        &slow(52.0),
        &slow(37.0),
        "About as fast. The same findings as before. [Same Slow query 52>37]",
    );
    check(
        "51 slow query 37 -> 52",
        &slow(37.0),
        &slow(52.0),
        "About as fast. The same findings as before. [Same Slow query 37>52]",
    );
    check(
        "52 slow template 50 -> 37",
        &t(50.0),
        &t(37.0),
        "About as fast. The same findings as before. [Same Slow template 50>37]",
    );
    let http = |ms: f64| {
        request(|r| {
            r.php(50.0);
            r.http("https://api.test/v1/x", ms, Some(200));
        })
    };
    check(
        "53 http 205 -> 149",
        &http(205.0),
        &http(149.0),
        "56 ms faster. Slow HTTP call got better. [Better Slow HTTP call 205>149]",
    );
    let renders = |n: usize| {
        request(|r| {
            r.php(20.0);
            for _ in 0..n {
                r.template("card.twig", |r| r.php(4.0));
            }
        })
    };
    check(
        "54 renders 20 -> 14, 80 -> 56 ms",
        &renders(20),
        &renders(14),
        "24 ms faster. Slow template got better. [Better Slow template 80>56]",
    );
    check(
        "55 loop 11x8 -> 5x8",
        &q(A, 11, 8.0),
        &q(A, 5, 8.0),
        "51 ms faster. N+1 query is gone. [Gone N+1 query 88>40]",
    );
    check(
        "56 loop 40x5 -> 7x10 (70 of 200 ms, 7 runs)",
        &q(A, 40, 5.0),
        &q(A, 7, 10.0),
        "146 ms faster. N+1 query is gone. [Gone N+1 query 200>70]",
    );
    let fatal = |bad: bool| {
        let mut r = request(|r| {
            r.php(30.0);
            if !bad {
                lp(r, 40, &[(A, 5.0)]);
                r.php(80.0);
            } else {
                let x = r.query("select * from `nope`", 1.0);
                r.fail(x, "SQLSTATE[42S02]: Base table or view not found");
            }
        });
        r.status = 200;
        r
    };
    check(
        "57 page breaks off with an error but status 200",
        &fatal(false),
        &fatal(true),
        "This request has an error that the pinned one doesn’t. Both have status 200. [New! Error ->0]",
    );
    let five = |early: bool, m: &'static str| {
        let mut r = request(|r| {
            r.php(30.0);
            if !early {
                lp(r, 40, &[(A, 5.0)]);
            }
            let x = r.query("select * from `nope`", 1.0);
            r.fail(x, m);
        });
        r.status = 500;
        r
    };
    check(
        "58 both 500, now another error and earlier",
        &five(false, "Undefined variable a"),
        &five(true, "Class Foo not found"),
        "This request has another error than the pinned one. Both have status 500. [New! Error ->0]",
    );
    check(
        "59 both 500, unknown column title -> unknown column name",
        &five(false, "SQLSTATE[42S22]: Column not found: 1054 Unknown column 'title'"),
        &five(false, "SQLSTATE[42S22]: Column not found: 1054 Unknown column 'name'"),
        "This request has another error than the pinned one. Both have status 500. [New! Error ->0]",
    );
    check(
        "60 different loop on the same table: fixed one, new one",
        &q("select * from `posts` where `author_id` = ?", 40, 5.0),
        &q(
            "select count(*) from `posts` where `category_id` = ? and `x` = ?",
            60,
            5.0,
        ),
        "110 ms slower. N+1 query got worse. [Worse! N+1 query 200>300]",
    );
    let swap = |second: &'static str| {
        request(|r| {
            r.php(20.0);
            lp(r, 30, &[(A, 6.0), (second, 1.0)]);
            r.php(20.0);
        })
    };
    let swap2 = request(|r| {
        r.php(20.0);
        lp(r, 30, &[(B, 1.0), ("select * from `prices` where `id` = ?", 6.0)]);
        r.php(20.0);
    });
    check(
        "61 loop {authors 180, tags 30}: authors fixed, prices 180 new in the same loop",
        &swap(B),
        &swap2,
        "About as fast. The same findings as before. [Same N+1 query 210>210]",
    );
    let chunk = |form: &'static str, n: usize| q(form, n, 5.0);
    check(
        "62 `id` = ? becomes `id` in (?) 40x",
        &chunk(A, 40),
        &chunk("select * from `authors` where `id` in (?)", 40),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    check(
        "63 exists() in a loop, one condition added",
        &chunk("select exists(select * from `likes` where `post` = ?) as `exists`", 40),
        &chunk(
            "select exists(select * from `likes` where `post` = ? and `x` = ?) as `exists`",
            40,
        ),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    let craft = |extra: &str| {
        let s = format!(
            "SELECT `elements`.`id` FROM (SELECT `elements`.`id` AS `elementsId` FROM `elements` INNER JOIN `relations` ON x = ? WHERE `relations`.`sourceId` = ?{extra}) `subquery` INNER JOIN `elements` ON `elements`.`id` = `subquery`.`elementsId`"
        );
        request(|r| {
            r.php(30.0);
            for _ in 0..40 {
                r.query(&s, 5.0);
                r.php(0.5);
            }
            r.php(60.0);
        })
    };
    check(
        "64 Craft element query, limit in the subquery",
        &craft(""),
        &craft(" LIMIT 1"),
        "About as fast. The same findings as before. [Same N+1 query 200>200]",
    );
    let craft2 = request(|r| {
        r.php(30.0);
        for _ in 0..8 {
            r.query("SELECT `elements`.`id` FROM (SELECT 1 FROM `elements` WHERE `slug` = ?) `subquery` INNER JOIN `elements` ON a = b", 1.0);
            r.php(0.5);
        }
        r.php(60.0);
    });
    check(
        "65 Craft loop really fixed; 8 other element queries, there before as 7",
        &{
            let mut r = request(|r| {
                r.php(30.0);
                for _ in 0..40 {
                    r.query("SELECT `elements`.`id` FROM (SELECT 2 FROM `elements` WHERE `r` = ?) `subquery` INNER JOIN `elements` ON a = b", 5.0);
                    r.php(0.5);
                }
                for _ in 0..7 {
                    r.query("SELECT `elements`.`id` FROM (SELECT 1 FROM `elements` WHERE `slug` = ?) `subquery` INNER JOIN `elements` ON a = b", 1.0);
                    r.php(0.5);
                }
                r.php(60.0);
            });
            r.status = 200;
            r
        },
        &craft2,
        "219 ms faster. N+1 query is gone. [Gone N+1 query 200>-]",
    );
    let gap = |a: f64, x: &'static str, y: &'static str| {
        request(|r| {
            r.php(5.0);
            r.query(x, 1.0);
            r.php(a);
            r.query(y, 1.0);
            r.php(3.0);
        })
    };
    check(
        "66 PHP gap 400 -> 150, neighbour changed",
        &gap(400.0, "select 1 from `p`", "select 1 from `q`"),
        &gap(150.0, "select 1 from `p`", "select 1 from `z`"),
        "250 ms faster. Unexplained PHP time got better. [Better Unexplained PHP time 400>150]",
    );
    check(
        "67 PHP gap fixed 400 -> 20",
        &gap(400.0, "select 1 from `p`", "select 1 from `q`"),
        &gap(20.0, "select 1 from `p`", "select 1 from `q`"),
        "380 ms faster. Unexplained PHP time is gone. [Gone Unexplained PHP time 400>20]",
    );
    let two = |a: f64, b: f64| {
        request(|r| {
            r.query("select 1 from `p`", 1.0);
            r.php(a);
            r.query("select 1 from `q`", 1.0);
            r.php(b);
            r.query("select 1 from `z`", 1.0);
        })
    };
    check(
        "68 two gaps 300, 200; the first is fixed",
        &two(300.0, 200.0),
        &two(5.0, 200.0),
        "295 ms faster. Unexplained PHP time got better. [Better Unexplained PHP time 500>200]",
    );
    check(
        "69 one gap fixed, a new one of the same length elsewhere",
        &two(300.0, 5.0),
        &two(5.0, 300.0),
        "About as fast. The same findings as before. [Same Unexplained PHP time 300>300]",
    );
    check(
        "70 gap 150 fixed, slower PHP elsewhere in pieces",
        &two(150.0, 5.0),
        &two(5.0, 90.0),
        "60 ms faster. Unexplained PHP time got better. [Better Unexplained PHP time 150>90]",
    );
    let del = |n: &'static str, ms: f64| {
        request(|r| {
            r.php(30.0);
            r.template("layout.twig", |r| {
                r.php(5.0);
                r.template(n, |r| r.php(ms));
            });
        })
    };
    check(
        "71 slow template 60 removed, an unrelated new one of 900",
        &del("old/teaser.twig", 60.0),
        &del("shop/filters.twig", 900.0),
        "840 ms slower. Slow template is gone. 1 new finding. [Gone Slow template 60>-, New! Slow template ->900]",
    );
    let calls = |v: &[(&'static str, f64)]| {
        request(|r| {
            r.php(50.0);
            for (u, ms) in v {
                r.http(u, *ms, Some(200));
                r.php(1.0);
            }
        })
    };
    check(
        "72 two slow calls /v1/items/1 and /2; one removed",
        &calls(&[
            ("https://api.test/v1/items/1", 300.0),
            ("https://api.test/v1/items/2", 500.0),
        ]),
        &calls(&[("https://api.test/v1/items/1", 300.0)]),
        "501 ms faster. Slow HTTP call got better. [Better Slow HTTP call 800>300]",
    );
    check(
        "73 GraphQL: other query string, slow call to products gone, to orders new",
        &calls(&[("https://api.test/index.php?route=products", 300.0)]),
        &calls(&[("https://api.test/index.php?route=orders", 900.0)]),
        "600 ms slower. Slow HTTP call got worse. [Worse! Slow HTTP call 300>900]",
    );
    check(
        "74 hosts eu1 and eu2",
        &calls(&[("https://eu1.api.test/x", 300.0)]),
        &calls(&[("https://eu2.api.test/x", 300.0)]),
        "About as fast. The same findings as before. [Same Slow HTTP call 300>300]",
    );
    check(
        "75 slow call is now a duplicate-free quick one; another slow one new",
        &calls(&[("https://api.test/a", 300.0)]),
        &calls(&[("https://api.test/b", 300.0)]),
        "About as fast. Slow HTTP call is gone. 1 new finding. [Gone Slow HTTP call 300>-, New! Slow HTTP call ->300]",
    );
    let six = request(|r| {
        r.php(30.0);
        for i in 0..40 {
            r.query(
                &format!(
                    "select * from `authors` where `f{}` = ?",
                    ["a", "b", "c", "d", "e", "f"][i % 6]
                ),
                5.0,
            );
            r.php(0.5);
        }
        r.php(60.0);
    });
    check(
        "76 loop of 40, now 40 in six forms",
        &q(A, 40, 5.0),
        &six,
        "About as fast. N+1 query is gone. [Gone N+1 query 200>-]",
    );
    let ins = |tpl: bool| {
        let mut r = request(|r| {
            r.insights = tpl;
            r.php(20.0);
            r.template("page.twig", |r| {
                lp(r, 40, &[(A, 5.0)]);
            });
            r.php(200.0);
        });
        r.insights = tpl;
        r
    };
    check(
        "77 not measured now; loop and gap both sides",
        &ins(true),
        &ins(false),
        "About as fast. The same findings as before. [Same Unexplained PHP time 200>200, Same N+1 query 200>200]",
    );
    check(
        "78 the other way",
        &ins(false),
        &ins(true),
        "About as fast. The same findings as before. [Same Unexplained PHP time 200>200, Same N+1 query 200>200]",
    );
    let dup = |n: usize, ms: f64| {
        request(|r| {
            r.php(30.0);
            for _ in 0..n {
                r.query("select count(*) from `b`", ms);
                r.php(1.0);
            }
        })
    };
    check(
        "79 duplicate 5x40 -> 2x40",
        &dup(5, 40.0),
        &dup(2, 40.0),
        "123 ms faster. Duplicate query got better. [Better Duplicate query 200>80]",
    );
    check(
        "80 duplicate 2x9 -> 1",
        &dup(2, 9.0),
        &dup(1, 9.0),
        "10 ms faster. Duplicate query is gone. [Gone Duplicate query 18>-]",
    );
    check(
        "81 loop in a slow page, cheaper queries: 40x5 -> 40x0.5",
        &q(A, 40, 5.0),
        &q(A, 40, 0.5),
        "180 ms faster. N+1 query got better. [Better N+1 query 200>20]",
    );
    let files = |n: usize, ms: f64| {
        request(|r| {
            r.php(50.0);
            for i in 0..n / 5 {
                r.lookups(&format!("f{i}"), 5, ms);
            }
        })
    };
    check(
        "82 lookups 400 -> 150, 80 -> 90 ms",
        &files(400, 1.0),
        &files(150, 3.0),
        "About as fast. The same findings as before. [Same Unexplained PHP time 130>140, Same Many file lookups 80>90]",
    );
}
#[test]
fn one_error_after_another() {
    let e = |class: &str, m: &str, stack: &str, status: u16| {
        let mut r = request(|r| {
            r.php(30.0);
            let q = r.query("select * from `nope`", 1.0);
            r.fail(q, m);
            r.edit(q)["events"] = serde_json::json!([{ "name": "exception", "timeUnixNano": common::nanoseconds(1.0), "attributes": common::attributes(&[("exception.type", class.into()), ("exception.message", m.into()), ("exception.stacktrace", stack.into())]) }]);
            r.php(20.0);
        });
        r.status = status;
        r
    };
    let pdo = |m: &str, s: u16| {
        e(
            "Illuminate\\Database\\QueryException",
            m,
            "Illuminate\\Database\\QueryException: x\n\tat Illuminate.Database.Connection.runQueryCallback(Connection.php:829)\n\tat App.Foo(Foo.php:3)",
            s,
        )
    };
    check(
        "90 one SQL error fixed, the next one appears",
        &pdo(
            "SQLSTATE[42S22]: Column not found: 1054 Unknown column 'title' (SQL: select title from posts)",
            500,
        ),
        &pdo(
            "SQLSTATE[42S02]: Base table or view not found: 1146 Table 'db.tags' doesn't exist (SQL: select * from tags)",
            500,
        ),
        "This request has another error than the pinned one. Both have status 500. [New! Error ->0]",
    );
}

#[test]
fn a_loop_on_the_same_craft_table() {
    let el = |cond: &str, n: usize, ms: f64| {
        let s = format!(
            "SELECT `elements`.`id` FROM (SELECT `elements`.`id` FROM `elements` WHERE {cond}) `subquery` INNER JOIN `elements` ON a = b"
        );
        request(|r| {
            r.php(30.0);
            for _ in 0..n {
                r.query(&s, ms);
                r.php(0.5);
            }
            r.php(60.0);
        })
    };
    check(
        "91 Craft: loop on assets of 24 ms fixed, another loop on elements of 800 ms added",
        &el("`assets`.`folderId` = ?", 12, 2.0),
        &el("`entries`.`sectionId` = ? AND `slug` = ?", 100, 8.0),
        "820 ms slower. N+1 query is gone. 1 new finding. [Gone N+1 query 24>-, New! N+1 query ->800]",
    );
}

#[test]
fn third_round() {
    let q = |sql: &'static str, n: usize, ms: f64| {
        request(|r| {
            r.php(30.0);
            lp(r, n, &[(sql, ms)]);
            r.php(60.0);
        })
    };
    check(
        "101 a list of 10 items, now 7: the same loop, 20 ms per query",
        &q(A, 10, 20.0),
        &q(A, 7, 20.0),
        "61 ms faster. N+1 query got better. [Better N+1 query 200>140]",
    );
    check(
        "102 a list of 12 items, now 6, 5 ms per query",
        &q(A, 12, 5.0),
        &q(A, 6, 5.0),
        "33 ms faster. N+1 query got better. [Better N+1 query 60>30]",
    );
    let few = |ms: f64| {
        request(|r| {
            r.php(30.0);
            for _ in 0..5 {
                r.query("select * from `prices` where `x` = ?", ms);
                r.php(10.0);
            }
        })
    };
    check(
        "103 one statement 5x60 -> 5x40",
        &few(60.0),
        &few(40.0),
        "100 ms faster. Slow query got better. [Better Slow query 300>200]",
    );
    let calls = |ms: f64| {
        request(|r| {
            r.php(30.0);
            for i in 0..5 {
                r.http(&format!("https://api.test/stock/{i}"), ms, Some(200));
                r.php(2.0);
            }
        })
    };
    check(
        "104 five calls of 210 -> 152",
        &calls(210.0),
        &calls(152.0),
        "0.29 s faster. Slow HTTP call got better. [Better Slow HTTP call 1050>760]",
    );
    let php = |parts: usize, ms: f64| {
        request(|r| {
            r.query("select 1 from `p`", 1.0);
            for i in 0..parts {
                r.php(ms);
                r.query(&format!("select 1 from `log{i}`"), 1.0);
            }
            r.php(3.0);
        })
    };
    check(
        "105 PHP 400 in one stretch -> 3x92 with queries between",
        &php(1, 400.0),
        &php(3, 92.0),
        "122 ms faster. Unexplained PHP time got better. [Better Unexplained PHP time 400>276]",
    );
    check(
        "106 PHP 400 in one stretch -> 5x58 with queries between",
        &php(1, 400.0),
        &php(5, 58.0),
        "106 ms faster. Unexplained PHP time got better. [Better Unexplained PHP time 400>290]",
    );
    check(
        "107 PHP 400 in one stretch -> 5x78 (really the same)",
        &php(1, 400.0),
        &php(5, 78.0),
        "About as fast. The same findings as before. [Same Unexplained PHP time 400>390]",
    );
    check(
        "108 narrower select makes each query quicker, 40x5 -> 40x2",
        &q(A, 40, 5.0),
        &q("select `id`, `name` from `authors` where `id` = ?", 40, 2.0),
        "120 ms faster. N+1 query is gone. 1 new finding. [Gone N+1 query 200>-, New N+1 query ->80]",
    );
    check(
        "109 the same, 40x5 -> 40x3",
        &q(A, 40, 5.0),
        &q("select `id`, `name` from `authors` where `id` = ?", 40, 3.0),
        "80 ms faster. N+1 query got better. [Better N+1 query 200>120]",
    );
    let t = |split: bool| {
        request(|r| {
            r.php(20.0);
            r.template("page.twig", |r| {
                if split {
                    r.php(2.0);
                    r.template("_a.twig", |r| r.php(44.0));
                    r.template("_b.twig", |r| r.php(44.0));
                } else {
                    r.php(90.0);
                }
            });
        })
    };
    check(
        "110 slow template of 90 split in two partials of 44",
        &t(false),
        &t(true),
        "About as fast. Slow template is gone. [Gone Slow template 90>-]",
    );
}
