//! In a browser: the address bar, Back, the title of the tab, and a server that stops.

use flatline_core::Problem;
use rune::{HistoryAction, HistoryRequest};

use super::*;

const HOST: &str = "http://127.0.0.1:4170";
const OPEN: &str = "harbour-museum";

impl Window {
    /// A tab on this address. Nothing has come in yet.
    fn tab(path: &str) -> Self {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let url = format!("{HOST}{path}");
        let mut app = flatline_ui::app_at(&url, Hand(wire.clone())).headless_runtime(LARGE, Env::new(true, 2.0));
        app.set_current_url(Some(&url));
        app.frame(0.0);
        Self {
            app,
            wire,
            snapshot: data::snapshot(NOW),
        }
    }

    /// What was written to the address bar since the last time.
    fn steps(&mut self) -> Vec<(HistoryAction, String)> {
        let step = |step: HistoryRequest| (step.action, step.url.trim_start_matches(HOST).to_owned());
        self.app.take_history_requests().into_iter().map(step).collect()
    }

    fn address_of(&self, i: usize) -> String {
        format!("/{OPEN}/{}/findings", &self.trace_id(i)[25..])
    }

    fn back_to(&mut self, path: &str) {
        self.app.notify_popstate(&format!("{HOST}{path}"));
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn title(&self) -> String {
        self.app.window_title().unwrap_or_default().to_owned()
    }
}

#[test]
fn the_mac_app_has_no_address() {
    let mut window = Window::open(LARGE);
    window.click(&window.trace_id(2));
    assert!(window.app.take_history_requests().is_empty());
    assert!(!window.shows("Flatline"));
}

#[test]
fn the_address_says_what_is_on_screen_and_back_returns_to_it() {
    let mut window = Window::tab("/");
    assert!(window.steps().is_empty());
    window.send();
    let (first, second) = (window.address_of(0), window.address_of(2));
    assert_eq!(
        window.steps(),
        [(HistoryAction::Replace, first.clone())],
        "no step for Back"
    );
    assert!(
        window.shows("Flatline"),
        "the name stands where the Mac has its buttons"
    );

    window.wait(1.5);
    window.click(&window.trace_id(2));
    assert_eq!(window.steps(), [(HistoryAction::Push, second.clone())]);
    window.back_to(&first);
    assert_eq!(window.on_screen(), window.trace_id(0));
    window.back_to(&second);
    assert_eq!(window.on_screen(), window.trace_id(2));
    assert!(window.steps().is_empty(), "Back and Forward add nothing");
}

#[test]
fn passing_requests_with_the_arrow_keys_is_one_step_for_back() {
    let mut window = Window::tab("/");
    window.send();
    window.wait(1.5);
    window.steps();
    window.press(Key::Left);
    for _ in 0..4 {
        window.press(Key::Down);
    }
    let steps = window.steps();
    let pushed = steps.iter().filter(|(action, _)| *action == HistoryAction::Push);
    assert_eq!(pushed.count(), 1, "{steps:?}");
    assert_eq!(steps.last().unwrap().1, window.address_of(4));
}

#[test]
fn a_request_that_comes_in_by_itself_is_no_step_for_back() {
    let mut window = Window::tab("/");
    window.send();
    window.wait(1.5);
    window.steps();
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.steps(), [(HistoryAction::Replace, window.address_of(0))]);
}

#[test]
fn a_page_that_is_loaded_again_opens_the_same_request() {
    let address = Window::tab("/");
    let older = address.address_of(3);
    let mut window = Window::tab(&older);
    assert_eq!(window.wire.borrow().opened, [OPEN], "asked for before anything came in");
    assert!(window.shows("Opening harbour-museum"));
    assert!(window.steps().is_empty(), "the address stays while it waits");
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(3));
    assert!(window.steps().is_empty());
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.on_screen(), window.trace_id(4), "an older one was chosen");
    assert!(window.steps().is_empty());
}

#[test]
fn an_address_of_a_request_that_is_gone_says_so_and_offers_the_newest() {
    let gone = "/harbour-museum/fffffff/trace";
    for by_key in [true, false] {
        let mut window = Window::tab(gone);
        window.send();
        assert!(window.shows("This request isn’t there any more") && window.shows("Live"));
        assert!(window.steps().is_empty(), "the address stays");
        assert_eq!(window.title(), "Flatline");
        // A page that comes in doesn't take the message away.
        window.arrives(data::about(3, NOW + 1000));
        assert!(window.shows("This request isn’t there any more"));
        assert!(window.steps().is_empty());
        window.wait(1.5);
        if by_key {
            window.press(Key::Text("n".into()));
        } else {
            window.click("show-newest");
        }
        assert_eq!(window.on_screen(), window.trace_id(0));
        let newest = window.address_of(0).replace("findings", "trace");
        assert_eq!(window.steps(), [(HistoryAction::Push, newest)], "in the same view");
        assert!(!window.shows("isn’t there any more"));
    }
    // Another one from the list, and one that turns up after all.
    let mut window = Window::tab(gone);
    window.send();
    window.click(&window.trace_id(2));
    assert_eq!(window.on_screen(), window.trace_id(2));
    assert!(window.steps()[0].1.ends_with("/trace"));
    let mut window = Window::tab(&Window::tab("/").address_of(0).replace("findings", "compare"));
    let late = window.snapshot.requests.remove(0);
    window.send();
    assert!(window.shows("This request isn’t there any more"));
    window.snapshot.requests.insert(0, late);
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(0));
    assert!(window.steps().is_empty());
}

