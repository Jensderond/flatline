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

// ---------------------------------------------------------------- what the check of these controls found

impl Window {
    fn holds(&mut self, key: Key) {
        self.press(key.clone());
        for _ in 0..4 {
            let mods = Mods::default();
            self.app.repeat_key(KeyEvent { key: key.clone(), mods });
            self.app.frame(0.02);
        }
    }

    fn tab_to(&mut self, key: &str) {
        for _ in 0..30 {
            if self.focused() == key {
                return;
            }
            self.press(Key::Tab);
        }
        panic!("{key} isn't reached");
    }

    /// What appears when the pointer rests on this element, with the keys that do the same at its end.
    fn tooltip(&mut self, key: &str) -> String {
        let (x, y) = self.app.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        self.app.pointer_move(x, y);
        self.wait(1.6);
        let tooltip = self.app.help_tooltip();
        tooltip.map(|(words, _)| words.to_owned()).unwrap_or_default()
    }

    /// The keys that the menu shows beside its items.
    fn keys_in_menu(&self) -> Vec<(String, String)> {
        let names = self.menu().into_iter().map(|(name, _)| name);
        let elements = self.app.elements();
        let key = |name: &String| {
            let item = format!("/item-{name}/");
            let inside = elements.iter().filter(|element| element.path.contains(&item));
            let mut words = inside.filter_map(|element| element.text.clone());
            words.find(|word| word != name && !word.is_empty())
        };
        names.filter_map(|name| Some((name.clone(), key(&name)?))).collect()
    }

    /// `C` or `Shift C`.
    fn press_as_written(&mut self, keys: &str) {
        let key = |name: &str| match name {
            "Enter" => Key::Enter,
            letter => Key::Text(letter.to_lowercase()),
        };
        match keys.strip_prefix("Shift ") {
            Some(letter) => self.press_with_shift(Key::Text(letter.to_owned())),
            None => self.press(key(keys)),
        }
    }
}

#[test]
fn what_a_key_shows_under_the_tabs_is_never_behind_the_drawer() {
    for key in ["v", "n", "t", "d", "f"] {
        let mut window = Window::open(SMALL);
        window.types("rj");
        assert!(window.has("side"));
        window.types(key);
        assert!(!window.has("side"), "{key}");
        let before = window.app.state.finding().map(|finding| finding.id.clone());
        if key == "v" {
            window.press(Key::Escape);
            assert!(!window.has("prompt"));
            window.press(Key::Down);
            assert_ne!(window.app.state.finding().map(|finding| finding.id.clone()), before);
        }
    }
}

#[test]
fn a_key_that_is_held_opens_and_does_nothing_more() {
    for caps_lock in [false, true] {
        let letter = |letter: &str| {
            Key::Text(if caps_lock {
                letter.to_uppercase()
            } else {
                letter.to_owned()
            })
        };
        for (key, opens) in [("?", "overview"), ("s", "menu")] {
            let mut window = Window::open(LARGE);
            window.holds(letter(key));
            assert!(window.has(opens), "{key}");
            window.press(letter(key));
            assert!(!window.has(opens), "{key} once more closes it, caps lock {caps_lock}");
        }
    }
    // Enter on the button that opens the menu doesn't choose in it as well.
    let mut window = Window::open(LARGE);
    window.tab_to("project");
    window.holds(Key::Enter);
    assert!(window.has("menu") && window.wire.borrow().opened.is_empty());
}

#[test]
fn a_menu_is_only_open_when_it_is_on_screen() {
    // The filter hides the selected request.
    let mut window = Window::open(LARGE);
    window.types("/about");
    window.press_with_shift(Key::Function(10));
    window.press(Key::ContextMenu);
    assert!(!window.has("menu"));
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.path(), "/about", "nothing holds new requests up");

    // The selected row was scrolled away.
    for (keys, list) in [("", "findings"), ("t", "trace"), ("r", "requests")] {
        let mut window = Window::open(SMALL);
        window.types(keys);
        let [x, y, ..] = window.rect(list);
        for _ in 0..20 {
            window.app.wheel(x + 40.0, y + 60.0, -400.0);
            window.app.frame(0.02);
        }
        window.wait(0.5);
        window.press(Key::ContextMenu);
        window.wait(0.2);
        let [_, top, _, height] = window.rect("menu");
        assert!(top >= 0.0 && top + height <= SMALL.1, "{list}");
    }
}

#[test]
fn a_menu_stays_inside_the_window() {
    for size in [SMALL, LARGE] {
        let mut window = Window::open(size);
        // Its rows go on to the right edge.
        window.types("t");
        let (mut menus, right, bottom) = (0, size.0 - 3.0, size.1 - 3.0);
        let along = |edge: f32| (0..12).map(move |i| (i as f32 + 0.5) * edge / 12.0);
        let edges = along(size.0)
            .map(|x| (x, bottom))
            .chain(along(size.1).map(|y| (right, y)));
        let middle = along(size.1).map(|y| (size.0 * 0.4, y));
        for (x, y) in edges.chain(middle) {
            window.app.pointer_move(x, y);
            window.app.secondary_down(x, y);
            window.app.secondary_up(x, y);
            window.app.frame(0.02);
            window.app.frame(0.02);
            if window.has("menu") {
                let [left, top, width, height] = window.rect("menu");
                let inside = left >= 0.0 && top >= 0.0 && left + width <= size.0 && top + height <= size.1;
                assert!(inside, "{size:?} at {x}, {y}: {left} {top} {width} {height}");
                menus += 1;
                window.press(Key::Escape);
            }
        }
        assert!(menus > 0, "{size:?}");
    }
}

