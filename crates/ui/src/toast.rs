//! A short message at the bottom of the window, that goes away by itself.

use rune::{Cx, El, LiveRegion, Tx, row, text};

use crate::compare;
use crate::controls::Pressed;
use crate::state::State;
use crate::theme::*;

pub(crate) struct Toast {
    words: String,
    /// Has a button that undoes the last change of the pin.
    pub undo: bool,
    /// In milliseconds since 1970.
    until_ms: i64,
}

impl Toast {
    /// With `undo` it stays longer, because there is something to decide.
    pub fn new(words: impl Into<String>, undo: bool, tx: &Tx) -> Self {
        Self::until(words, undo, if undo { 9000 } else { 2600 }, tx)
    }

    /// With more to read.
    pub fn long(words: impl Into<String>, tx: &Tx) -> Self {
        Self::until(words, false, 9000, tx)
    }

    /// For something that isn't done yet: stays until another message takes its place.
    pub fn busy(words: impl Into<String>, tx: &Tx) -> Self {
        Self::until(words, false, 30_000, tx)
    }

    fn until(words: impl Into<String>, undo: bool, ms: i64, tx: &Tx) -> Self {
        Self {
            words: words.into(),
            undo,
            until_ms: tx.unix_ms() + ms,
        }
    }

    pub fn is_over(&self, now_ms: i64) -> bool {
        now_ms >= self.until_ms
    }
}

/// Over everything else in the window.
pub(crate) fn view(state: &State, cx: &Cx<State>) -> Option<El> {
    let toast = state.toast.as_ref().filter(|toast| !toast.is_over(cx.unix_ms()))?;
    cx.wake_at_unix(toast.until_ms);
    let button = toast.undo.then(|| {
        row()
            .key("undo")
            .role("button")
            .label("Undo")
            .help("Pin or unpin as it was before")
            .help_keys(["Z"])
            .focusable(true)
            .h(24.0)
            .ml(6.0)
            .mr(-8.0)
            .px(9.0)
            .radius(5.0)
            .items_center()
            .fill(color(GROUND))
            .hover_fill(color(CONTROL_HOVER))
            .pressed(SELECTED)
            .on_press(|state: &mut State, tx: &mut Tx| {
                tx.instant();
                compare::undo(state, tx);
            })
            .child(text("Undo").font(ui(14.0, 18.0, 600.0)).color(color(INK)))
    });
    let message = row()
        .key("toast")
        .role("status")
        .live_region(LiveRegion::Polite)
        .h(34.0)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(color(INK))
        .child(
            text(toast.words.clone())
                .font(ui(14.0, 18.0, 600.0))
                .color(color(GROUND)),
        )
        .children(button);
    let place = row().pin(Some(0.0), None, Some(0.0), Some(18.0)).h(34.0);
    Some(place.instant_changes().justify_center().child(message))
}