#[test]
fn back_to_a_request_that_is_gone_says_so() {
    let mut window = Window::tab("/");
    window.send();
    window.wait(1.5);
    window.back_to("/harbour-museum/fffffff/findings");
    assert!(window.shows("This request isn’t there any more"));
    window.back_to(&window.address_of(1));
    assert_eq!(window.on_screen(), window.trace_id(1));
}

#[test]
fn an_address_of_a_project_that_does_not_run_waits_for_it() {
    let older = Window::tab("/").address_of(3).replace("findings", "trace");
    for (problem, title) in [
        (Problem::ProjectStopped, "harbour-museum isn’t running"),
        (Problem::UnknownProject, "There is no project called harbour-museum"),
    ] {
        let mut window = Window::tab(&older);
        let there = window.snapshot.clone();
        window.snapshot.requests.clear();
        window.snapshot.problem = Some(problem);
        window.send();
        assert!(window.shows(title), "{problem:?}");
        assert_eq!(window.shows("ddev start"), problem == Problem::ProjectStopped);
        assert!(window.steps().is_empty());
        // It starts, first without its requests.
        window.snapshot.problem = Some(Problem::NoRequests);
        window.send();
        assert!(window.steps().is_empty());
        window.snapshot = there;
        window.send();
        assert_eq!(window.on_screen(), window.trace_id(3));
        assert!(window.steps().is_empty());
    }
}

#[test]
fn an_address_waits_for_docker() {
    let older = Window::tab("/").address_of(3);
    let mut window = Window::tab(&older);
    let there = std::mem::replace(
        &mut window.snapshot,
        Snapshot {
            problem: Some(Problem::DockerOff),
            ..Snapshot::default()
        },
    );
    window.send();
    assert!(window.shows("Docker isn’t running"));
    window.snapshot = there;
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(3));
    assert!(window.steps().is_empty());
}

#[test]
fn another_project_is_a_step_and_back_asks_for_the_first() {
    let mut window = Window::tab("/");
    window.send();
    window.wait(1.5);
    let first = window.address_of(2);
    window.click(&window.trace_id(2));
    window.wait(1.5);
    window.steps();
    window.click("project");
    window.click("project-loom-and-thread");
    assert_eq!(window.steps(), [(HistoryAction::Push, "/loom-and-thread".to_owned())]);
    assert_eq!(window.title(), "Flatline");
    window.back_to(&first);
    assert_eq!(window.wire.borrow().opened, ["loom-and-thread", OPEN]);
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(2));
    assert!(window.steps().is_empty());
}

#[test]
fn a_project_chosen_while_the_address_waits_wins() {
    let older = Window::tab("/").address_of(3);
    let mut window = Window::tab(&older);
    window.snapshot.requests.clear();
    window.snapshot.open = None;
    window.send();
    window.click("project");
    window.click("project-loom-and-thread");
    window.snapshot = data::snapshot(NOW);
    window.snapshot.open = Some("loom-and-thread".to_owned());
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(0));
}

#[test]
fn the_tab_is_named_after_the_page() {
    let mut window = Window::tab("/");
    assert_eq!(window.title(), "Flatline");
    window.send();
    assert_eq!(window.title(), "1.73 s, harbour-museum", "never the path");
    window.arrives(data::about(3, NOW + 1000));
    assert!(window.title().ends_with(" ms, harbour-museum"), "{}", window.title());
    window.snapshot = Snapshot {
        problem: Some(Problem::NoProjects),
        ..Snapshot::default()
    };
    window.send();
    assert_eq!(window.title(), "Flatline");
}

#[test]
fn a_server_that_stops_leaves_the_last_data_marked_old() {
    for (host, command) in [
        (HOST, "flatline web --no-open"),
        ("http://127.0.0.1:4444", "flatline web --no-open --port 4444"),
    ] {
        for size in [SMALL, LARGE] {
            let mut window = Window::tab("/");
            window.app = flatline_ui::app_at(&format!("{host}/"), Hand(window.wire.clone()))
                .headless_runtime(size, Env::new(true, 2.0));
            window.send();
            window.wait(1.2);
            let before = window.on_screen();
            window.snapshot.problem = Some(Problem::ServerStopped);
            window.send();
            assert!(window.snapshot.is_old());
            assert_eq!(window.on_screen(), before);
            assert_eq!(window.words_in("banner")[0], "Flatline server stopped");
            assert!(window.shows(command) && window.shows("Not live"));
            window.click("copy-command");
            let copied = window.app.take_copy_request();
            assert_eq!(copied.unwrap().content().text(), command);

            // It is back.
            window.snapshot.problem = None;
            window.send();
            assert!(window.app.find("banner").is_none() && window.shows("Live"));
        }
    }
    // Before anything came in.
    let mut window = Window::tab("/");
    window.snapshot = Snapshot {
        problem: Some(Problem::ServerStopped),
        ..Snapshot::default()
    };
    window.send();
    assert!(window.shows("Flatline server stopped") && window.shows("flatline web --no-open"));
    window.press(Key::Text("c".into()));
    assert!(window.app.take_copy_request().is_some());
}

#[test]
fn back_closes_what_is_open_over_the_page() {
    for (key, opens) in [(Key::ContextMenu, "menu"), (Key::Text("?".into()), "overview")] {
        let mut window = Window::tab("/");
        window.send();
        window.wait(1.2);
        let before = window.address_of(0);
        window.types("t");
        window.press(key);
        assert!(window.app.find(opens).is_some());
        window.back_to(&before);
        assert!(window.app.find(opens).is_none() && window.app.find("findings").is_some());
        window.arrives(data::about(3, NOW + 1000));
        assert_eq!(window.path(), "/about", "nothing holds new requests up");
    }
}
