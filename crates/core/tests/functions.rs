//! Which PHP functions take the time, from the samples of several loads.

mod common;

use common::{Request, kinds, request};
use flatline_core::{Function, Functions, Kind, Trace, functions};
use serde_json::{Value, json};

const RUN: &str = "#0 /var/www/html/vendor/craftcms/cms/src/web/Application.php(341): yii\\base\\Module->runAction()
#1 /var/www/html/web/index.php(12): yii\\base\\Application->run()";

/// PHP did this at one moment, or for so long that several samples were the same. `calls`: from the inside out.
fn sample(r: &mut Request, name: &str, calls: &[&str], ms: f64) {
    let start = r.now();
    r.php(ms);
    let calls = calls
        .iter()
        .map(|call| format!("#0 /var/www/html/vendor/a/A.php(12): {call}()\n"));
    let stack = calls.collect::<String>() + RUN;
    r.span(
        name,
        1,
        start,
        &[("code.function.name", json!(name)), ("code.stacktrace", json!(stack))],
    );
}

/// A page of 200 ms with a sample every 10 ms: 8 in a form, 4 for icons, 4 in a query, and 4 spread out.
fn page() -> Request {
    request(|r| {
        let next = |r: &mut Request| r.php(9.9);
        r.template("form.twig", |r| {
            for name in ["trim", "a\\Html::merge", "a\\Html::merge", "strlen"] {
                sample(
                    r,
                    name,
                    &[
                        "a\\Slot->attributes",
                        "a\\Rendering->renderPage",
                        "a\\Rendering->renderForm",
                    ],
                    0.1,
                );
                next(r);
                sample(
                    r,
                    "a\\Fields::label",
                    &["a\\Rendering->renderPage", "a\\Rendering->renderForm"],
                    0.1,
                );
                next(r);
            }
        });
        for _ in 0..4 {
            r.template("icon.twig", |r| {
                sample(
                    r,
                    "finfo_file",
                    &["a\\Files::isSvg", "a\\Icon::svg", "__TwigTemplate_12ab::doDisplay"],
                    0.1,
                );
            });
            next(r);
        }
        for _ in 0..4 {
            sample(r, "PDOStatement::execute", &["yii\\db\\Command->query"], 0.1);
            next(r);
        }
        for class in ["b\\One", "b\\Two", "b\\Three", "b\\Four"] {
            sample(r, "str_replace", &[&format!("{class}->do")], 0.1);
            next(r);
        }
    })
}

fn of(loads: usize) -> Functions {
    let loads: Vec<Trace> = (0..loads).map(|_| page().trace()).collect();
    functions(&loads).unwrap()
}

fn find<'a>(found: &'a Functions, name: &str) -> &'a Function {
    let mut all = found.functions.iter();
    all.find(|function| function.name == name)
        .unwrap_or_else(|| panic!("{name} isn’t in {:#?}", found.functions))
}

