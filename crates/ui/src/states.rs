//! What the window says when there is no request, or nothing wrong with it.

use flatline_core::{Analysis, texts};
use rune::{El, col, text};

use crate::state::State;
use crate::theme::*;

/// Instead of everything under the toolbar.
pub(crate) fn without_request(state: &State) -> El {
    match (state.snapshot.problem, &state.snapshot.open) {
        (Some(problem), _) => {
            let notice = texts::notice(problem, state.snapshot.project());
            message(&notice.title, &notice.text)
        }
        (None, Some(project)) => message(&format!("Opening {project}"), "Looking for its requests."),
        (None, None) => message(
            "Looking for projects",
            "Flatline shows the running project with the newest request.",
        ),
    }
}

/// Instead of the list of findings and the detail.
pub(crate) fn without_findings(_: &Analysis, _: &Layout) -> El {
    message("No findings", "Everything stayed under the limits.")
}

fn message(title: &str, words: &str) -> El {
    col()
        .key("message")
        .px(20.0)
        .py(18.0)
        .child(text(title).font(HEADING).color(color(INK)))
        .child(text(words).font(BODY).color(color(SOFT)))
}
