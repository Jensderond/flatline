//! Controls that more than one part of the window uses.

use rune::{Anim, Color, El, FocusGroupAxis, Icon, TextStyle, Tx, el, row, text};

use crate::state::{Pane, State};
use crate::theme::*;

/// Line drawings on a square of 16.
pub mod icons {
    use rune::Icon;

    macro_rules! drawings {
        ($($name:ident $path:literal)*) => {
            $(pub static $name: Icon = Icon {
                name: stringify!($name),
                view: 16.0,
                body: concat!(
                    r#"<path fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" d=""#,
                    $path,
                    r#""/>"#
                ),
            };)*
        };
    }

    drawings! {
        SIDE "M2.5 3.5h11v9h-11zM6.5 3.5v9"
        DOWN "M4.5 6.5 8 10l3.5-3.5"
        RIGHT "M6.5 4.5 10 8l-3.5 3.5"
        PIN "M5.5 2.5h5M6.5 2.5v4l-2 2.5h7l-2-2.5v-4M8 9v4.5"
        OUT "M6.5 3.5h-3v9h9v-3M9 3.5h3.5V7M12.5 3.5 7.5 8.5"
        FIND "M7 11.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9zM10.5 10.5l3 3"
        CLOSE "M4.5 4.5l7 7M11.5 4.5l-7 7"
        COPY "M5.5 5.5h7v7h-7zM10.5 5.5v-2h-7v7h2"
        HELP "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM6.4 6.4c0-2.1 3.3-2 3.3 0 0 1.3-1.7 1.3-1.7 2.6M8 11.2v.1"
        BACK "M9.5 4.5 6 8l3.5 3.5"
        TRACE "M2.5 4h6M5 8h6M8.5 12h5"
        UP "M8 12.5v-9M4.5 7 8 3.5 11.5 7"
        DATABASE "M3 4.2c0-1.2 2.2-1.9 5-1.9s5 .7 5 1.9-2.2 1.9-5 1.9-5-.7-5-1.9zM3 4.2v7.6c0 1.2 2.2 1.9 5 1.9s5-.7 5-1.9V4.2"
        TEMPLATE "M4 2.5h5l3 3v8H4zM9 2.5v3h3"
        CALL "M8 13.5a5.5 5.5 0 1 0 0-11 5.5 5.5 0 0 0 0 11zM2.7 8h10.6M8 2.5c-3.4 3.4-3.4 7.6 0 11 3.4-3.4 3.4-7.6 0-11"
        FILE "M2.5 4.5v8h11v-7h-5l-1.5-2h-4.5z"
        CODE "M6 4.5 2.5 8 6 11.5M10 4.5 13.5 8 10 11.5"
    }
}

pub trait Pressed {
    /// Its colour while it is pressed, at once.
    fn pressed(self, ink: u32) -> Self;
}

impl Pressed for El {
    fn pressed(self, ink: u32) -> Self {
        self.press_fill(color(ink)).press_motion(Anim::INSTANT, Anim::INSTANT)
    }
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Normal,
    /// Without a surface of its own.
    Plain,
    /// Light: the one that matters most.
    Main,
    /// Of something that is on.
    On,
}

impl Look {
    /// At rest, and under the pointer.
    fn inks(self) -> (Color, Color) {
        let (ink, hovered) = match self {
            Self::Normal | Self::On => (INK, INK),
            Self::Plain => (SOFT, INK),
            Self::Main => (GROUND, GROUND),
        };
        (color(ink), color(hovered))
    }
}

/// A button that does something. Without `label` only its icon shows, and `help` is its name.
pub fn button(
    key: &'static str,
    icon: Option<&'static Icon>,
    label: &str,
    help: &str,
    look: Look,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let (ink, hovered) = look.inks();
    let icon = icon.map(|icon| rune::icon(icon, 16.0).color(ink).group_color(hovered));
    button_led(key, icon, label, help, look, press)
}

/// The same, with something else than an icon before its label.
pub fn button_led(
    key: &'static str,
    lead: Option<El>,
    label: &str,
    help: &str,
    look: Look,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let (ink, hovered) = look.inks();
    let button = shape(lead, label, ink, hovered)
        .key(key)
        .label(if label.is_empty() { help } else { label })
        .help(help)
        .focusable(true)
        .hover_group()
        .pressed(SELECTED)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            let before = state.list();
            press(state, tx);
            // It is gone then, so the focus goes to what it opened.
            if tx.focused() == Some(key) && state.list() != before {
                state.focus_list(tx);
            }
        });
    match look {
        Look::Normal => button
            .fill(color(CONTROL))
            .border(1.0, color(GRID))
            .hover_fill(color(CONTROL_HOVER)),
        Look::Plain => button.hover_fill(color(CONTROL)),
        Look::Main => button.fill(color(INK)).hover_fill(color(BONE_HOVER)).pressed(SECOND),
        Look::On => button.fill(color(SELECTED)).border(1.0, color(EDGE_ON)),
    }
}