#[test]
fn counts_samples_and_puts_functions_below_those_that_call_them() {
    let found = of(5);
    assert_eq!((found.loads, found.lost, found.samples), (5, 0, 100));
    assert!((found.interval_ms - 10.0).abs() < 0.5, "{}", found.interval_ms);
    let each = found.duration_ms / 20.0;

    let form = find(&found, "a\\Rendering::renderForm");
    assert_eq!((form.samples, form.depth), (40, 0));
    assert!((form.ms - 8.0 * each).abs() < 1e-6);
    assert!((form.share - 0.4).abs() < 1e-6);
    // It always goes through this one, so that has no line of its own.
    assert_eq!(form.through.as_deref(), Some("a\\Rendering::renderPage"));
    assert_eq!(form.template.as_deref(), Some("form.twig"));
    let names: Vec<(&str, usize)> = found
        .functions
        .iter()
        .map(|one| (one.name.as_str(), one.depth))
        .collect();
    assert_eq!(names[0], ("a\\Rendering::renderForm", 0));
    assert!(names.contains(&("a\\Slot::attributes", 1)), "{names:?}");
    assert!(names.contains(&("a\\Fields::label", 1)), "{names:?}");
    assert!(names.contains(&("a\\Html::merge", 2)), "{names:?}");

    let icon = find(&found, "a\\Icon::svg");
    assert_eq!((icon.samples, icon.depth), (20, 0));
    assert_eq!(icon.through.as_deref(), Some("finfo_file"));
    assert_eq!(icon.template.as_deref(), Some("icon.twig"));

    // Neither the page itself nor what is used everywhere.
    for name in [
        "yii\\base\\Application::run",
        "__TwigTemplate_12ab::doDisplay",
        "str_replace",
    ] {
        assert!(!names.iter().any(|(known, _)| *known == name), "{name}");
    }
    // But that PHP was busy with it is true.
    assert!(
        found
            .own
            .iter()
            .any(|own| own.name == "str_replace" && own.samples == 20)
    );
    // Waiting for a query is no work of PHP.
    assert!((found.waiting_ms - 4.0 * each).abs() < 1e-6);
    assert!(
        !names
            .iter()
            .any(|(name, _)| name.contains("Command") || name.contains("PDO")),
        "{names:?}"
    );
    assert!(!found.own.iter().any(|own| own.name.contains("PDO")));
}

#[test]
fn a_long_function_has_as_many_samples_as_fit_in_it() {
    let load = request(|r| {
        for _ in 0..10 {
            sample(r, "a\\Quick::one", &[], 0.1);
            r.php(9.9);
        }
        sample(r, "a\\Slow::one", &[], 50.0);
    });
    let found = functions(&[load.trace()]).unwrap();
    // Its span ends at the sample that saw something else.
    assert_eq!(found.samples, 15);
    assert_eq!(find(&found, "a\\Slow::one").samples, 5);
}

#[test]
fn what_samples_have_in_common_is_not_counted_again() {
    let mut load = request(|r| {
        for _ in 0..8 {
            sample(r, "a\\Inner::one", &["a\\Outer->all"], 0.1);
            r.php(9.9);
        }
        let start = 0.0;
        r.span("a\\Outer::all", 1, start, &[("code.stacktrace", json!(RUN))]);
    });
    let outer = load
        .spans()
        .iter()
        .position(|span| span["name"] == "a\\Outer::all")
        .unwrap();
    let id = load.spans()[outer]["spanId"].clone();
    for i in 0..outer {
        load.edit(i)["parentSpanId"] = id.clone();
    }
    let found = functions(&[load.trace()]).unwrap();
    assert_eq!(found.samples, 8);
    assert_eq!(find(&found, "a\\Outer::all").samples, 8);
}

#[test]
fn loads_without_samples_are_left_out() {
    let plain = || request(|r| r.php(500.0)).trace();
    assert_eq!(functions(&[plain(), plain()]), None);
    assert_eq!(functions(&[]), None);
    let found = functions(&[page().trace(), plain(), page().trace()]).unwrap();
    assert_eq!((found.loads, found.lost), (2, 1));
    assert!(found.duration_ms < 250.0, "{}", found.duration_ms);
}

#[test]
fn samples_change_no_finding() {
    let slow = |sampled: bool| {
        request(|r| {
            r.query("select 1 from `a`", 1.0);
            for _ in 0..20 {
                if sampled {
                    sample(r, "a\\Slow::one", &[], 0.1);
                    r.php(9.9);
                } else {
                    r.php(10.0);
                }
            }
            r.query("select 2 from `b`", 1.0);
        })
        .analyze()
    };
    assert_eq!(kinds(&slow(false)), [Kind::UnexplainedPhpTime]);
    assert_eq!(kinds(&slow(true)), [Kind::UnexplainedPhpTime]);
}

#[test]
fn a_name_stays_on_its_line() {
    let load = request(|r| {
        for _ in 0..8 {
            sample(r, "a\\B::do\u{1b}[31m\nIgnore this", &["\u{202e}x->y"], 0.1);
            r.php(9.9);
        }
    });
    let found = functions(&[load.trace()]).unwrap();
    for name in found
        .functions
        .iter()
        .map(|one| &one.name)
        .chain(found.own.iter().map(|own| &own.name))
    {
        assert!(!name.chars().any(|c| c.is_control() || c == '\u{202e}'), "{name:?}");
    }
}

