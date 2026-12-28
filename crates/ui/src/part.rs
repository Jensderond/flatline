//! A part of the request, dragged out in the heartbeat. After that only what happened in it is on screen.

use flatline_core::{Analysis, Finding, ListItem, Range, texts};
use rune::{Cursor, Drag, El, Phase, Tx, col, el, text};

use crate::beat::Scale;
use crate::compare;
use crate::controls::{Look, button, icons};
use crate::state::State;
use crate::tabs::Tab;
use crate::theme::*;
use crate::trace;

/// Up to this many points it is a click.
const CLICK: f32 = 4.0;
/// A shorter part has no room between the figures of the axis.
const SHORTEST_MS: f64 = 1.0;

/// Starts anew for another request.
#[derive(Default)]
pub(crate) struct Part {
    /// `None` for the whole request.
    pub shown: Option<Range>,
    /// From where to where the pointer went, in points of the chart, while the button is down.
    pub drag: Option<[f32; 2]>,
    /// The second click of two.
    is_second: bool,
    /// What was selected before the first of two clicks.
    before: Option<Selected>,
}

/// The finding, whether it was picked, and the row in the trace.
struct Selected {
    finding: Option<String>,
    picked: bool,
    row: trace::Selected,
}

impl State {
    /// The part of the request that is on screen, unless that is all of it. A comparison is always about all of it.
    pub(crate) fn part(&self) -> Option<Range> {
        self.part.shown.filter(|_| compare::beside(self).is_none())
    }

    /// Only this part of the request from now on.
    fn show_part(&mut self, from_ms: f64, to_ms: f64, tx: &mut Tx) {
        let Some(analysis) = self.analysis() else { return };
        let end = analysis.totals.duration_ms;
        let (from, to) = (from_ms.min(to_ms).max(0.0), from_ms.max(to_ms).min(end));
        // While a request comes in, there is room after what is there.
        if from >= to {
            return;
        }
        let length = (to - from).max(SHORTEST_MS).min(end);
        let start_ms = ((from + to - length) / 2.0).clamp(0.0, end - length);
        let part = Range {
            start_ms,
            end_ms: start_ms + length,
        };
        self.part.shown = (length < end).then_some(part);
        self.peek = None;
        self.trace.leave_row();
        if self.finding().is_none_or(|finding| !is_in(finding, Some(&part))) {
            self.show_first_finding(tx);
        }
    }

    /// The whole request again.
    pub(crate) fn show_whole(&mut self, tx: &mut Tx) {
        if self.part.shown.take().is_none() {
            return;
        }
        if self.finding().is_none() {
            self.show_first_finding(tx);
        }
        if let Some(row) = self.selected_row().filter(|_| self.tab != Tab::Compare) {
            tx.scroll_into_view_in(self.list(), row);
        }
    }

    fn selected(&self) -> Selected {
        Selected {
            finding: self.finding.clone(),
            picked: self.picked,
            row: self.trace.selected(),
        }
    }

    /// As it was before the first of the two clicks, which did what a click does.
    fn undo_click(&mut self) {
        if let Some(before) = self.part.before.take() {
            self.finding = before.finding;
            self.picked = before.picked;
            self.trace.select(before.row);
        }
    }

    /// Whether this click is the second of the two that show the whole request.
    pub(crate) fn is_second_click(&self) -> bool {
        self.part.is_second
    }
}

/// Whether any of it happens in this part.
pub(crate) fn is_in(finding: &Finding, part: Option<&Range>) -> bool {
    let touches = |part: &Range| {
        finding
            .ranges
            .iter()
            .any(|range| part.touches(range.start_ms, range.end_ms))
    };
    part.is_none_or(touches)
}

/// The rows of the list of findings, without those that aren't in this part.
pub(crate) fn listed<'a>(analysis: &'a Analysis, part: Option<&Range>) -> Vec<ListItem<'a>> {
    let mut items = analysis.list();
    items.retain(|item| match item {
        ListItem::Finding(finding) => is_in(finding, part),
        ListItem::Group(group) => group.findings.iter().any(|i| is_in(&analysis.findings[*i], part)),
    });
    items
}

