//! A short message at the bottom of the window, that goes away by itself.

use rune::{Cx, El, Tx, row, text};

use crate::state::State;
use crate::theme::*;

pub(crate) struct Toast {
    words: String,
    /// What its button does, if it has one.
    pub undo: bool,
    /// In milliseconds since 1970.
    until_ms: i64,
}

impl Toast {
    /// With `undo` it stays longer, because there is something to decide.
    pub fn new(words: impl Into<String>, undo: bool, tx: &Tx) -> Self {
        Self {
            words: words.into(),
            undo,
            until_ms: tx.unix_ms() + if undo { 9000 } else { 2600 },
        }
    }

    pub fn is_over(&self, now_ms: i64) -> bool {
        now_ms >= self.until_ms
    }
}

/// `undo`: what the button does.
pub(crate) fn view(toast: Option<&Toast>, cx: &Cx<State>, undo: fn(&mut State, &mut Tx)) -> Option<El> {
    let toast = toast.filter(|toast| !toast.is_over(cx.unix_ms()))?;
    cx.wake_at_unix(toast.until_ms);
    let button = toast.undo.then(|| {
        row()
            .key("undo")
            .role("button")
            .label("Undo")
            .help("Undo")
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
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                undo(state, tx);
            })
            .child(text("Undo").font(ui(14.0, 18.0, 600.0)).color(color(INK)))
    });
    let message = row()
        .key("toast")
        .role("status")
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
    Some(place.justify_center().child(message))
}
