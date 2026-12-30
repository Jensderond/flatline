//! ⌘ held for the list of projects, and ⌘ with a number.

use std::time::Duration;

use rune::PhysicalInput;

use super::*;

const COMMAND: Mods = Mods {
    cmd: true,
    logo: true,
    shift: false,
    ctrl: false,
    alt: false,
};

impl Window {
    fn holds_keys(&mut self, mods: Mods) {
        self.app.physical_observation(PhysicalInput::Modifiers(mods));
        self.app.frame(0.01);
    }

    fn lets_go(&mut self) {
        self.holds_keys(Mods::default());
    }

    /// As macOS sends it while ⌘ is held.
    fn command(&mut self, letter: char) {
        self.app.key(KeyEvent {
            key: Key::Command(letter),
            mods: COMMAND,
        });
        self.app.frame(0.01);
        self.app.frame(0.01);
    }

    fn has_projects(&self) -> bool {
        self.app.find("menu").is_some()
    }

    /// The project that was asked for, once.
    fn asked(&mut self) -> Option<String> {
        let opened = std::mem::take(&mut self.wire.borrow_mut().opened);
        assert!(opened.len() <= 1, "{opened:?}");
        opened.into_iter().next()
    }

    fn remove_project(&mut self, name: &str) {
        self.snapshot.projects.retain(|listed| listed.project.name != name);
        self.send();
    }

    fn numbers(&self) -> Vec<String> {
        let words = self.words_in("menu").into_iter();
        words.filter(|word| word.starts_with('⌘')).collect()
    }
}

#[test]
fn opens_the_list_after_a_moment_and_closes_it_when_let_go() {
    for size in [LARGE, SMALL] {
        let mut window = Window::open(size);
        window.holds_keys(COMMAND);
        window.wait(0.2);
        assert!(!window.has_projects(), "not yet");
        window.wait(0.2);
        assert_eq!(window.numbers(), ["⌘1", "⌘2", "⌘3", "⌘4", "⌘5", "⌘6"], "{size:?}");
        window.wait(2.0);
        assert!(window.has_projects());
        window.lets_go();
        window.app.frame(0.01);
        assert!(!window.has_projects());
        assert_eq!(window.asked(), None);
    }
}

#[test]
fn a_number_switches_with_and_without_the_list() {
    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.command('2');
    assert_eq!(window.asked().as_deref(), Some("loom-and-thread"));
    window.wait(1.0);
    assert!(!window.has_projects(), "it was used, so the list stays away");
    window.command('3');
    assert_eq!(
        window.asked().as_deref(),
        Some("tide-tables"),
        "and again while it is held"
    );
    window.lets_go();

    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.wait(0.5);
    window.command('4');
    assert_eq!(window.asked().as_deref(), Some("ferry-times"));
    assert!(!window.has_projects());
    window.wait(1.0);
    assert!(!window.has_projects(), "still held, but it is done");
}

#[test]
fn stays_away_when_another_key_comes_first() {
    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.command('c');
    window.wait(1.0);
    assert!(!window.has_projects(), "⌘C");
    window.lets_go();

    // The system and the menu bar took it, so the window only knows that a key was pressed.
    window.wire.borrow_mut().last_key = Some(Duration::from_millis(100));
    window.holds_keys(COMMAND);
    window.wait(1.0);
    assert!(!window.has_projects(), "⌘Tab");
    window.lets_go();
    window.wire.borrow_mut().last_key = Some(Duration::from_secs(9));
    window.holds_keys(COMMAND);
    window.wait(0.4);
    assert!(window.has_projects(), "a key of before doesn't matter");
    window.lets_go();

    // ⌘⇧4 makes a picture of the screen.
    for first in [
        COMMAND,
        Mods {
            shift: true,
            ..Mods::default()
        },
    ] {
        window.holds_keys(first);
        window.holds_keys(Mods { shift: true, ..COMMAND });
        window.wait(1.0);
        assert!(!window.has_projects(), "⌘⇧");
        window.holds_keys(COMMAND);
        window.wait(1.0);
        assert!(!window.has_projects(), "⌘ is what is left of it");
        window.lets_go();
    }
}

#[test]
fn another_key_closes_the_list() {
    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.wait(0.4);
    window.command('k');
    assert!(!window.has_projects());
    window.wait(1.0);
    assert!(!window.has_projects());
}

#[test]
fn leaving_the_window_lets_go() {
    let mut window = Window::open(LARGE);
    window.app.window_focus(true);
    for wait in [0.1, 0.5] {
        window.holds_keys(COMMAND);
        window.wait(wait);
        window.app.window_focus(false);
        window.wait(1.0);
        assert!(!window.has_projects(), "away after {wait}");
        window.app.window_focus(true);
        window.wait(1.0);
        assert!(!window.has_projects(), "and back");
    }
    window.holds_keys(COMMAND);
    window.wait(0.4);
    assert!(window.has_projects(), "it still works");
}

#[test]
fn works_while_a_filter_is_typed() {
    let mut window = Window::open(LARGE);
    window.types("/ab");
    window.holds_keys(COMMAND);
    window.wait(0.4);
    assert!(window.has_projects());
    window.lets_go();
    window.wait(0.1);
    window.types("out");
    assert_eq!(window.on_screen_paths(), ["/about"], "typing goes on where it was");

    window.holds_keys(COMMAND);
    window.command('a');
    window.wait(1.0);
    assert!(!window.has_projects(), "⌘A selects the text");
    window.command('2');
    assert_eq!(window.asked().as_deref(), Some("loom-and-thread"));
}

