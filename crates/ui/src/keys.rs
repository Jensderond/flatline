//! What every key does, and the overview of them.

use rune::{El, Key, KeyEvent, Keybind, MenuItem, Tx, col, el, row, spacer, text};

use crate::controls::{Look, button, icons, keycap};
use crate::state::{Pane, State};
use crate::tabs::{self, Tab};
use crate::theme::*;
use crate::{compare, copy, follow, pace, side, states, trace};

/// What a key does, and the key.
type Shortcut = (&'static str, &'static [&'static str]);

/// In the order of the overview. No other key goes with ⌘, Ctrl or Alt than ⌘ and a number: those belong to the system,
/// and in a browser that one does too.
const KEYS: [Shortcut; 22] = [
    ("Findings", &["F"]),
    ("Trace", &["T"]),
    ("Compare", &["D"]),
    ("Requests", &["R"]),
    ("Filter requests", &["/"]),
    ("Switch project", &["S"]),
    ("Move", &["↑", "↓"]),
    ("Show in trace, or unfold", &["Enter"]),
    ("Back", &["Esc"]),
    ("Scroll the finding", &["Space"]),
    ("Copy prompt, SQL or command", &["C"]),
    ("Copy the prompt, from every tab", &["Shift", "C"]),
    ("Evidence or prompt", &["V"]),
    ("Whole or shortened SQL", &["E"]),
    ("Pin or unpin this request", &["P"]),
    ("Unpin the pinned request", &["U"]),
    ("Undo pin or unpin", &["Z"]),
    ("Newest request", &["N"]),
    ("Open in Jaeger", &["O"]),
    ("Show or hide requests", &["B"]),
    ("Copy command to measure templates", &["M"]),
    ("These shortcuts", &["?"]),
];
/// After `Switch project`: how to do that at once.
const BY_NUMBER: Shortcut = ("Go to a project, or hold ⌘", &["⌘", "1–9"]);
const BY_NUMBER_IN_BROWSER: Shortcut = ("Go to a project, in that list", &["1–9"]);

impl State {
    /// Every key that no text field took.
    pub(crate) fn key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let mods = event.mods;
        if mods.cmd && self.address.is_none() {
            return self.key_with_command(event, tx);
        }
        if mods.cmd || mods.ctrl || mods.alt {
            return false;
        }
        tx.instant();
        self.settle_step(tx);
        let letter = letter_of(event, tx);
        if self.overview {
            let is_same = letter.as_deref() == Some("?");
            // Held a bit long it stays.
            self.overview = !is_same || tx.key_repeat();
            return is_same;
        }
        if self.menu.is_some() {
            return self.key_in_menu(&event.key, letter.as_deref(), tx);
        }
        let before = self.list();
        let used = match &event.key {
            // A letter does something once, however long it is held.
            Key::Text(text) if text != " " => {
                let letter = letter.unwrap_or_default();
                let shift = mods.shift && letter.chars().all(char::is_alphabetic);
                self.letter(&letter, shift, tx)
            }
            Key::ContextMenu => {
                self.open_menu_below_row();
                true
            }
            Key::Function(10) if mods.shift => {
                self.open_menu_below_row();
                true
            }
            key => self.move_by(key, mods.shift, tx),
        };
        if used {
            self.take_focus_along(before, tx);
        }
        used
    }

    fn letter(&mut self, letter: &str, shift: bool, tx: &mut Tx) -> bool {
        // These move, as in vi, so they repeat.
        let moves = match letter {
            "j" => Some(Key::Down),
            "k" => Some(Key::Up),
            "h" => Some(Key::Left),
            "l" => Some(Key::Right),
            _ => None,
        };
        if let Some(key) = moves.filter(|_| !shift) {
            return self.move_by(&key, false, tx);
        }
        let has_request = self.analysis().is_some();
        match (letter, shift) {
            _ if tx.key_repeat() => {}
            ("c", true) => copy::prompt(self, tx),
            (_, true) => return false,
            ("c", _) => copy::key(self, tx),
            ("f", _) if has_request => tabs::open(self, Tab::Findings),
            ("t", _) if has_request => trace::open(self),
            ("d", _) if has_request => tabs::open(self, Tab::Compare),
            ("r", _) if self.pane == Pane::Requests => self.go_to_main(),
            ("r", _) => self.go_to_requests(),
            ("/", _) => side::go_to_filter(self, tx),
            ("s", _) => self.toggle_projects(),
            ("b", _) => self.toggle_side(tx),
            ("v", _) if has_request => self.show_prompt(!self.prompt, tx),
            ("e", _) if self.tab == Tab::Trace => trace::toggle_text(self, tx),
            ("e", _) => self.whole_sql = !self.whole_sql,
            ("p", _) => compare::pin(self, tx),
            ("u", _) => compare::unpin(self, tx),
            ("z", _) => compare::undo(self, tx),
            ("n", _) => follow::show_newest(self, tx),
            ("o", _) => trace::open_in_jaeger(self, tx),
            ("m", _) => states::copy_insights(self, tx),
            ("?", _) => self.overview = true,
            _ => return false,
        }
        true
    }

    fn move_by(&mut self, key: &Key, shift: bool, tx: &mut Tx) -> bool {
        match key {
            Key::Down => pace::step(self, 1, tx),
            Key::Up => pace::step(self, -1, tx),
            Key::Home => self.step(isize::MIN, tx),
            Key::End => self.step(isize::MAX, tx),
            Key::PageDown => self.page(1, tx),
            Key::PageUp => self.page(-1, tx),
            // From the end a finding starts again at its top.
            Key::Text(_) if !shift && self.finding_is_at_its_end() => self.scroll_finding_to(0.0, tx),
            Key::Text(_) => self.page(if shift { -1 } else { 1 }, tx),
            Key::Left => {
                let in_trace = self.pane == Pane::Main && self.tab == Tab::Trace;
                if !(in_trace && trace::fold(self)) {
                    self.go_to_requests();
                }
            }
            Key::Right if self.pane == Pane::Main && self.tab == Tab::Trace => trace::unfold(self),
            Key::Right => self.go_to_main(),
            Key::Enter if tx.key_repeat() => {}
            Key::Enter => self.enter(tx),
            Key::Escape | Key::Backspace => self.go_back(tx),
            _ => return false,
        }
        true
    }

    fn enter(&mut self, tx: &mut Tx) {
        match (self.pane, self.tab) {
            (Pane::Requests, _) => self.go_to_main(),
            (Pane::Main, Tab::Findings) if self.finding().is_some() => trace::open(self),
            (Pane::Main, Tab::Findings) => {}
            (Pane::Main, Tab::Trace) => trace::toggle(self),
            (Pane::Main, Tab::Compare) => compare::enter(self, tx),
        }
    }

    /// Closes what was opened last: first in the requests, then the prompt, then the part of the request, then to where
    /// a tab was opened from.
    pub(crate) fn go_back(&mut self, tx: &mut Tx) {
        match (self.pane, self.tab) {
            (Pane::Requests, _) if !self.filter.text.is_empty() => self.clear_filter(),
            (Pane::Requests, _) => self.go_to_main(),
            (Pane::Main, Tab::Findings) if self.prompt => self.prompt = false,
            (Pane::Main, _) if self.part().is_some() => self.show_whole(tx),
            (Pane::Main, Tab::Findings) => compare::back(self, tx),
            (Pane::Main, Tab::Trace) => trace::back(self, tx),
            (Pane::Main, Tab::Compare) => {}
        }
    }

    /// When a key goes to another list, the focus goes there too. Unless it is on something that stays on screen.
    fn take_focus_along(&self, before: &str, tx: &mut Tx) {
        const STAY: [&str; 10] = [
            "side-button",
            "project",
            "pin",
            "jaeger",
            "keys",
            "newest",
            "filter",
            "Findings",
            "Trace",
            "Compare",
        ];
        let list = self.list();
        let leaves = |key: &str| key != list && (LISTS.contains(&key) || before != list && !STAY.contains(&key));
        if tx.focused().is_some_and(leaves) {
            self.focus_list(tx);
        }
    }

    pub(crate) fn focus_list(&self, tx: &mut Tx) {
        let ring = tx.focus_visible();
        tx.focus(self.list(), ring);
    }

    /// The list that the arrow keys are for.
    pub(crate) fn list(&self) -> &'static str {
        match (self.pane, self.tab) {
            (Pane::Requests, _) => LISTS[0],
            (Pane::Main, Tab::Findings) => LISTS[1],
            (Pane::Main, Tab::Trace) => LISTS[2],
            (Pane::Main, Tab::Compare) => LISTS[3],
        }
    }
}

