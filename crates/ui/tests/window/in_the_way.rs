//! What the window says when something is in the way, old, still coming in or not measured.

use flatline_core::Problem;

use super::*;

const OLD: u32 = 0xa5353f;
const OLD_TILE: u32 = 0x6b1a26;

fn window_in(state: &str, size: (f32, f32)) -> Window {
    let mut window = Window::just_opened(size);
    window.snapshot = states::snapshot(state, now_ms()).expect("there is such a state");
    window.app = flatline_ui::app(Hand(window.wire.clone())).headless_runtime(size, Env::new(true, 2.0));
    window.send();
    window.wait(1.2);
    window
}

#[test]
fn every_state_says_what_is_the_matter() {
    let expected = [
        ("docker-off", "Docker isn’t running", ""),
        ("docker-silent", "Docker doesn’t answer", ""),
        ("no-projects", "No DDEV project is running", "ddev start"),
        ("project-stopped", "tide-tables isn’t running", "ddev start"),
        ("unknown-project", "There is no project called wikki", ""),
        (
            "no-addon",
            "brick-and-beam has no ddev-otel-apm add-on",
            "ddev add-on get Jensderond/ddev-otel-apm",
        ),
        ("php-too-old", "old-lighthouse runs PHP 7.4", ""),
        ("jaeger-off", "Jaeger isn’t running in tide-tables", "ddev restart"),
        ("jaeger-silent", "Jaeger doesn’t answer in tide-tables", "ddev restart"),
        ("tracing-off", "Tracing is off in ferry-times", "ddev apm on"),
        ("no-requests", "No requests yet", ""),
    ];
    for (state, title, command) in expected {
        for size in [SMALL, LARGE] {
            let mut window = window_in(state, size);
            assert!(window.shows(title), "{state}");
            assert!(window.app.find("flat").is_some(), "{state}");
            assert!(!window.shows("Live"), "{state}");
            window.press(Key::Text("c".into()));
            assert_eq!(window.copied().unwrap_or_default(), command, "{state}");
            if !command.is_empty() {
                assert!(window.shows(command) && window.shows("Copied the command"), "{state}");
                window.seconds_pass(3);
                assert!(!window.shows("Copied the command"), "{state}");
                window.click("copy-command");
                assert_eq!(window.copied().as_deref(), Some(command), "{state}");
            }
        }
    }
}

#[test]
fn every_state_fits_in_the_smallest_window() {
    for name in states::NAMES {
        let window = window_in(name, SMALL);
        for key in ["toolbar", "banner", "under-band", "message", "keys", "copy-insights"] {
            let elements = window.app.elements();
            if let Some(element) = elements.iter().find(|element| element.key.as_deref() == Some(key)) {
                let [x, y, width, height] = element.rect;
                assert!(
                    x >= 0.0 && x + width <= SMALL.0 && y + height <= SMALL.1,
                    "{key} of {name}"
                );
            }
        }
    }
}

#[test]
fn without_requests_nothing_is_old() {
    for name in states::NAMES {
        let snapshot = states::snapshot(name, NOW).unwrap();
        let old = name.starts_with("old-") && name != "old-tracing-off";
        assert_eq!(snapshot.is_old(), old, "{name}");
    }
}

#[test]
fn a_long_command_wraps_and_keeps_its_button_in_the_window() {
    for size in [SMALL, LARGE] {
        let window = window_in("no-addon", size);
        let copy = window.rect("copy-command");
        assert!(copy[0] + copy[2] <= size.0, "{size:?} {copy:?}");
    }
}

#[test]
fn installing_takes_two_commands() {
    let mut window = window_in("no-addon", LARGE);
    assert!(window.shows("Then restart the project:"));
    window.click("copy-second");
    assert_eq!(window.copied().as_deref(), Some("ddev restart"));
}

#[test]
fn the_site_can_be_opened_when_there_are_no_requests() {
    let mut window = window_in("no-requests", LARGE);
    assert!(window.shows("Open tide-tables.ddev.site"));
    window.click("site");
    assert_eq!(window.app.take_url_requests(), ["https://tide-tables.ddev.site"]);
}

#[test]
fn while_a_project_opens_nothing_is_said_about_its_requests() {
    let mut window = Window::open(LARGE);
    window.click("project");
    window.click("project-loom-and-thread");
    assert!(window.shows("Opening loom-and-thread") && !window.shows("No requests"));
}

