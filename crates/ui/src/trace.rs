//! The nested timeline of the request, and the way to it in Jaeger. Not built yet: these are its places in the window.

use flatline_core::{Analysis, Range};
use rune::{El, Key, Tx, el};

use crate::controls::{Look, icons, later};
use crate::state::State;
use crate::theme::Layout;

/// Whether its tab can be opened.
pub(crate) const READY: bool = false;

/// What is selected and unfolded in it.
#[derive(Default)]
pub(crate) struct Trace {}

/// Under the tabs.
pub(crate) fn view(_: &State, _: &Analysis, _: &Layout) -> El {
    el()
}

/// What is marked in the heartbeat while this tab is open.
pub(crate) fn marked(_: &State, _: &Analysis) -> Vec<Range> {
    Vec::new()
}

/// Called for every key, whichever tab is open. True when it did something with it.
pub(crate) fn key(_: &mut State, _: &Key, _: &mut Tx) -> bool {
    false
}

/// In the toolbar.
pub(crate) fn jaeger_button(_: &State, layout: &Layout) -> El {
    let label = layout.pick("", "Jaeger");
    later("jaeger", Some(&icons::OUT), label, "Opening in Jaeger", Look::Normal)
}

/// Beside a finding.
pub(crate) fn show_button() -> El {
    later(
        "to-trace",
        Some(&icons::TRACE),
        "Show in trace",
        "The trace",
        Look::Normal,
    )
}