#[test]
fn the_focus_never_jumps_to_the_button_beside_what_went_away() {
    let mut window = Window::open(LARGE);
    for side in [false, true] {
        window.tab_to("side-button");
        window.press(Key::Enter);
        assert_eq!((window.has("side"), window.focused().as_str()), (side, "side-button"));
    }
    for (button, key, list) in [
        ("copy", "t", "trace"),
        ("whole", "t", "trace"),
        ("to-trace", "d", "main"),
    ] {
        let mut window = Window::open(LARGE);
        window.tab_to(button);
        window.types(key);
        let focused = window.focused();
        assert!(
            focused == list || list == "main" && focused.is_empty(),
            "{button} {key}: {focused}"
        );
    }
    let mut window = Window::open(LARGE);
    window.tab_to("copy");
    window.types("t");
    let row = window.words_in("inspector").join(" ");
    window.press(Key::Enter);
    assert!(!window.has("overview") && window.wire.borrow().pins.is_empty());
    assert_ne!(window.words_in("inspector").join(" "), row, "Enter is for the row");
    // On something that stays, the focus stays too.
    let mut window = Window::open(LARGE);
    window.tab_to("pin");
    window.types("t");
    assert_eq!(window.focused(), "pin");
}

#[test]
fn letters_work_on_a_keyboard_without_latin_ones() {
    use rune::PhysicalKeyCode::{KeyC, KeyF, KeyS, KeyT};
    let mut window = Window::open(LARGE);
    let types = |window: &mut Window, letter: &str, code, shift| {
        let mods = Mods {
            shift,
            ..Mods::default()
        };
        let key = Key::Text(letter.to_owned());
        let base = letter.to_lowercase().chars().next();
        window.app.key_with(KeyEvent { key, mods }, code, base);
        window.app.frame(0.02);
        window.app.frame(0.02);
    };
    types(&mut window, "е", KeyT, false);
    assert!(window.has("trace"));
    types(&mut window, "С", KeyC, true);
    assert!(window.copied().unwrap().starts_with("Fix a performance problem"));
    types(&mut window, "а", KeyF, false);
    assert!(window.has("findings"));
    types(&mut window, "ы", KeyS, false);
    assert!(window.has("menu"));
    types(&mut window, "Ы", KeyS, false);
    assert!(!window.has("menu"));
    // A Latin letter counts for what it is, wherever its key is.
    types(&mut window, "t", KeyF, false);
    assert!(window.has("trace"));
}

#[test]
fn the_overview_says_what_each_key_does() {
    let mut window = Window::open(LARGE);
    window.types("?");
    let beside = |name: &str| -> String {
        let mut elements = window.app.elements();
        elements.retain(|element| element.path.contains("overview"));
        let of = |text: &str| elements.iter().find(|element| element.text.as_deref() == Some(text));
        let [x, y, ..] = of(name).unwrap_or_else(|| panic!("{name} is in it")).rect;
        let same_line = elements.iter().filter(|element| (element.rect[1] - y).abs() < 8.0);
        let mut keys: Vec<(f32, String)> = same_line
            .filter(|element| element.rect[0] > x + 1.0 && element.rect[0] < x + 290.0)
            .filter_map(|element| Some((element.rect[0], element.text.clone()?)))
            .collect();
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        keys.into_iter().map(|(_, key)| key).collect::<Vec<_>>().join(" ")
    };
    type Seen = fn(&mut Window) -> bool;
    let lines: [(&str, Seen); 12] = [
        ("Findings", |window| window.has("findings")),
        ("Trace", |window| window.has("trace")),
        ("Compare", |window| window.has("blank")),
        ("Requests", |window| {
            let before = window.on_screen();
            window.press(Key::Down);
            window.on_screen() != before
        }),
        ("Filter requests", |window| window.focused() == "filter"),
        ("Switch project", |window| window.has("menu")),
        ("Copy the prompt, from every tab", |window| {
            window.copied().is_some_and(|copied| copied.starts_with("Fix"))
        }),
        ("Evidence or prompt", |window| window.has("prompt")),
        ("Whole or shortened SQL", |window| {
            window.words_in("whole") == ["Shorten the SQL"]
        }),
        ("Pin or unpin this request", |window| {
            !window.wire.borrow().pins.is_empty()
        }),
        ("Open in Jaeger", |window| !window.app.take_url_requests().is_empty()),
        ("Show or hide requests", |window| !window.has("side")),
    ];
    for (name, happened) in lines {
        let keys = beside(name);
        let mut window = Window::open(LARGE);
        if name == "Findings" {
            window.types("t");
        }
        if name != "Findings" {
            assert!(!happened(&mut window), "{name}");
        }
        window.press_as_written(&keys);
        assert!(happened(&mut window), "{name}: {keys}");
    }
}

