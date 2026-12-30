//! ⌘ held: the projects, each with the number that goes there. Only on the Mac, because in a browser ⌘ and a number
//! belong to its tabs.

use std::time::Duration;

use rune::{KeyEvent, Keybind, Mods, Tx};

use crate::state::State;

/// The list opens after this long, so that it doesn't flash with ⌘C, ⌘Tab and the like.
const DELAY: f64 = 0.3;

/// How far a press of ⌘ is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) enum Held {
    #[default]
    No,
    Pressed,
    /// Since this moment, by the clock of the frames.
    Since(f64),
    /// Its list was open, or it goes with another key. Nothing opens until it is let go.
    Used,
}

/// ⌘ and the other keys like it, each time they change. None are held when the window loses the focus, as with ⌘Tab.
pub(crate) fn changed(state: &mut State, mods: Mods, tx: &mut Tx) {
    let is_alone = mods.cmd && !(mods.shift || mods.ctrl || mods.alt);
    state.command = match state.command {
        Held::No if is_alone => Held::Pressed,
        held if is_alone => held,
        _ if mods.cmd => Held::Used,
        _ => Held::No,
    };
    if is_alone {
        tx.wake_after(Duration::ZERO);
    } else {
        tx.instant();
        state.close_shown_projects();
    }
}

/// At the start of every frame. True when the list opened.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let since = match state.command {
        Held::No | Held::Used => return false,
        Held::Pressed => now,
        Held::Since(since) => since,
    };
    let held = now - since;
    // A little less, or it can take a frame more.
    if held < DELAY - 0.002 {
        state.command = Held::Since(since);
        tx.wake_after(Duration::from_secs_f64(DELAY - held));
        return false;
    }
    state.command = Held::Used;
    // The Tab of ⌘Tab and the C that the menu bar took never get here, but macOS knows that a key was pressed.
    let other_key = state.source.last_key().is_some_and(|ago| ago.as_secs_f64() < held);
    !other_key && state.show_projects()
}

impl State {
    /// ⌘ with another key. True when it is a number, of a project or not, or when it closed the list.
    pub(crate) fn key_with_command(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        self.command = Held::Used;
        // Also on a keyboard that types numbers with Shift.
        let is_pressed = |number: &usize| Keybind::new(&format!("mod+{number}")).matches_tx(event, tx);
        let number = (1..=9).find(is_pressed);
        tx.instant();
        let Some(number) = number else {
            return self.close_shown_projects();
        };
        if !tx.key_repeat() {
            self.overview = false;
            self.open_project_at(number);
        }
        true
    }
}
