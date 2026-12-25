//! The window: requests, toolbar, figure and heartbeat, and what is under them.

use rune::{Anim, Cx, El, Tx, col, el, row};

use crate::controls::edge_below;
use crate::state::{Pane, State};
use crate::theme::*;
use crate::{band, beat, keys, menu, side, states, tabs, toast, toolbar};

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    cx.help_look(tooltips());
    cx.keyboard_focus_only();
    cx.press_on_return();
    // When what has the focus goes away, the keys are for the list again and not for the button beside it.
    cx.no_focus_rescue();
    cx.focus_ring(2.0, 1.0, color(SECOND));
    state.window.now_ms.set(cx.unix_ms());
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

    let mut main = col()
        .key("main")
        .role("main")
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
            .child(for_main(tabs::bar(state, analysis, &layout)))
            .child(for_main(tabs::pane(state, analysis, &layout))),
        None => main.child(states::without_request(state, &layout)),
    };
    // Nothing fades: what is under the pointer lights up at once.
    let mut window = row()
        .w_full()
        .h_full()
        .fill(color(GROUND))
        .hover_motion_within(Anim::INSTANT, Anim::INSTANT);
    if layout.docked() {
        window = window.child(side::view(state, &layout, cx));
    }
    // Under the drawer nothing can be reached.
    window = window.child(if state.window.drawer.get() { main.inert() } else { main });
    if state.analysis().is_some() {
        window = window.children(beat::pointer(state, &layout).into_iter().flatten());
    }
    if state.window.drawer.get() {
        let cover = el()
            .key("shade")
            .label("Close the requests")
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
    window
        .children(side::menu(state, cx))
        .children(menu::view(state))
        .children(toast::view(state, cx))
        .children(keys::overview(state, &layout))
}

/// While the focus is in here, the arrow keys aren't for the requests.
fn for_main(part: El) -> El {
    part.on_focus_within_change(|state: &mut State, within, tx: &mut Tx| {
        tx.instant();
        if within {
            state.pane = Pane::Main;
        }
    })
}
