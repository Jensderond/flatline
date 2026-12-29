//! Along the top of the window: the request on screen and what can be done with it.

use rune::{Cx, El, Tx, el, row, spacer, text};

use crate::controls::{Look, button, edge_below, icons, tile_in};
use crate::state::State;
use crate::theme::*;
use crate::{compare, follow, names, side, trace, update};

pub(crate) fn view(state: &State, layout: &Layout, cx: &Cx<State>) -> El {
    let gap = layout.pick(6.0, 8.0);
    let mut bar = row()
        .key("toolbar")
        .window_drag()
        .h(BAR)
        .pb(1.0)
        .gap(gap)
        .items_center()
        .pr(layout.pick(10.0, 12.0));
    if layout.docked() {
        bar = bar.pl(20.0);
    } else {
        // Without the window's own buttons, as in full screen, there is nothing to stay clear of.
        let lights = cx.titlebar_inset();
        let beside_lights = if lights > 0.0 { lights + 4.0 } else { 14.0 };
        bar = bar
            .pl(beside_lights)
            .children(state.address.as_ref().map(|_| side::mark()))
            .child(side::side_button("Show the requests"))
            .child(side::project_button(state, layout, true))
            .child(el().w(4.0));
    }
    let Some(analysis) = state.analysis() else {
        let bar = bar.child(spacer()).child(follow::status(state));
        let bar = bar.children(update::toolbar_button(state, layout));
        return bar.child(keys()).child(edge_below(HAIR));
    };
    let request = &analysis.request;
    let soft = |words: String| text(words).font(BODY).color(color(SOFT));
    let status = match request.status {
        Some(status) if status >= 400 => Some(tile_in(state.reds(), &status.to_string(), ui(14.0, 18.0, 700.0), 6.0)),
        Some(status) => Some(soft(status.to_string())),
        None => None,
    };
    let (age, next) = names::age(request.started_at_ms, cx.unix_ms());
    cx.wake_at_unix(next);
    let page = if state.snapshot.has_several_sites() {
        names::whole_page(request)
    } else {
        names::page(request)
    };
    let path = text(page.clone())
        .font(mono(14.0, 18.0, 600.0))
        .color(color(INK))
        .truncate_middle()
        .help_when_truncated(&page);
    // The button for newer requests needs its room.
    let room_for_age = layout.width >= 960.0 || follow::newer(state) == 0;
    let title = row()
        .gap(9.0)
        .items_center()
        .grow(1.0)
        .min_w(0.0)
        .children((!request.method.is_empty()).then(|| soft(request.method.clone())))
        .child(path)
        .children(status.filter(|_| !request.partial))
        .children(room_for_age.then(|| soft(age)));
    bar.child(title)
        .child(follow::status(state))
        .child(compare::pin_button(state, layout))
        .child(trace::jaeger_button(state, layout))
        .children(update::toolbar_button(state, layout))
        .child(keys())
        .child(edge_below(HAIR))
}

fn keys() -> El {
    let open = |state: &mut State, _: &mut Tx| state.overview = true;
    button("keys", Some(&icons::HELP), "", "Keyboard shortcuts", Look::Plain, open).help_keys(["?"])
}