#[test]
fn a_menu_and_a_tooltip_name_the_key_that_does_the_same() {
    let mut window = Window::open(LARGE);
    window.types("t");
    window.press(Key::ContextMenu);
    let shown = window.keys_in_menu();
    assert!(shown.len() >= 4, "{shown:?}");
    window.press(Key::Escape);
    for (name, keys) in shown.iter().filter(|(name, _)| name.starts_with("Copy")) {
        window.press(Key::ContextMenu);
        window.click(&format!("item-{name}"));
        let chosen = window.copied();
        window.press_as_written(keys);
        assert!(chosen.is_some() && window.copied() == chosen, "{name}: {keys}");
    }
    for (keys, button, help) in [
        ("t", "copy-prompt", "Copy prompt for Claude Code"),
        ("", "copy", "Copy this finding as a prompt"),
    ] {
        let mut window = Window::open(LARGE);
        window.types(keys);
        let tooltip = window.tooltip(button);
        let written = tooltip.strip_prefix(help).expect(&tooltip).trim().to_owned();
        window.click(button);
        let clicked = window.copied();
        window.press_as_written(&written);
        assert!(clicked.is_some() && window.copied() == clicked, "{button}: {tooltip}");
    }
}

#[test]
fn every_button_says_what_it_does_under_the_pointer() {
    let mut window = Window::open(LARGE);
    for (key, words) in [
        ("pin", "Keep this request to compare with"),
        ("jaeger", "Open this trace in Jaeger"),
        ("keys", "Keyboard shortcuts"),
        ("copy", "Copy this finding as a prompt"),
        ("to-trace", "Mark this finding in the trace"),
    ] {
        let tooltip = window.tooltip(key);
        assert!(tooltip.starts_with(words), "{key}: {tooltip}");
        window.app.pointer_move(700.0, 898.0);
        window.wait(0.5);
    }
}

#[test]
fn the_row_that_the_keys_are_at_has_a_ring() {
    for (keys, list) in [("", "requests"), ("", "findings"), ("t", "trace")] {
        let mut window = Window::open(LARGE);
        window.types(keys);
        let ring = |window: &mut Window| {
            let row = match list {
                "requests" => window.on_screen(),
                "findings" => window.selected().id.clone(),
                _ => {
                    let keys = window.app.elements().into_iter().filter_map(|element| element.key);
                    let mut rows = keys.filter(|key| key.starts_with("row-"));
                    let selected = rows.find(|row| !window.boxes_in(row, 0x4d0e17).is_empty());
                    selected.expect("a row is selected")
                }
            };
            let pixels = window.app.capture_subtree_pixels(&row).expect("it can be painted");
            let (width, rgba) = (pixels.size().0 as usize, pixels.rgba());
            // Along its upper edge.
            let line = &rgba[2 * width * 4..][..width * 4];
            let bone = |p: &[u8]| near(u32::from_be_bytes([0, p[0], p[1], p[2]]), SECOND);
            line.chunks(4).filter(|p| bone(p)).count() * 2 > width
        };
        assert!(!ring(&mut window), "{list} without the focus");
        window.tab_to(list);
        assert!(ring(&mut window), "{list}");
    }
}

#[test]
fn sql_that_is_not_there_cannot_be_copied_and_jaeger_that_is_silent_not_opened() {
    let mut window = Window::open(LARGE);
    let mut lost = same_page(5);
    let query = lost.findings.iter_mut().find(|finding| finding.kind == Kind::SlowQuery);
    let flatline_core::Evidence::Queries(queries) = &mut query.unwrap().evidence else {
        panic!("a slow query has queries")
    };
    queries.statements[0].sql = flatline_core::NOT_RECORDED.into();
    window.arrives(lost);
    window.right_click(&window.id_of(Kind::SlowQuery));
    let names: Vec<String> = window.menu().into_iter().map(|(name, _)| name).collect();
    assert!(names.contains(&"Show in trace".to_owned()) && !names.contains(&"Copy SQL".to_owned()));
    window.press(Key::Escape);

    window.types("o");
    assert_eq!(window.app.take_url_requests().len(), 1);
    window.snapshot.problem = Some(flatline_core::Problem::JaegerSilent);
    window.send();
    window.types("o");
    assert!(window.app.take_url_requests().is_empty());
}

#[test]
fn the_path_is_copied_as_it_is_on_screen() {
    let mut window = Window::open(LARGE);
    let mut searched = same_page(5);
    searched.request.query = Some("page=3&token=***".into());
    window.arrives(searched);
    window.right_click(&window.trace_id(0));
    window.click("item-Copy path");
    let copied = window.copied().unwrap();
    assert_eq!(copied, "/exhibitions?page=3&token=***");
    assert!(window.shows(&copied));
}