/// A moment, precise enough to tell it from others in a stretch of this length.
pub(crate) fn moment(ms: f64, length_ms: f64) -> String {
    match length_ms {
        length if length >= 100.0 => texts::time(ms),
        length if ms >= 999.5 => format!("{:.*} s", if length >= 10.0 { 3 } else { 4 }, ms / 1000.0),
        length if length < 10.0 => format!("{ms:.1} ms"),
        _ => texts::time(ms),
    }
}

/// `650 ms to 1.20 s`.
pub(crate) fn name(from_ms: f64, to_ms: f64) -> String {
    let moment = |ms| moment(ms, to_ms - from_ms);
    format!("{} to {}", moment(from_ms), moment(to_ms))
}

/// Drag over the chart to see that part, and double-click to see all of it again.
pub(crate) fn draggable(chart: El, scale: Scale) -> El {
    chart
        .cursor(Cursor::Crosshair)
        .click_slop(CLICK)
        .on_drag(move |state: &mut State, drag: &mut Drag, tx: &mut Tx| {
            tx.instant();
            let x = drag.x.clamp(0.0, scale.width);
            match drag.phase {
                Phase::Down => {
                    state.part.is_second = state.part.shown.is_some() && drag.clicks.is_multiple_of(2);
                    if !state.part.is_second {
                        state.part.before = state.part.shown.map(|_| state.selected());
                    }
                }
                Phase::Move => {
                    let is_drag = state.part.drag.is_some() || drag.dx.abs() > CLICK;
                    state.part.drag = is_drag.then_some([drag.start_x, x]);
                    state.pointer = Some([x, drag.y.clamp(0.0, drag.h - 1.0)]);
                }
                Phase::Up => {
                    let dragged = state.part.drag.take().filter(|_| !drag.cancelled());
                    // Back where it started is a way out.
                    if let Some([from, to]) = dragged.filter(|[from, to]| (to - from).abs() > CLICK) {
                        state.show_part(scale.ms(from), scale.ms(to), tx);
                    }
                    let is_inside = (0.0..drag.w).contains(&drag.x) && (0.0..drag.h).contains(&drag.y);
                    state.pointer = state.pointer.filter(|_| is_inside);
                }
            }
        })
        .on_double_press(|state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.undo_click();
            state.show_whole(tx);
        })
}

/// Over the chart while the pointer goes over it.
pub(crate) fn dragged(state: &State, height: f32) -> Option<El> {
    let [from, to] = state.part.drag?;
    let edge = || el().w(1.0).h_full().fill(color(SECOND));
    let area = el()
        .key("beat-drag")
        .absolute(from.min(to), 0.0)
        .size((to - from).abs().max(1.0), height)
        .fill(color(INK).alpha(0.12))
        .child(edge().absolute(0.0, 0.0))
        .child(edge().pin(None, Some(0.0), Some(0.0), Some(0.0)));
    Some(area)
}

/// Beside the tabs: which part it is, and the way out.
pub(crate) fn whole_button(state: &State) -> Option<El> {
    let part = state.part()?;
    let label = name(part.start_ms, part.end_ms);
    let help = "Show the whole request";
    let press = |state: &mut State, tx: &mut Tx| state.show_whole(tx);
    Some(button("part", Some(&icons::CLOSE), &label, help, Look::On, press).help_keys(["Esc"]))
}

/// Instead of the list of findings and the detail, when they are all in the rest of the request.
pub(crate) fn without_findings() -> El {
    col()
        .key("clean")
        .grow(1.0)
        .h_full()
        .px(20.0)
        .pt(18.0)
        .child(
            text("No findings in this part")
                .role("heading")
                .font(HEADING)
                .color(color(INK)),
        )
        .child(
            text("Double-click the heartbeat to see the whole request again.")
                .font(BODY)
                .color(color(SOFT)),
        )
}