/// What a key types, whatever Caps Lock does. On a keyboard without Latin letters: what stands there on a US keyboard.
fn letter_of(event: &KeyEvent, tx: &Tx) -> Option<String> {
    let Key::Text(text) = &event.key else { return None };
    if text.is_ascii() {
        return Some(text.to_ascii_lowercase());
    }
    let shift = if event.mods.shift { "shift+" } else { "" };
    let mut latin = ('a'..='z').chain(['/']).map(String::from);
    let typed = latin.find(|letter| Keybind::new(&format!("{shift}{letter}")).matches_tx(event, tx));
    typed.or_else(|| Some(text.to_lowercase()))
}

const LISTS: [&str; 4] = ["requests", "findings", "trace", "changes"];

// ---------------------------------------------------------------- the menu bar of the Mac

/// What the menu bar has besides the items that every app gets.
pub(crate) fn menu_bar() -> Vec<MenuItem<State>> {
    /// Presses this key, wherever the window is.
    fn press(state: &mut State, letter: &str, tx: &mut Tx) {
        tx.instant();
        state.menu = None;
        state.overview = false;
        if tx.focused() == Some("filter") {
            tx.blur();
        }
        state.letter(letter, false, tx);
    }
    let view = |name, action| MenuItem::new(name, action).menu("View");
    let request = |name, action| MenuItem::new(name, action).menu("Request");
    vec![
        view("Findings", |state, tx| press(state, "f", tx)),
        view("Trace", |state, tx| press(state, "t", tx)),
        view("Compare", |state, tx| press(state, "d", tx)),
        MenuItem::separator().menu("View"),
        view("Show or Hide Requests", |state, tx| press(state, "b", tx)),
        view("Filter Requests", |state, tx| press(state, "/", tx)),
        request("Copy Prompt for Claude Code", |state, tx| {
            tx.instant();
            copy::prompt(state, tx);
        }),
        MenuItem::separator().menu("Request"),
        request("Pin or Unpin This Request", |state, tx| press(state, "p", tx)),
        request("Newest Request", |state, tx| press(state, "n", tx)),
        request("Open in Jaeger", |state, tx| press(state, "o", tx)),
        MenuItem::new("Keyboard Shortcuts", |state, tx| press(state, "?", tx)).menu("Help"),
    ]
}