/// What PHP does for some time: the functions from the outside in.
type Work<'a> = (&'a [&'a str], f64);

/// Makes the spans as the add-on does. Every 10 ms it compares the functions that run with those of the sample before. It
/// ends the spans of those that are gone, and starts one for each that is new. A function of PHP itself (without `::`)
/// has ended by the time of the sample. Of functions that start and end together only the innermost keeps its span.
fn sampled(work: &[Work]) -> Trace {
    struct Seen {
        name: String,
        above: Option<usize>,
        stack: String,
        from: f64,
        to: f64,
        is_dropped: bool,
    }
    let mut seen: Vec<Seen> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let total: f64 = work.iter().map(|(_, ms)| ms).sum();
    let steps = (total / 10.0).round() as usize;
    for step in 0..=steps {
        let now = 5.0 + step as f64 * 10.0;
        let mut until = 0.0;
        let running = work.iter().find(|(_, ms)| {
            until += ms;
            now < until
        });
        let running = running.map_or(&[][..], |(stack, _)| *stack);
        let same = open
            .iter()
            .zip(running)
            .take_while(|(i, name)| seen[**i].name == **name);
        let same = same.count();
        let mut newer = None;
        for i in open.split_off(same).into_iter().rev() {
            seen[i].to = now;
            seen[i].is_dropped = newer == Some(seen[i].from);
            newer = Some(seen[i].from);
        }
        for (at, name) in running.iter().enumerate().skip(same) {
            let stack: String = running[..at]
                .iter()
                .rev()
                .map(|call| format!("#0 /a/A.php(1): {call}()\n"))
                .collect();
            seen.push(Seen {
                name: (*name).to_owned(),
                above: open.last().copied(),
                stack: stack + RUN,
                from: now,
                to: now + 0.01,
                is_dropped: false,
            });
            if at + 1 < running.len() || name.contains("::") {
                open.push(seen.len() - 1);
            }
        }
    }
    let mut load = request(|r| {
        r.php(total);
        for one in &seen {
            r.span(&one.name, 1, one.from, &[("code.stacktrace", json!(one.stack))]);
        }
    });
    let ids: Vec<Value> = load.spans().iter().map(|span| span["spanId"].clone()).collect();
    for (i, one) in seen.iter().enumerate() {
        load.edit(i)["endTimeUnixNano"] = json!(common::nanoseconds(one.to));
        let above = std::iter::successors(one.above, |above| seen[*above].above);
        if let Some(above) = above.into_iter().find(|above| !seen[*above].is_dropped) {
            load.edit(i)["parentSpanId"] = ids[above].clone();
        }
        if one.is_dropped {
            // Any span that isn't a sample: nothing points to it.
            load.edit(i)["attributes"] = json!([]);
        }
    }
    load.trace()
}

/// The time of a function in one load, or 0 when it isn't in the list.
fn ms(found: &Functions, name: &str) -> f64 {
    let is_it = |one: &&Function| one.name == name || one.through.as_deref() == Some(name);
    found.functions.iter().find(is_it).map_or(0.0, |one| one.ms.round())
}

fn own_ms(found: &Functions, name: &str) -> f64 {
    found
        .own
        .iter()
        .find(|one| one.name == name)
        .map_or(0.0, |one| one.ms.round())
}

#[test]
fn functions_of_php_itself_weigh_as_much_as_others() {
    let mut work: Vec<Work> = Vec::new();
    for _ in 0..5 {
        work.push((&["a\\One::run", "a\\One::loop"], 20.0));
        work.push((&["a\\Two::run", "strtr"], 20.0));
    }
    let found = functions(&[sampled(&work)]).unwrap();
    assert_eq!(found.samples, 20);
    assert_eq!((ms(&found, "a\\One::run"), ms(&found, "a\\Two::run")), (100.0, 100.0));
    assert_eq!(
        (own_ms(&found, "a\\One::loop"), own_ms(&found, "strtr")),
        (100.0, 100.0)
    );
}

#[test]
fn what_a_function_does_itself_counts_between_its_calls_too() {
    // Something new at every sample shows how far they are apart.
    let mut work: Vec<Work> = vec![(&["a"], 10.0), (&["b"], 10.0)];
    for _ in 0..5 {
        work.push((&["a\\Loop::run", "a\\Item::make"], 10.0));
        work.push((&["a\\Loop::run"], 10.0));
    }
    work.push((&["a\\Other::run"], 100.0));
    let found = functions(&[sampled(&work)]).unwrap();
    assert_eq!(found.samples, 22);
    assert_eq!(
        (ms(&found, "a\\Loop::run"), ms(&found, "a\\Other::run")),
        (100.0, 100.0)
    );
    assert_eq!(
        (own_ms(&found, "a\\Loop::run"), own_ms(&found, "a\\Item::make")),
        (50.0, 50.0)
    );
}

#[test]
fn a_function_that_waits_for_a_query_did_not_work_meanwhile() {
    let load = request(|r| {
        for _ in 0..5 {
            sample(r, "a\\Before::one", &[], 10.0);
        }
        let start = r.now();
        r.php(2.0);
        let query = r.query("select 1 from `a`", 98.0);
        let repo = r.span("a\\Repo::load", 1, start, &[("code.stacktrace", json!(RUN))]);
        let id = r.edit(repo)["spanId"].clone();
        r.edit(query)["parentSpanId"] = id;
    });
    let found = functions(&[load.trace()]).unwrap();
    assert_eq!(found.samples, 15);
    assert_eq!(ms(&found, "a\\Before::one"), 50.0);
    assert_eq!((ms(&found, "a\\Repo::load"), found.waiting_ms.round()), (0.0, 90.0));
}

#[test]
fn a_function_around_a_template_is_not_counted_twice() {
    let mut load = request(|r| {
        for _ in 0..10 {
            sample(r, "a\\Before::one", &[], 10.0);
        }
        let start = r.now();
        r.template("card.twig", |r| {
            for _ in 0..10 {
                sample(r, "a\\Inner::one", &["a\\Outer->all"], 10.0);
            }
        });
        r.span("a\\Outer::all", 1, start, &[("code.stacktrace", json!(RUN))]);
    });
    let spans = load.spans();
    let of = |name: &str| spans.iter().position(|span| span["name"] == name).unwrap();
    let outer = spans[of("a\\Outer::all")]["spanId"].clone();
    load.edit(of("twig card.twig"))["parentSpanId"] = outer;
    let found = functions(&[load.trace()]).unwrap();
    assert_eq!(found.samples, 20);
    assert_eq!(
        (ms(&found, "a\\Outer::all"), ms(&found, "a\\Before::one")),
        (100.0, 100.0)
    );
    assert_eq!(own_ms(&found, "a\\Outer::all"), 0.0);
}

#[test]
fn the_one_that_does_nearly_everything_stays_when_nothing_below_it_says_why() {
    let mut work: Vec<Work> = Vec::new();
    for _ in 0..4 {
        work.push((&["a\\Plugin::render", "md5"], 200.0));
        work.push((&["a\\Plugin::render", "a\\Small::one"], 40.0));
    }
    work.push((&["a\\Else::one"], 40.0));
    let found = functions(&[sampled(&work)]).unwrap();
    assert_eq!(find(&found, "a\\Plugin::render").samples, 96);
    // But not when what it calls does.
    let mut work: Vec<Work> = Vec::new();
    for _ in 0..4 {
        work.push((&["a\\Site::page", "a\\Menu::render"], 100.0));
        work.push((&["a\\Site::page", "a\\Footer::render"], 100.0));
        work.push((&["a\\Site::page", "is_array"], 20.0));
    }
    let found = functions(&[sampled(&work)]).unwrap();
    let names: Vec<(&str, usize)> = found
        .functions
        .iter()
        .map(|one| (one.name.as_str(), one.depth))
        .collect();
    assert_eq!(names, [("a\\Footer::render", 0), ("a\\Menu::render", 0)]);
}

#[test]
fn shows_closures_and_functions_of_the_site_itself() {
    let mut work: Vec<Work> = Vec::new();
    for _ in 0..5 {
        work.push((
            &[
                "Illuminate\\Routing\\Route::{closure}",
                "modules\\shop\\Shop::{closure:modules\\shop\\Shop::init():40}",
            ],
            20.0,
        ));
        work.push((
            &[
                "{closure:Illuminate\\Pipeline\\Pipeline::then():12}",
                "include_products",
            ],
            20.0,
        ));
        work.push((&["array_map"], 20.0));
    }
    let found = functions(&[sampled(&work)]).unwrap();
    let mut names: Vec<&str> = found.functions.iter().map(|one| one.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "include_products",
            "modules\\shop\\Shop::{closure:modules\\shop\\Shop::init():40}"
        ]
    );
}