/// A button that can't be used now. `why` says so.
pub fn disabled(key: &'static str, icon: Option<&'static Icon>, label: &str, why: &str, look: Look) -> El {
    let icon = icon.map(|icon| rune::icon(icon, 16.0).color(color(DISABLED)));
    let button = shape(icon, label, color(DISABLED), color(DISABLED))
        .key(key)
        .label(if label.is_empty() { why } else { label })
        .help(why)
        .disabled(true);
    match look {
        Look::Plain => button,
        _ => button.border(1.0, color(HAIR)),
    }
}

fn shape(lead: Option<El>, label: &str, ink: Color, hovered: Color) -> El {
    let button = row().role("button").h(28.0).radius(6.0).gap(6.0).center();
    let button = if label.is_empty() {
        button.w(28.0)
    } else {
        button.px(10.0)
    };
    let label = (!label.is_empty()).then(|| text(label.to_owned()).font(MEDIUM).color(ink).group_color(hovered));
    button.children(lead.into_iter().chain(label))
}

/// Filled red: this needs attention. Used for nothing else.
pub fn tile(words: &str, style: TextStyle, padding: f32) -> El {
    tile_in(Reds::LIVE, words, style, padding)
}

/// The same for what can be old data.
pub fn tile_in(reds: Reds, words: &str, style: TextStyle, padding: f32) -> El {
    let words = text(words).font(style.features("'tnum' 1")).color(color(WHITE));
    row().px(padding).radius(4.0).fill(color(reds.tile)).child(words)
}

/// One of a row of choices.
pub struct Choice {
    pub name: &'static str,
    /// How much there is of it.
    pub count: Option<String>,
    pub on: bool,
    pub help: &'static str,
    /// The key that does the same.
    pub key: &'static str,
    pub press: fn(&mut State, &mut Tx),
}

/// A row of choices, of which one is on. `label` says what is chosen.
pub fn choices(key: &'static str, label: &'static str, options: impl IntoIterator<Item = Choice>) -> El {
    let options = options.into_iter().map(|choice| {
        let Choice {
            name,
            count,
            on,
            help,
            key,
            press,
        } = choice;
        let (ink, soft) = if on { (INK, SOFT_ON) } else { (SOFT, SOFT) };
        let words = text(name).font(MEDIUM).color(color(ink)).group_color(color(INK));
        let count = count.map(|count| text(count).font(MEDIUM.features("'tnum' 1")).color(color(soft)).ml(5.0));
        row()
            .key(name)
            .role("tab")
            .help(help)
            .help_keys([key])
            .a11y_selected(on)
            .focusable(true)
            .focus_selected(on)
            // Inside, or the next one lies over it.
            .focus_ring(2.0, -2.0, color(SECOND))
            .h(24.0)
            .px(12.0)
            .radius(5.0)
            .center()
            .fill(color(if on { SELECTED } else { PANEL }))
            .hover_group()
            .pressed(EDGE_ON)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                press(state, tx);
            })
            .child(words)
            .children(count)
    });
    row()
        .key(key)
        .role("tablist")
        .label(label)
        // Up and down are for the list below it.
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal)
        .padding(2.0)
        .radius(7.0)
        .fill(color(PANEL))
        .border(1.0, color(HAIR))
        .children(options)
}

/// A list of which one row is selected. It has the focus as a whole: the arrow keys go through its rows.
/// `selected`: the key of that row, if it is there.
pub fn list(list: El, pane: Pane, label: &'static str, selected: Option<String>) -> El {
    let list = list.role("listbox").label(label).focusable(true).on_focus_change(
        move |state: &mut State, focused, tx: &mut Tx| {
            tx.instant();
            if focused {
                state.pane = pane;
                if let Some(row) = state.selected_row().filter(|_| tx.focus_visible()) {
                    tx.scroll_into_view_in(state.list(), row);
                }
            }
        },
    );
    match selected {
        // The row shows the ring.
        Some(row) => list.active_descendant(row).no_focus_ring(),
        None => list.focus_ring(2.0, -2.0, color(SECOND)),
    }
}

/// The look of a row in such a list.
pub fn list_row(row: El, list: &'static str, on: bool, active: bool, hover: u32) -> El {
    let row = row.role("option").a11y_selected(on).pressed(SELECTED);
    match (on, active) {
        (true, true) => row.fill(color(SELECTED)),
        (true, false) => row.fill(color(QUIET)),
        (false, _) => return row.hover_fill(color(hover)),
    }
    .focus_ring_for(list, 2.0, -2.0, color(SECOND))
}

/// The key that does the same as the control it stands in.
pub fn keycap(key: &str) -> El {
    let words = text(key).font(ui(11.0, 16.0, 400.0)).color(color(SECOND));
    row()
        .h(18.0)
        .min_w(18.0)
        .px(5.0)
        .radius(4.0)
        .center()
        .border(1.0, color(EDGE))
        .child(words)
}

/// A thin line between two parts, along the bottom or the right of its parent.
pub fn edge_below(ink: u32) -> El {
    el().pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).fill(color(ink))
}

pub fn edge_right(ink: u32) -> El {
    el().pin(None, Some(0.0), Some(0.0), Some(0.0)).w(1.0).fill(color(ink))
}