impl Window {
    fn on_screen_paths(&self) -> Vec<String> {
        let words = self.words_in("requests").into_iter();
        words.filter(|word| word.starts_with('/')).collect()
    }
}

#[test]
fn what_is_open_already_stays() {
    // The overview of shortcuts.
    let mut window = Window::open(LARGE);
    window.types("?");
    window.holds_keys(COMMAND);
    window.wait(1.0);
    assert!(window.app.find("overview").is_some() && !window.has_projects());
    window.command('2');
    assert!(window.app.find("overview").is_none());
    assert_eq!(window.asked().as_deref(), Some("loom-and-thread"));
    window.lets_go();

    // The list, opened by hand.
    let mut window = Window::open(LARGE);
    window.types("s");
    assert_eq!(window.numbers().len(), 6, "it shows the keys too");
    window.holds_keys(COMMAND);
    window.wait(1.0);
    window.lets_go();
    window.app.frame(0.01);
    assert!(window.has_projects());
    window.holds_keys(COMMAND);
    window.command('3');
    assert_eq!(window.asked().as_deref(), Some("tide-tables"));
    assert!(!window.has_projects());
    window.lets_go();

    // The menu of a row.
    let mut window = Window::open(LARGE);
    window.press(Key::ContextMenu);
    let before = window.words_in("menu");
    window.holds_keys(COMMAND);
    window.wait(1.0);
    window.lets_go();
    window.app.frame(0.01);
    assert_eq!(window.words_in("menu"), before);
}

#[test]
fn one_project_leaves_nothing_to_choose() {
    let mut window = Window::open(LARGE);
    window.snapshot.projects.truncate(1);
    window.send();
    window.holds_keys(COMMAND);
    window.wait(1.0);
    assert!(!window.has_projects());
    window.command('1');
    window.command('2');
    assert_eq!(window.asked(), None);
    window.lets_go();
    window.types("s");
    assert!(window.has_projects() && window.numbers().is_empty());
}

#[test]
fn only_the_first_nine_have_a_number() {
    let mut window = Window::open(SMALL);
    let one = window.snapshot.projects[1].clone();
    for i in 0..6 {
        let mut more = one.clone();
        more.project.name = format!("shop-{i}");
        window.snapshot.projects.push(more);
    }
    window.send();
    window.holds_keys(COMMAND);
    window.wait(0.4);
    assert_eq!(window.numbers().len(), 9);
    assert!(window.shows("shop-5"), "the others are there");
    let [_, top, _, height] = window.rect("menu");
    assert!(top + height <= SMALL.1, "all of it fits");
    window.command('9');
    assert_eq!(window.asked().as_deref(), Some("shop-2"));
}

#[test]
fn a_number_stays_with_its_project_while_the_list_is_open() {
    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.wait(0.4);
    // One before it stops, and another one starts.
    window.remove_project("loom-and-thread");
    let mut started = window.snapshot.projects[1].clone();
    started.project.name = "a-new-one".into();
    window.snapshot.projects.insert(0, started);
    window.send();
    assert_eq!(window.numbers(), ["⌘1", "⌘3", "⌘4", "⌘5", "⌘6"]);
    window.command('2');
    assert_eq!(window.asked(), None, "it is gone");
    assert!(window.has_projects(), "so the list stays");
    window.command('3');
    assert_eq!(window.asked().as_deref(), Some("tide-tables"));
    window.lets_go();
    window.command('1');
    assert_eq!(
        window.asked().as_deref(),
        Some("a-new-one"),
        "the next time they count anew"
    );
}

#[test]
fn a_number_held_switches_once() {
    let mut window = Window::open(LARGE);
    window.holds_keys(COMMAND);
    window.command('2');
    for _ in 0..5 {
        window.app.repeat_key(KeyEvent {
            key: Key::Command('2'),
            mods: COMMAND,
        });
        window.app.frame(0.03);
    }
    assert_eq!(window.asked().as_deref(), Some("loom-and-thread"));
}

#[test]
fn a_number_in_the_open_list_works_without_command() {
    let mut window = Window::open(LARGE);
    window.types("s");
    window.types("0");
    assert!(window.has_projects());
    window.types("5");
    assert_eq!(window.asked().as_deref(), Some("brick-and-beam"));
    assert!(!window.has_projects());
}

#[test]
fn a_browser_keeps_command_to_itself() {
    let mut window = Window::open(LARGE);
    let app = flatline_ui::app_at("http://127.0.0.1:4170/", Hand(window.wire.clone()));
    window.app = app.headless_runtime(LARGE, Env::new(true, 2.0));
    window.send();
    window.wait(1.2);
    window.holds_keys(COMMAND);
    window.wait(1.0);
    assert!(!window.has_projects());
    window.command('2');
    assert_eq!(window.asked(), None);
    window.lets_go();
    window.types("s");
    assert!(window.numbers().is_empty(), "no key that doesn't work");
    assert!(window.words_in("menu").contains(&"2".to_owned()));
    window.types("2");
    assert_eq!(window.asked().as_deref(), Some("loom-and-thread"));
    window.types("?");
    assert!(!window.shows("⌘"));
}