#[test]
fn old_data_stays_with_a_banner_and_without_a_bright_red() {
    let expected = [
        ("old-docker-off", "Docker isn’t running", ""),
        ("old-project-stopped", "Project isn’t running", "ddev start"),
        ("old-jaeger-off", "Jaeger isn’t running", "ddev restart"),
        ("old-jaeger-silent", "Jaeger doesn’t answer", ""),
    ];
    for (state, title, command) in expected {
        for size in [SMALL, LARGE] {
            let mut window = window_in(state, size);
            if size == SMALL {
                window.click("side-button");
            }
            let banner = window.words_in("banner");
            assert_eq!(banner[0], title);
            assert!(
                banner
                    .iter()
                    .any(|words| words.starts_with("This is the last data, from ")),
                "{banner:?}"
            );
            assert!(window.shows("Not live") && window.path() == "/exhibitions");
            // Every red in the window is a dark one, except in the banner.
            let elements = window.app.elements();
            let bright = elements
                .iter()
                .filter(|element| [ACCENT, RED].map(Color::srgb).contains(&element.fill));
            assert_eq!(bright.count(), 1, "{state}");
            assert!(elements.iter().any(|element| element.fill == Color::srgb(OLD_TILE)));
            if size == LARGE {
                let colours = window.beat_at(39.25);
                assert!(colours.contains(&OLD) && !colours.contains(&ACCENT), "{state}");
            }
            assert_eq!(banner.contains(&command.to_owned()), !command.is_empty(), "{banner:?}");
        }
    }
}

#[test]
fn old_data_has_no_way_to_newer_requests_and_leaves_c_to_the_findings() {
    let mut window = window_in("old-project-stopped", LARGE);
    let older = window.trace_id(3);
    window.click(&older);
    assert!(window.app.find("newest").is_none() && window.shows("Not live"));
    window.press(Key::Text("n".into()));
    assert_eq!(window.on_screen(), older);
    window.press(Key::Text("c".into()));
    assert!(
        window
            .copied()
            .is_some_and(|text| text.starts_with("Fix a performance problem"))
    );
    window.snapshot.problem = None;
    window.send();
    assert!(window.shows("3 newer requests"));
}

#[test]
fn old_data_becomes_live_again_by_itself() {
    let mut window = Window::open(LARGE);
    window.press(Key::Down);
    let picked = window.app.state.finding().unwrap().id.clone();
    window.snapshot.problem = Some(Problem::JaegerSilent);
    window.send();
    assert!(window.app.find("banner").is_some());
    window.snapshot.problem = None;
    window.arrives(same_page(5));
    assert!(window.app.find("banner").is_none() && window.shows("Live"));
    assert_eq!(window.on_screen(), window.trace_id(0));
    assert_eq!(window.app.state.finding().unwrap().id, picked);
    assert!(!window.boxes_in("layers", ACCENT).is_empty());
}

#[test]
fn the_banner_moves_the_line_and_what_belongs_to_it() {
    let mut window = Window::open(LARGE);
    let top = |window: &mut Window| {
        let [x, y, width, _] = window.rect("beat");
        window.app.pointer_move(x + width * 0.7, y + 60.0);
        window.wait(0.1);
        (y, window.rect("beat-hair")[1], window.rect("beat-tip")[1])
    };
    let (beat, hair, tip) = top(&mut window);
    assert_eq!(beat, hair);
    window.snapshot.problem = Some(Problem::JaegerSilent);
    window.send();
    assert_eq!(top(&mut window), (beat + 40.0, hair + 40.0, tip + 40.0));
}

#[test]
fn with_tracing_off_the_figures_are_not_old() {
    let mut window = window_in("old-tracing-off", LARGE);
    assert_eq!(window.words_in("banner")[0], "Tracing is off");
    assert!(window.shows("Not live") && !window.shows("last data"));
    assert!(!window.boxes_in("layers", ACCENT).is_empty());
    window.click("copy-command");
    assert_eq!(window.copied().as_deref(), Some("ddev apm on"));
}

#[test]
fn a_project_that_stopped_says_so_in_the_menu() {
    let mut window = window_in("old-project-stopped", LARGE);
    window.click("project");
    assert!(
        window
            .words_in("project-harbour-museum")
            .contains(&"not running".to_owned())
    );
    assert!(
        !window
            .words_in("project-loom-and-thread")
            .contains(&"not running".to_owned())
    );
}

#[test]
fn what_is_coming_in_is_marked_and_promises_nothing() {
    let mut window = window_in("coming-in", LARGE);
    assert!(window.shows("Still coming in") && window.shows("so far") && window.shows("waiting for more"));
    assert!(!window.shows("saves at most"));
    assert_eq!(window.words_in("Files"), ["Files", "not", "in yet"]);
    assert!(!window.shows("Templates and files"), "that isn't known yet");
    // The line ends at four fifths of the width. After it there are dots.
    let base = 239.0 - 24.0;
    let colours = window.beat_at(base - (base - 44.0_f32) * 0.13);
    let rest = &colours[colours.len() * 81 / 100..];
    let dots = rest.chunk_by(|a, b| near(*a, 0xa07a72) == near(*b, 0xa07a72));
    let dots: Vec<usize> = dots.filter(|run| near(run[0], 0xa07a72)).map(<[u32]>::len).collect();
    assert!(dots.len() > 10 && dots.iter().all(|dot| *dot <= 3), "{dots:?}");
    let [x, y, width, _] = window.rect("beat");
    window.app.pointer_move(x + width * 0.9, y + 100.0);
    window.wait(0.1);
    assert!(window.shows("not in yet"));

    let mut whole = data::exhibitions(17, now_ms());
    whole.request.trace_id = window.trace_id(0);
    window.snapshot.requests[0] = Arc::new(whole);
    window.send();
    for words in ["Still coming in", "so far", "waiting for more", "in yet"] {
        assert!(!window.shows(words), "{words}");
    }
    assert!(window.shows("Live") && window.shows("saves at most"));
}

