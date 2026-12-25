//! The screens of Flatline, the same in the Mac app and in the browser.
//!
//! They only show what a [`Source`] gives them: finished [`Snapshot`]s. This crate doesn't know Docker, files or the
//! network.

mod band;
mod beat;
mod compare;
mod controls;
mod detail;
mod findings;
mod follow;
mod lanes;
mod names;
mod side;
mod snapshot;
mod sql;
mod state;
mod states;
mod tabs;
mod theme;
mod toast;
mod toolbar;
mod trace;
mod view;

use rune::{App, AppSpec, FontSmoothing, Titlebar};

pub use rune::Waker;
pub use snapshot::{Listed, Snapshot};
pub use state::{Pane, Source, State};

/// The window, ready to run.
pub fn app(source: impl Source + 'static) -> App<State> {
    let spec = AppSpec {
        min_size: Some((900.0, 600.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        setup: Some(State::start),
        poll: Some(follow::poll),
        on_key: Some(State::key),
        ..AppSpec::new(
            "Flatline",
            (1440.0, 900.0),
            || unreachable!("the state is given below"),
            view::view,
        )
    };
    let (x, y) = theme::LIGHTS;
    App::new_with(spec, move || State::new(source))
        .titlebar(Titlebar::new(theme::BAR).traffic_lights(x, y))
        .font_smoothing(FontSmoothing::Off)
}
