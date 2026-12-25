//! The pinned request beside the one on screen. Not built yet: these are its places in the window.

use flatline_core::Analysis;
use rune::{El, Key, Tx, el};

use crate::controls::{Look, icons, later};
use crate::state::State;
use crate::theme::Layout;

/// Whether its tab can be opened.
pub(crate) const READY: bool = false;

/// What is selected in it.
#[derive(Default)]
pub(crate) struct Compare {}

/// Under the tabs.
pub(crate) fn view(_: &State, _: &Analysis, _: &Layout) -> El {
    el()
}

/// Called for every key, whichever tab is open. True when it did something with it.
pub(crate) fn key(_: &mut State, _: &Key, _: &mut Tx) -> bool {
    false
}

/// In the toolbar.
pub(crate) fn pin_button(_: &State, _: &Layout) -> El {
    later("pin", Some(&icons::PIN), "Pin", "Pinning", Look::Normal)
}
