//! The screens of Flatline, the same in the Mac app and in the browser.
//!
//! They only show what a [`Source`] gives them: finished [`Snapshot`]s. This crate doesn't know Docker, files or the
//! network.

mod address;
mod band;
mod beat;
mod command;
mod compare;
mod controls;
mod copy;
mod detail;
mod findings;
mod follow;
mod gather;
mod keys;
mod lanes;
mod menu;
mod names;
mod pace;
mod part;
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
mod update;
mod view;

use rune::{App, AppSpec, ColorScheme, FontSmoothing, Titlebar};

pub use address::PORT;
pub use rune::Waker;
pub use snapshot::{Listed, Snapshot};
pub use state::{Pane, Source, State};
pub use update::{Leave, Update};

/// The window, ready to run.
pub fn app(source: impl Source + 'static) -> App<State> {
    with(move || State::new(source))
        .on_modifiers(command::changed)
        .on_quit(|state, _| state.source.quit())
}

/// Before anything else in the program of the window: what the version before this one asks of it during an update.
#[cfg(not(target_arch = "wasm32"))]
pub fn take_over() {
    rune::handoff::Handoff::new().init();
}

/// The same in a browser, on a page with this address.
pub fn app_at(url: &str, source: impl Source + 'static) -> App<State> {
    let url = url.to_owned();
    // Past the last control, Tab goes on to the browser. `start.js` keeps the keys with the page until then.
    with(move || State::at(&url, source))
        .on_url_change(address::go)
        .preserve_host_focus(true)
}

fn with(state: impl FnOnce() -> State + 'static) -> App<State> {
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
    let app = App::new_with(spec, state)
        .titlebar(Titlebar::new(theme::BAR).traffic_lights(x, y))
        // Or a Mac in light mode makes the window white, until its first picture.
        .color_scheme(ColorScheme::Dark)
        .font_smoothing(FontSmoothing::Off)
        .tab_visits_controls(true);
    // About, Quit, Edit with Copy, and Window with Close are there already.
    keys::menu_bar().into_iter().fold(app, App::menu_item)
}
