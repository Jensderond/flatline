//! The window: requests, toolbar, figure and heartbeat, and what is under them.

use rune::{Cx, El, Tx, col, el, row};

use crate::controls::edge_below;
use crate::state::State;
use crate::theme::*;
use crate::{band, beat, compare, side, states, tabs, toolbar};

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    cx.help_look(tooltips());
    cx.keyboard_focus_only();
    cx.focus_ring(2.0, 1.0, color(SECOND));
    let mut layout = Layout::new(cx.window_size(), state.show_side);
    let banner = states::banner(state);
    if banner.is_some() {
        layout = layout.with_banner();
    }
    state.window.small.set(layout.small());
    if !layout.small() {
        state.window.drawer.set(false);
    }
    state.window.reduced_motion.set(cx.is_reduced_motion());
    state.window.now_ms.set(cx.unix_ms());

    let mut main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(toolbar::view(state, &layout, cx))
        .children(banner);
    main = match state.analysis() {
        Some(analysis) => main
            .child(
                row()
                    .key("band")
                    .h(layout.band)
                    .child(band::view(state, analysis, &layout))
                    .child(beat::view(state, analysis, &layout))
                    .child(edge_below(HAIR)),
            )
            .child(tabs::bar(state, analysis, &layout))
            .child(tabs::pane(state, analysis, &layout)),
        None => main.child(states::without_request(state, &layout)),
    };
    let mut window = row().w_full().h_full().fill(color(GROUND));
    if layout.docked() {
        window = window.child(side::view(state, &layout, cx));
    }
    window = window.child(main);
    if state.analysis().is_some() {
        window = window.children(beat::pointer(state, &layout).into_iter().flatten());
    }
    if state.window.drawer.get() {
        let cover = el()
            .key("shade")
            .absolute(0.0, 0.0)
            .size(layout.width, layout.height)
            .fill(shade())
            .on_press(|state: &mut State, tx: &mut Tx| {
                tx.instant();
                state.go_to_main();
            });
        let drawer = el().key("drawer").absolute(0.0, 0.0).h(layout.height);
        window = window.child(cover).child(drawer.child(side::view(state, &layout, cx)));
    }
    if state.menu.is_some() {
        let behind = el()
            .key("behind-menu")
            .absolute(0.0, 0.0)
            .size(layout.width, layout.height)
            .on_press(|state: &mut State, tx: &mut Tx| {
                tx.instant();
                state.menu = None;
            });
        window = window.child(behind).children(side::menu(state, cx));
    }
    window.children(compare::message(state, cx))
}