// ---------------------------------------------------------------- the overview

/// Over everything else.
pub(crate) fn overview(state: &State, layout: &Layout) -> Option<El> {
    if !state.overview {
        return None;
    }
    let close = |state: &mut State, _: &mut Tx| state.overview = false;
    let line = |(name, keys): &Shortcut| {
        row()
            .h(29.0)
            .items_center()
            .gap(4.0)
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(color(GRID)))
            .child(text(*name).font(BODY).color(color(INK)))
            .child(spacer())
            .children(keys.iter().map(|key| keycap(key)))
    };
    let mut all = KEYS.to_vec();
    let place = all
        .iter()
        .position(|(_, keys)| *keys == ["S"])
        .map_or(0, |place| place + 1);
    let by_number = state.address.as_ref().map_or(BY_NUMBER, |_| BY_NUMBER_IN_BROWSER);
    all.insert(place, by_number);
    let (left, right) = all.split_at(all.len().div_ceil(2));
    let column = |keys: &[Shortcut]| col().grow(1.0).children(keys.iter().map(line));
    let head = row()
        .items_center()
        .mb(8.0)
        .child(
            text("Keyboard shortcuts")
                .key("overview-title")
                .role("heading")
                .font(ui(17.0, 21.0, 650.0))
                .color(color(INK)),
        )
        .child(spacer())
        .child(button("close-overview", Some(&icons::CLOSE), "", "Close", Look::Plain, close).help_keys(["Esc"]));
    let dialog = col()
        .key("overview")
        .role("dialog")
        .labelled_by("overview-title")
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.overview = false;
        })
        .w(640.0)
        .px(22.0)
        .pt(18.0)
        .pb(20.0)
        .radius(12.0)
        .fill(color(CONTROL))
        .border(1.0, color(EDGE))
        .child(head)
        .child(row().gap(36.0).child(column(left)).child(column(right)))
        .child(
            text("For Claude Code and other agents: type “flatline skill --install” in a terminal.")
                .key("for-agents")
                .font(BODY)
                .color(color(SOFT))
                .wrap()
                .mt(14.0),
        );
    let veil = row()
        .key("veil")
        .absolute(0.0, 0.0)
        .size(layout.width, layout.height)
        .center()
        .fill(shade());
    Some(veil.child(dialog))
}

#[cfg(test)]
mod tests {
    use rune::{Env, Mods, Runtime, Waker};

    use super::*;
    use crate::snapshot::Snapshot;
    use crate::state::Source;

    struct Nothing;

    impl Source for Nothing {
        fn start(&mut self, _: Waker) {}
        fn latest(&mut self) -> Option<Snapshot> {
            None
        }
        fn open(&mut self, _: &str) {}
        fn pin(&mut self, _: &str, _: Option<&str>, _: Option<&str>) {}
    }

    fn window() -> Runtime<State> {
        let mut window = crate::app(Nothing).headless_runtime((900.0, 600.0), Env::new(true, 1.0));
        window.frame(0.0);
        window
    }

    #[test]
    fn the_menu_bar_works_before_there_is_anything_to_show() {
        for item in menu_bar() {
            let mut window = window();
            window.update(|state, tx| assert!(item.is_separator() || item.invoke(state, tx)));
            window.frame(0.02);
            assert_eq!(window.find("overview").is_some(), item.title() == "Keyboard Shortcuts");
        }
    }

    #[test]
    fn the_overview_has_every_letter_and_no_other() {
        let listed = |letter: &str| {
            let single = KEYS.iter().filter(|(_, keys)| keys.len() == 1);
            single.into_iter().any(|(_, keys)| keys[0].to_lowercase() == letter)
        };
        for letter in ('!'..='~').filter(|letter| !letter.is_ascii_uppercase()) {
            let letter = letter.to_string();
            let mut window = window();
            let key = KeyEvent {
                key: Key::Text(letter.clone()),
                mods: Mods::default(),
            };
            let mut used = false;
            window.update(|state, tx| used = state.key(&key, tx));
            // Without a request these have nothing to open.
            let known = used || ["f", "t", "d", "v"].contains(&letter.as_str());
            let moves = ["h", "j", "k", "l"].contains(&letter.as_str());
            assert_eq!(known, listed(&letter) || moves, "{letter}");
        }
    }
}