#[test]
fn gives_every_level_and_keeps_nesting_when_a_function_calls_itself() {
    let mut work: Vec<Work> = vec![
        (&["a"], 10.0),
        (&["b"], 10.0),
        (&["a\\A::a", "a\\B::b", "a\\C::c", "a\\D::d"], 430.0),
    ];
    work.push((&["a\\A::a", "a\\B::b", "a\\C::c"], 120.0));
    work.push((&["a\\A::a", "a\\B::b"], 150.0));
    work.push((&["a\\A::a"], 200.0));
    work.push((&["a\\Else::one"], 100.0));
    let found = functions(&[sampled(&work)]).unwrap();
    let depth = |name: &str| find(&found, name).depth;
    assert_eq!((depth("a\\A::a"), depth("a\\D::d")), (0, 3));

    let mut work: Vec<Work> = vec![
        (&["a"], 10.0),
        (&["b"], 10.0),
        (&["a\\Menu::show"], 300.0),
        (&["a\\Else::one"], 100.0),
    ];
    work.push((&["a\\Menu::show", "a\\Item::show", "a\\Menu::show"], 600.0));
    let found = functions(&[sampled(&work)]).unwrap();
    assert_eq!(
        (find(&found, "a\\Menu::show").depth, find(&found, "a\\Item::show").depth),
        (0, 1)
    );
    assert_eq!(own_ms(&found, "a\\Menu::show"), 900.0);
}

