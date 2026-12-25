//! Copying, keys, menus, focus and what a screen reader hears.

use super::*;
use flatline_core::Finding;
use rune::{A11yAuditOptions, CopyError};

/// Screens to look at, as the state and the keys to get there.
const SCREENS: [(&str, &str); 14] = [
    ("", ""),
    ("", "v"),
    ("", "/coll"),
    ("", "s"),
    ("", "?"),
    ("", "b"),
    ("", "r"),
    ("", "t"),
    ("", "te"),
    ("fixed", "dj"),
    ("fixed", "d"),
    ("", "d"),
    ("insights-off", "t"),
    ("tracing-off", ""),
];

fn screen(state: &str, keys: &str, size: (f32, f32)) -> Window {
    let mut window = Window::just_opened(size);
    if !state.is_empty() {
        window.snapshot = super::states::snapshot(state, NOW).unwrap();
        window.send();
    }
    window.wait(1.2);
    window.types(keys);
    window
}

impl Window {
    /// The key of what has the focus.
    fn focused(&self) -> String {
        let mut elements = self.app.elements().into_iter();
        let focused = elements.find(|element| element.focused);
        focused.and_then(|element| element.key).unwrap_or_default()
    }

    fn press_with_shift(&mut self, key: Key) {
        let mods = Mods {
            shift: true,
            ..Mods::default()
        };
        self.app.key(KeyEvent { key, mods });
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn right_click(&mut self, key: &str) {
        let (x, y) = self.app.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        self.app.pointer_move(x, y);
        self.app.secondary_down(x, y);
        self.app.secondary_up(x, y);
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn has(&self, key: &str) -> bool {
        self.app.find(key).is_some()
    }

    fn selected(&self) -> &Finding {
        self.app.state.finding().expect("a finding is selected")
    }

    fn message(&self) -> String {
        let elements = self.app.elements().into_iter();
        let inside = elements.filter(|element| element.path.contains("/toast/"));
        inside.filter_map(|element| element.text).collect()
    }

    /// The names of the items in the menu, and whether they can be chosen.
    fn menu(&self) -> Vec<(String, bool)> {
        let elements = self.app.elements().into_iter();
        let items = elements.filter(|element| element.role == "menuitem");
        items
            .map(|item| (item.accessible_name.unwrap_or_default(), !item.disabled))
            .collect()
    }
}

// ---------------------------------------------------------------- copying

#[test]
fn copies_the_prompt_of_the_finding_by_button_key_and_menu() {
    let mut window = Window::open(LARGE);
    window.click(&window.id_of(Kind::SlowQuery));
    let prompt = window.selected().prompt.clone();
    assert!(prompt.contains("Slow query"));

    window.click("copy");
    assert_eq!(window.message(), "", "it isn't there yet");
    assert_eq!(window.copied().as_ref(), Some(&prompt));
    assert_eq!(window.message(), "Copied the prompt");
    window.types("c");
    assert_eq!(window.copied().as_ref(), Some(&prompt));
    window.press_with_shift(Key::Text("C".into()));
    assert_eq!(window.copied().as_ref(), Some(&prompt));
    window.right_click(&window.id_of(Kind::SlowQuery));
    window.click("item-Copy prompt for Claude Code");
    assert_eq!(window.copied().as_ref(), Some(&prompt));
    window.seconds_pass(3);
    assert_eq!(window.message(), "");
}

#[test]
fn says_so_when_copying_does_not_work() {
    let mut window = Window::open(LARGE);
    window.types("c");
    let copy = window.app.take_copy_request().unwrap();
    let refused = Err(CopyError::Failed("not allowed".into()));
    window.app.complete_copy(copy.id().unwrap(), refused);
    window.app.frame(0.02);
    window.app.frame(0.02);
    assert_eq!(window.message(), "Copying didn’t work");
}

#[test]
fn the_trace_copies_the_sql_of_a_row_and_the_prompt_of_its_finding() {
    let mut window = Window::open(SMALL);
    let prompt = window.selected().prompt.clone();
    window.types("t");
    window.types("c");
    let sql = window.copied().unwrap();
    assert!(sql.starts_with("SELECT `elements`.`id`"), "{sql}");
    assert_eq!(window.message(), "Copied the SQL");
    window.press_with_shift(Key::Text("C".into()));
    assert_eq!(window.copied().as_ref(), Some(&prompt));
    window.click("copy-prompt");
    assert_eq!(window.copied().as_ref(), Some(&prompt));

    window.press(Key::ContextMenu);
    let names: Vec<String> = window.menu().into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        ["Unfold", "Copy SQL", "Copy prompt for Claude Code", "Open in Jaeger"]
    );
    window.click("item-Copy prompt for Claude Code");
    assert_eq!(window.copied().as_ref(), Some(&prompt));

    // The request itself has no SQL.
    window.press(Key::Home);
    window.types("c");
    assert_eq!(window.copied().as_ref(), Some(&prompt));

    // Not opened from a finding: then nothing is marked.
    let mut window = Window::open(SMALL);
    window.types("dt");
    assert!(!window.has("copy-prompt"));
    window.press_with_shift(Key::Text("C".into()));
    assert_eq!(window.copied(), None);
}

#[test]
fn the_comparison_copies_what_is_still_there() {
    let mut window = screen("fixed", "d", LARGE);
    window.types("c");
    assert_eq!(window.copied(), None);
    assert_eq!(window.message(), "Select a finding first");
    window.click("copy-prompt");
    assert_eq!(window.copied(), None, "the button is off");

    let rows: Vec<String> = {
        let elements = window.app.elements().into_iter();
        let keys = elements.filter_map(|element| element.key);
        keys.filter(|key| key.starts_with("change-")).collect()
    };
    let now = window.app.state.analysis().unwrap().clone();
    let (mut gone, mut there) = (0, 0);
    for row in rows {
        window.right_click(&row);
        let finding = now
            .findings
            .iter()
            .find(|finding| format!("change-{}", finding.id) == row);
        let items = window.menu();
        assert_eq!(items[0], ("Copy prompt for Claude Code".to_owned(), finding.is_some()));
        window.press(Key::Escape);
        window.types("c");
        assert_eq!(window.copied(), finding.map(|finding| finding.prompt.clone()));
        if finding.is_some() {
            window.click("copy-prompt");
            assert_eq!(window.copied(), finding.map(|finding| finding.prompt.clone()));
            there += 1;
        } else {
            assert_eq!(window.message(), "This finding is gone, so there is nothing to fix");
            gone += 1;
        }
    }
    assert!(gone > 0 && there > 0, "{gone} {there}");
}

#[test]
fn the_prompt_can_be_read_first() {
    for size in [SMALL, LARGE] {
        let mut window = Window::open(size);
        let first_line = window.selected().prompt.lines().next().unwrap().to_owned();
        assert!(!window.shows(&first_line));
        window.types("v");
        assert!(window.shows(&first_line) && !window.has("whole"));
        assert!(window.rect("prompt")[1] < size.1 - 150.0, "{:?}", window.rect("prompt"));

        // Reading it goes on when the page is loaded again, and another page only announces itself.
        window.arrives(same_page(5));
        window.arrives(data::about(3, NOW + 9000));
        assert!(window.path() == "/exhibitions" && window.shows(&first_line));
        window.press(Key::Escape);
        assert!(!window.shows(&first_line));
        window.click("Prompt");
        assert!(window.shows(&first_line));
        window.click("Evidence");
        assert!(!window.shows(&first_line));

        // Another request starts with what was measured.
        window.types("vr");
        for _ in 0..2 {
            window.press(Key::Down);
        }
        assert_eq!(window.path(), "/exhibitions/salt-and-steam");
        window.press(Key::Enter);
        assert!(window.has("whole") || window.has("evidence"));
        assert!(!window.has("prompt"));
    }
}

// ---------------------------------------------------------------- keys

#[test]
fn letters_go_to_every_part_whatever_caps_lock_does() {
    let mut window = Window::open(LARGE);
    for (key, there) in [
        ("t", "trace"),
        ("d", "blank"),
        ("F", "findings"),
        ("T", "trace"),
        ("f", "findings"),
    ] {
        window.types(key);
        assert!(window.has(there), "{key}");
    }
    window.types("o");
    assert_eq!(window.app.take_url_requests().len(), 1);
    window.types("?");
    assert!(window.has("overview"));
    window.types("?");
    assert!(!window.has("overview"));
    window.types("b");
    assert!(!window.has("side"));
    window.types("b");

    // Held down, a letter does something once.
    let held = KeyEvent {
        key: Key::Text("b".into()),
        mods: Mods::default(),
    };
    window.app.repeat_key(held);
    window.app.frame(0.02);
    assert!(window.has("side"));

    // With shift or cmd they are something else.
    window.press_with_shift(Key::Text("T".into()));
    window.app.key(KeyEvent {
        key: Key::Command('t'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    window.app.frame(0.02);
    assert!(window.has("findings"));
}

#[test]
fn r_goes_to_the_requests_and_back() {
    for size in [SMALL, LARGE] {
        let mut window = Window::open(size);
        window.types("rj");
        assert_eq!(window.path(), "/exhibitions/salt-and-steam");
        window.types("rj");
        assert_eq!(window.path(), "/exhibitions/salt-and-steam");
        assert_ne!(
            window.app.state.finding().map(|finding| &finding.id),
            window.first().as_ref()
        );
        assert_eq!(window.has("side"), size == LARGE);
    }
}

impl Window {
    /// The first finding of the request on screen, in the order of the list.
    fn first(&self) -> Option<String> {
        let analysis = self.app.state.analysis()?;
        analysis.list().into_iter().find_map(|item| match item {
            flatline_core::ListItem::Finding(finding) => Some(finding.id.clone()),
            flatline_core::ListItem::Group(_) => None,
        })
    }
}

#[test]
fn home_end_and_pages_move_through_every_list() {
    let mut window = Window::open(SMALL);
    window.press(Key::End);
    assert_eq!(window.kind(), Kind::FailedHttpCall);
    window.press(Key::Home);
    assert_eq!(window.kind(), Kind::NPlusOne);

    window.types("r");
    window.press(Key::PageDown);
    let at = |window: &Window| {
        let mut requests = window.snapshot.requests.iter();
        requests
            .position(|request| request.request.trace_id == window.on_screen())
            .unwrap()
    };
    assert!(at(&window) > 3, "{}", at(&window));
    window.press(Key::PageUp);
    assert_eq!(at(&window), 0);
    window.press(Key::End);
    assert_eq!(at(&window), window.snapshot.requests.len() - 1);
    window.press(Key::Home);
    window.press(Key::Enter);

    window.types("t");
    let row = |window: &Window| window.words_in("inspector").join(" ");
    window.press(Key::Home);
    assert!(row(&window).contains("GET /exhibitions"), "{}", row(&window));
    window.press(Key::PageDown);
    let after_a_page = row(&window);
    window.press(Key::Home);
    for _ in 0..7 {
        window.press(Key::Down);
    }
    let rows = (window.rect("trace")[3] / 26.0) as usize - 1;
    for _ in 7..rows {
        window.press(Key::Down);
    }
    assert_eq!(row(&window), after_a_page);
    window.press(Key::End);
    let last = row(&window);
    window.press(Key::Down);
    assert_eq!(row(&window), last);
}

#[test]
fn space_scrolls_the_finding_and_starts_again_at_its_end() {
    let mut window = Window::open(SMALL);
    let detail = format!("detail-{}", window.selected().id);
    let at = |window: &Window| window.app.scroll_offset_f64(&detail).unwrap().1;
    let end = window.app.scroll_max_f64(&detail).unwrap().1;
    let mut seen = vec![at(&window)];
    while *seen.last().unwrap() < end - 2.0 {
        window.types(" ");
        seen.push(at(&window));
        assert!(seen[seen.len() - 1] > seen[seen.len() - 2], "{seen:?}");
    }
    assert!(seen.len() > 2);
    window.types(" ");
    assert_eq!(at(&window), 0.0);
    window.press(Key::PageDown);
    assert_eq!(at(&window), seen[1]);
    window.press_with_shift(Key::Text(" ".into()));
    assert_eq!(at(&window), 0.0);
    assert_eq!(window.kind(), Kind::NPlusOne, "the list stays where it was");
}

#[test]
fn escape_closes_one_thing_at_a_time() {
    let mut window = Window::open(SMALL);
    window.types("vr/coll");
    window.press(Key::Escape);
    assert!(window.has("side") && window.shows("/whats-on"), "first the filter");
    window.press(Key::Escape);
    assert!(!window.has("side") && window.has("prompt"), "then the requests");
    window.press(Key::Escape);
    assert!(!window.has("prompt"), "then the prompt");
    window.types("t");
    window.press(Key::ContextMenu);
    window.press(Key::Escape);
    assert!(!window.has("menu") && window.has("trace"));
    window.types("?");
    window.press(Key::Escape);
    assert!(!window.has("overview") && window.has("trace"));
    window.press(Key::Backspace);
    assert!(window.has("findings"));
}

#[test]
fn the_overview_keeps_other_keys_away() {
    let mut window = Window::open(SMALL);
    window.click("keys");
    window.types("tj");
    window.press(Key::Down);
    window.click("close-overview");
    assert!(!window.has("overview") && window.has("findings"));
    assert_eq!(window.kind(), Kind::NPlusOne);
    window.types("?");
    window.app.pointer_move(10.0, 300.0);
    window.app.pointer_down(10.0, 300.0);
    window.app.pointer_up(10.0, 300.0);
    window.app.frame(0.02);
    window.app.frame(0.02);
    assert!(!window.has("overview"), "a click beside it closes it");
    assert_eq!(window.kind(), Kind::NPlusOne, "and does nothing else");
}

// ---------------------------------------------------------------- menus

#[test]
fn a_right_click_selects_the_row_and_shows_what_can_be_done() {
    let mut window = Window::open(LARGE);
    let names = |window: &Window| -> Vec<String> { window.menu().into_iter().map(|(name, _)| name).collect() };
    window.right_click(&window.id_of(Kind::DuplicateQuery));
    assert_eq!(window.kind(), Kind::DuplicateQuery);
    assert_eq!(
        names(&window),
        ["Copy prompt for Claude Code", "Show in trace", "Copy SQL"]
    );
    window.press(Key::End);
    window.press(Key::Enter);
    assert!(window.copied().unwrap().contains("structureelements"));
    assert!(!window.has("menu"));

    window.right_click(&window.id_of(Kind::NPlusOne));
    window.click("item-Copy path");
    assert_eq!(window.copied().as_deref(), Some("_components/exhibition-card.twig"));
    assert_eq!(window.message(), "Copied _components/exhibition-card.twig");

    let older = window.trace_id(6);
    window.right_click(&older);
    assert_eq!(window.on_screen(), older);
    assert_eq!(names(&window), ["Pin this request", "Open in Jaeger", "Copy path"]);
    window.press(Key::Enter);
    assert_eq!(window.wire.borrow().pins, [Some(older.clone())]);
    window.snapshot.pinned = Some(window.snapshot.requests[6].clone());
    window.send();
    window.right_click(&older);
    assert_eq!(names(&window)[0], "Unpin this request");
    window.press(Key::Escape);
    window.right_click(&window.trace_id(0));
    assert_eq!(
        names(&window)[..2],
        ["Pin this one instead", "Compare with the pinned one"]
    );
    window.press(Key::Down);
    window.press(Key::Enter);
    assert!(window.has("changes"));
    window.right_click(&window.trace_id(2));
    assert_eq!(names(&window), ["Pin this one instead", "Open in Jaeger", "Copy path"]);
}

#[test]
fn the_menu_passes_over_what_is_off_and_waits_with_new_data() {
    let mut window = Window::open(LARGE);
    window.snapshot.problem = Some(flatline_core::Problem::JaegerSilent);
    window.send();
    window.right_click(&window.trace_id(0));
    assert!(window.menu().contains(&("Open in Jaeger".to_owned(), false)));
    window.press(Key::Down);
    window.press(Key::Enter);
    assert_eq!(window.copied().as_deref(), Some("/exhibitions"));

    // The row that the menu is about must not change under it.
    window.snapshot.problem = None;
    window.send();
    window.right_click(&window.trace_id(0));
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.path(), "/exhibitions");
    window.press(Key::Escape);
    window.app.frame(0.02);
    assert_eq!(window.path(), "/about");
}

#[test]
fn a_click_beside_a_menu_only_closes_it() {
    let mut window = Window::open(LARGE);
    window.types("s");
    assert!(window.has("menu"));
    window.click("project");
    assert!(!window.has("menu"));
    window.types("s");
    window.click(&window.id_of(Kind::SlowQuery));
    assert!(!window.has("menu"));
    assert_eq!(window.kind(), Kind::NPlusOne);
}

// ---------------------------------------------------------------- focus, and screen readers

#[test]
fn tab_reaches_everything_from_left_to_right() {
    let order = |size, state, keys| {
        let mut window = screen(state, keys, size);
        let mut stops: Vec<String> = Vec::new();
        loop {
            window.press(Key::Tab);
            if stops.first() == Some(&window.focused()) {
                return stops.join(" ");
            }
            stops.push(window.focused());
        }
    };
    let side = "side-button project filter requests";
    let bar = "pin jaeger keys";
    assert_eq!(
        order(LARGE, "", ""),
        format!("{side} {bar} Findings findings copy to-trace Evidence whole")
    );
    assert_eq!(
        order(LARGE, "", "t"),
        format!("{side} {bar} Trace back copy-prompt trace whole-text copy-sql fold")
    );
    assert_eq!(
        order(LARGE, "fixed", "d"),
        format!("{side} {bar} Compare unpin changes")
    );
    assert_eq!(
        order(SMALL, "", "d"),
        format!("side-button project {bar} Compare pin-here")
    );
    // What lies under the drawer can't be reached.
    assert_eq!(order(SMALL, "", "r"), side);
    assert_eq!(order(SMALL, "tracing-off", ""), "side-button project keys copy-command");
}

#[test]
fn a_list_has_the_focus_as_a_whole_and_hands_it_to_the_next() {
    let mut window = Window::open(LARGE);
    let tab_to = |window: &mut Window, key: &str| {
        for _ in 0..20 {
            if window.focused() == key {
                return;
            }
            window.press(Key::Tab);
        }
        panic!("{key} isn't reached");
    };
    tab_to(&mut window, "requests");
    window.press(Key::Down);
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");
    window.press(Key::Right);
    assert_eq!(window.focused(), "findings");
    window.press(Key::Down);
    window.press(Key::Enter);
    assert_eq!(window.focused(), "trace");
    window.press(Key::Escape);
    assert_eq!(window.focused(), "findings");
    window.press(Key::Left);
    assert_eq!(window.focused(), "requests");

    // On a tab, left and right choose another one, and up and down stay with the list.
    tab_to(&mut window, "Findings");
    window.press(Key::Right);
    assert!(window.has("trace") && window.focused() == "Trace");
    window.press(Key::Left);
    let before = window.selected().id.clone();
    window.press(Key::Down);
    assert_ne!(window.selected().id, before);

    // From the requests on, the arrow keys are for the list again when the focus gets there.
    for (button, key) in [("Findings", Key::Up), ("to-trace", Key::Down)] {
        tab_to(&mut window, "requests");
        tab_to(&mut window, button);
        let (page, before) = (window.on_screen(), window.selected().id.clone());
        window.press(key);
        assert_eq!(window.on_screen(), page, "{button}");
        assert_ne!(window.selected().id, before, "{button} {}", window.focused());
    }

    // A button does what it says, and not what the key does elsewhere.
    tab_to(&mut window, "copy");
    window.press(Key::Enter);
    assert!(window.copied().is_some() && window.has("findings"));
    window.press(Key::Text(" ".into()));
    assert!(window.copied().is_some());
}

#[test]
fn after_going_back_the_arrow_keys_are_for_the_findings() {
    let mut window = Window::open(LARGE);
    window.types("t");
    window.press(Key::Home);
    window.press(Key::Left);
    window.click("back");
    let page = window.on_screen();
    window.press(Key::Down);
    assert_eq!(window.on_screen(), page);
}

#[test]
fn a_menu_gives_the_focus_back() {
    let mut window = Window::open(LARGE);
    window.press(Key::Tab);
    window.press(Key::Tab);
    assert_eq!(window.focused(), "project");
    window.press(Key::Enter);
    assert_eq!(window.focused(), "menu");
    window.press(Key::Escape);
    assert_eq!(window.focused(), "project");
}

#[test]
fn the_audit_has_no_remarks_on_any_screen() {
    let mut remarks = Vec::new();
    for size in [SMALL, LARGE] {
        for (state, keys) in SCREENS {
            let mut window = screen(state, keys, size);
            for menu in [false, true] {
                if menu {
                    window.press(Key::ContextMenu);
                }
                for issue in window.app.a11y_audit_with(&A11yAuditOptions::all()) {
                    remarks.push(format!("{state} {keys} {} {menu}: {issue:?}", size.0));
                }
            }
        }
    }
    assert!(remarks.is_empty(), "{} remarks\n{}", remarks.len(), remarks.join("\n"));
}

#[test]
fn a_screen_reader_hears_what_is_on_screen() {
    let window = Window::open(LARGE);
    let named = |role: &str, name: &str| {
        let found = window.app.find_by_role(role, name);
        found.unwrap_or_else(|error| panic!("{error}"))
    };
    named("tab", "Findings 7");
    named("option", "N+1 query 110× elements and 2 more 419 ms");
    named(
        "option",
        "/exhibitions/salt-and-steam 414 ms GET 200 39 queries 3 findings",
    );
    named("button", "Switch project: harbour-museum Craft");
    named("status", "Live");
    // In a list that has the focus, the selected row is the active one.
    let heard = window.app.accessibility_json().to_string();
    for row in [window.on_screen(), window.selected().id.clone()] {
        assert!(heard.contains(&format!(r#""activeDescendant":"{row}""#)), "{heard}");
    }
}

#[test]
fn nothing_moves_by_itself_with_reduced_motion() {
    let wire = Rc::new(RefCell::new(Wire::default()));
    let mut app = flatline_ui::app(Hand(wire.clone())).headless_runtime(LARGE, Env::new(true, 2.0));
    app.set_system_reduced_motion(true);
    let mut window = Window {
        app,
        wire,
        snapshot: data::snapshot(NOW),
    };
    window.send();
    assert!(window.shows("waiting"), "the line is there at once");
}

#[test]
fn a_button_that_leaves_hands_the_focus_to_what_it_opened() {
    for (keys, button, list) in [("t", "back", "findings"), ("", "to-trace", "trace")] {
        let mut window = screen("", keys, LARGE);
        while window.focused() != button {
            window.press(Key::Tab);
        }
        window.press(Key::Enter);
        assert_eq!(window.focused(), list, "{button}");
    }
    let mut window = Window::open(LARGE);
    window.click(&window.trace_id(2));
    while window.focused() != "newest" {
        window.press(Key::Tab);
    }
    window.press(Key::Enter);
    assert_eq!((window.path(), window.focused().as_str()), ("/exhibitions", "findings"));
}

#[test]
fn without_projects_there_is_no_menu() {
    let mut window = screen("docker-off", "", SMALL);
    assert!(window.snapshot.projects.is_empty());
    window.types("s");
    assert!(!window.has("menu"));
    window.types("r");
    assert!(window.has("side"));
}