#[test]
fn the_figures_of_a_finding_stay_beside_its_evidence() {
    let window = window_in("coming-in", (1920.0, 1080.0));
    let evidence = window.rect("evidence-top")[0];
    let elements = window.app.elements().into_iter();
    let figure = elements.filter(|element| {
        element
            .text
            .as_ref()
            .is_some_and(|text| text.contains("in this template"))
    });
    let ends: Vec<f32> = figure.map(|element| element.rect[0] + element.rect[2]).collect();
    assert!(
        !ends.is_empty() && ends.iter().all(|end| *end + 20.0 < evidence),
        "{ends:?} and {evidence}"
    );
}

#[test]
fn a_request_that_broke_off_does_not_come_in_for_ever() {
    let window = window_in("broken-off", LARGE);
    assert!(window.shows("Incomplete") && window.shows("nothing more") && window.shows("unknown page"));
    assert!(window.words_in(&window.trace_id(0)).contains(&"incomplete".to_owned()));
    assert!(!window.shows("coming in") && !window.shows("so far") && !window.shows("in yet"));
    assert!(!window.shows("Still"));
    assert_eq!(window.words_in("Files"), ["Files", "not", "received"]);
}

#[test]
fn what_is_not_measured_says_how_to_measure_it() {
    for size in [SMALL, LARGE] {
        let mut window = window_in("insights-off", size);
        assert!(window.shows("Templates and files aren’t measured."));
        assert_eq!(window.words_in("Templates")[1..], ["not", "measured"]);
        assert_eq!(window.words_in("Files")[1..], ["not", "measured"]);
        assert!(!window.shows("template not measured"), "once is enough");
        window.click("copy-insights");
        assert_eq!(window.copied().as_deref(), Some("ddev apm insights on"));
        window.press(Key::Text("m".into()));
        assert_eq!(window.copied().as_deref(), Some("ddev apm insights on"));

        // It is on now, but this request is from before.
        window.snapshot.projects[0].project.insights = true;
        window.send();
        assert!(window.shows("weren’t measured in this request") && window.app.find("copy-insights").is_none());
    }
    let mut window = Window::open(LARGE);
    window.press(Key::Text("m".into()));
    assert!(window.copied().is_none() && !window.shows("measured."));
}

#[test]
fn a_request_without_findings_shows_what_was_checked() {
    let mut window = window_in("no-findings", LARGE);
    let analysis = window.app.state.analysis().unwrap().clone();
    assert_eq!(analysis.checks.len(), 11);
    let words = window.words_in("clean");
    for check in &analysis.checks {
        for cell in [&check.what, &check.limit, &check.this_request] {
            assert!(words.contains(cell), "{cell}");
        }
    }
    let [x, y, width, height] = window.rect("clean");
    assert_eq!((x + width, y + height), LARGE);
    // The line is flat.
    let line = window.beat_at(120.0);
    assert!(!line.iter().any(|colour| near(*colour, ACCENT)));
}

#[test]
fn old_data_says_its_day_when_that_was_another_one() {
    let mut window = window_in("old-jaeger-silent", LARGE);
    let date = |window: &Window| {
        let words = window.words_in("banner").join(" ");
        let (_, date) = words.split_once("from ").expect("it says since when");
        date.split_once(". ").expect("a sentence").0.to_owned()
    };
    window.seconds_pass(3 * 86_400);
    assert!(date(&window).contains(", "), "{}", date(&window));
}

#[test]
fn a_large_page_shows_its_size_and_not_a_time() {
    let mut window = window_in("large-page", LARGE);
    let analysis = window.app.state.analysis().unwrap().clone();
    let finding = analysis.findings.iter().find(|finding| finding.kind == Kind::LargePage);
    let id = finding.unwrap().id.clone();
    window.click(&id);
    assert_eq!(window.words_in(&id), ["Large page", "1.24 MB", "the whole page"]);
    assert!(window.shows("The HTML is 1.24 MB before compression."));
    assert!(window.shows("before compression. The limit is 500 kB."));

    window.press(Key::Text("d".into()));
    assert_eq!(window.words_in("figure-Size"), ["Size", "540 kB", "1.24 MB", "+130%"]);
    let row = window.words_in(&format!("change-{id}"));
    assert_eq!(row, ["worse", "Large page", "the whole page", "540 kB", "1.24 MB"]);
}

#[test]
fn the_size_fits_above_the_bar_in_every_window() {
    for size in [SMALL, (1200.0, 780.0), LARGE, (1900.0, 1100.0)] {
        for state in ["no-findings", "large-page"] {
            let window = window_in(state, size);
            let [_, y, _, height] = window.rect("counts");
            let [_, bar, ..] = window.rect("layers");
            assert!(y + height <= bar, "{state} {size:?}: {} {bar}", y + height);
        }
    }
}