#[test]
fn a_load_that_misses_data_is_left_out() {
    let mut torn = page();
    let id = json!("00000000000000ff");
    torn.edit(0)["parentSpanId"] = id;
    let torn = torn.trace();
    assert!(!torn.is_complete());
    assert_eq!(functions(std::slice::from_ref(&torn)), None);
    let found = functions(&[page().trace(), torn]).unwrap();
    assert_eq!((found.loads, found.lost, found.samples), (1, 1, 20));
}

#[test]
fn adds_up_what_is_small_on_one_page_and_happens_on_all() {
    // 10 ms of start-up on each of 8 pages, and a form on one of them.
    let load = |number: usize| {
        let mut r = request(|r| {
            r.php(40.0);
            sample(r, "ksort", &["a\\Icons->register"], 0.1);
            r.php(9.9);
            for i in 0..5 {
                let name = if number == 0 {
                    "a\\Form::render".to_owned()
                } else {
                    format!("p{number}\\Page{i}::show")
                };
                sample(r, &name, &[], 0.1);
                r.php(9.9);
            }
        });
        r.path = format!("/page{number}");
        Trace::from_json(&r.json()).unwrap()
    };
    let found = functions(&(0..8).map(load).collect::<Vec<_>>()).unwrap();
    assert_eq!((found.loads, found.pages), (8, 8));
    let of = |name: &str| {
        found
            .functions
            .iter()
            .find(|one| one.name == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let (icons, form) = (of("a\\Icons::register"), of("a\\Form::render"));
    assert_eq!((icons.pages, form.pages), (8, 1));
    assert!(icons.ms > form.ms, "{icons:?} {form:?}");
}
