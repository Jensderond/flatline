//! The nested timeline of the request, under the same time axis as the heartbeat, and the way to it in Jaeger.

mod rows;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use flatline_core::{Analysis, Finding, Kind, Range, What as Became, compare, texts};
use rune::{El, Tx};

use crate::controls::{Look, button, disabled, icons};
use crate::state::{Pane, State};
use crate::tabs::Tab;
use crate::theme::Layout;
use crate::toast::Toast;

use rows::{REQUEST, Rows, What};
pub(crate) use view::{ROW, inspector_height, view};

/// What is selected and unfolded in it. Starts anew for another request.
#[derive(Default)]
pub(crate) struct Trace {
    /// The ID of the finding that it was opened from. Its rows are marked.
    finding: Option<String>,
    /// The last load of the page that had it, when this one doesn't.
    had_it: Option<Arc<Analysis>>,
    /// The key of the selected row, or `None` for the row to start on.
    row: Option<u64>,
    /// The key of the row that a click selected: that one doesn't have to be brought into sight.
    clicked: Option<u64>,
    /// What was folded and unfolded by hand, by the key of the row.
    open: HashMap<u64, bool>,
    /// The key of the row under the pointer.
    over: Option<u64>,
    /// Goes up when other rows have to be made.
    version: u64,
    made: RefCell<Option<Made>>,
}

/// The keys of the selected row and of the one that a click selected.
pub(crate) type Selected = [Option<u64>; 2];

/// The rows, kept until something changes them.
struct Made {
    analysis: Arc<Analysis>,
    version: u64,
    whole: Rc<Rows>,
    /// Those in this part of the request.
    part: Option<Range>,
    rows: Rc<Rows>,
}

impl Trace {
    fn fold(&mut self, key: u64, open: bool) {
        self.open.insert(key, open);
        self.version += 1;
    }

    /// The rows move away from under the pointer.
    pub fn leave_row(&mut self) {
        self.over = None;
    }

    pub fn selected(&self) -> Selected {
        [self.row, self.clicked]
    }

    pub fn select(&mut self, [row, clicked]: Selected) {
        (self.row, self.clicked) = (row, clicked);
    }
}

impl State {
    fn rows(&self) -> Option<Rc<Rows>> {
        let analysis = self.analysis()?;
        let (trace, part) = (&self.trace, self.part());
        let mut made = trace.made.borrow_mut();
        let known = made
            .as_ref()
            .filter(|made| Arc::ptr_eq(&made.analysis, analysis) && made.version == trace.version);
        if let Some(made) = known.filter(|made| made.part == part) {
            return Some(made.rows.clone());
        }
        let whole = match known {
            Some(made) => made.whole.clone(),
            None => Rc::new(Rows::new(analysis, finding(self), &trace.open)),
        };
        let rows = match part {
            Some(part) => Rc::new(whole.within(&analysis.tree, &part)),
            None => whole.clone(),
        };
        *made = Some(Made {
            analysis: analysis.clone(),
            version: trace.version,
            whole,
            part,
            rows: rows.clone(),
        });
        Some(rows)
    }

    /// Where the selected row is. When a new load of the page doesn't have it: the first one of the finding.
    fn row(&self, rows: &Rows) -> usize {
        let selected = self.trace.row.and_then(|key| rows.position(key));
        let first = || rows.first_marked(finding(self)?.kind);
        selected.or_else(first).unwrap_or(0)
    }
}

/// The finding that is marked in the trace.
pub(crate) fn finding(state: &State) -> Option<&Finding> {
    let id = state.trace.finding.as_ref()?;
    state.analysis()?.findings.iter().find(|finding| finding.id == *id)
}

/// Whether a new load of the page doesn't have the finding any more.
fn is_lost(state: &State) -> bool {
    state.trace.finding.is_some() && finding(state).is_none()
}

/// What became of a finding that this load doesn't have.
fn lost(state: &State, now: &Analysis) -> Option<String> {
    let before = state.trace.had_it.as_ref().filter(|_| is_lost(state))?;
    let id = state.trace.finding.as_ref()?;
    let at = before.findings.iter().position(|finding| finding.id == *id)?;
    let label = before.findings[at].kind.label();
    if now.request.partial {
        return Some(format!("{label} isn’t in this part"));
    }
    let changes = compare(before, now).changes;
    let change = changes.iter().find(|change| change.pinned.contains(&at));
    Some(match change.map(|change| change.what) {
        Some(Became::Gone) => format!("{label} is gone in this request"),
        Some(_) => format!("{label} is under its limit in this request"),
        // This load failed, for one.
        None => format!("{label} isn’t in this request"),
    })
}

/// Another load of the page is there. The finding can be gone, or be the same problem under another ID.
fn follow_finding(state: &mut State, before: &Arc<Analysis>, now: &Analysis) {
    if !is_lost(state) {
        state.trace.had_it = None;
        return;
    }
    let position = |analysis: &Analysis| {
        let mut findings = analysis.findings.iter();
        findings.position(|finding| Some(&finding.id) == state.trace.finding.as_ref())
    };
    if position(before).is_some() {
        state.trace.had_it = Some(before.clone());
    }
    let had_it = state.trace.had_it.as_ref().filter(|_| !now.request.partial);
    let Some((had_it, at)) = had_it.and_then(|had_it| Some((had_it, position(had_it)?))) else {
        return;
    };
    let changes = compare(had_it, now).changes;
    let change = changes.iter().find(|change| change.pinned.contains(&at));
    if let Some(same) = change.and_then(|change| change.current.first()) {
        state.trace.finding = Some(now.findings[*same].id.clone());
        state.trace.had_it = None;
    }
}

/// Its tab was chosen. From a finding that shows where in the request it happens.
pub(crate) fn open(state: &mut State) {
    if state.tab != Tab::Trace {
        let finding = state.finding().filter(|_| state.tab == Tab::Findings);
        state.trace.finding = finding.map(|finding| finding.id.clone());
        state.trace.had_it = None;
        // What was folded by hand can hide it.
        state.trace.open.retain(|_, open| *open);
        state.trace.row = None;
        state.trace.clicked = None;
        state.trace.version += 1;
    }
    state.trace.over = None;
    state.tab = Tab::Trace;
    state.go_to_main();
}

/// To the finding that it was opened from. When that is gone, to the findings as they opened.
pub(crate) fn back(state: &mut State, tx: &mut Tx) {
    if state.trace.finding.is_none() {
        return;
    }
    if let Some(id) = finding(state).map(|finding| finding.id.clone()) {
        tx.scroll_into_view_in("findings", id.clone());
        // It is still selected, unless a new load of the page put another one there.
        if state.finding.as_ref() != Some(&id) {
            state.select_finding(&id);
        }
    }
    state.trace.finding = None;
    state.trace.had_it = None;
    state.trace.version += 1;
    state.tab = Tab::Findings;
    state.go_to_main();
    state.pointer = None;
}

/// For another request, which has nothing to do with what was selected.
pub(crate) fn reset(state: &mut State, tx: &mut Tx) {
    state.trace = Trace::default();
    tx.scroll_to_instant("trace", 0.0, 0.0);
}

/// New data is there. When it is more of the same trace, its rows can hang elsewhere, but are still selected and
/// unfolded as they were.
pub(crate) fn received(state: &mut State) {
    let Some(made) = state.trace.made.take() else { return };
    let Some(now) = &state.analysis().cloned() else { return };
    if Arc::ptr_eq(&made.analysis, now) {
        state.trace.made = RefCell::new(Some(made));
        return;
    }
    follow_finding(state, &made.analysis, now);
    if made.analysis.request.trace_id != now.request.trace_id {
        return;
    }
    let selected = state.trace.row.and_then(|key| made.whole.position(key));
    let (open, row) = made
        .whole
        .found_again(&made.analysis, now, finding(state), &state.trace.open, selected);
    state.trace.open = open;
    // The request itself is always the first row.
    state.trace.row = row.or(state.trace.row);
}

/// Selects what ran at this moment.
pub(crate) fn select_at(state: &mut State, ms: f64) {
    let Some((rows, analysis)) = state.rows().zip(state.analysis()) else {
        return;
    };
    let at = rows.at(&analysis.tree, ms);
    state.trace.row = Some(rows.lines[at].key);
    state.trace.clicked = None;
    state.pane = Pane::Main;
}

// ------------------------------------------------------------ in the heartbeat

/// What is marked in the heartbeat while this tab is open.
pub(crate) fn marked(state: &State, analysis: &Analysis) -> Vec<Range> {
    let Some(rows) = state.rows() else { return Vec::new() };
    ranges(state, analysis, &rows, state.row(&rows))
}

/// The part of the request that is under the pointer in the rows.
pub(crate) fn peek(state: &State, analysis: &Analysis) -> Vec<Range> {
    let over = || {
        let rows = state.rows()?;
        let at = rows.position(state.trace.over?)?;
        let is_new = at != 0 && at != state.row(&rows);
        is_new.then(|| ranges(state, analysis, &rows, at))
    };
    over().unwrap_or_default()
}

fn ranges(state: &State, analysis: &Analysis, rows: &Rows, at: usize) -> Vec<Range> {
    let line = &rows.lines[at];
    match line.what {
        _ if line.marked || line.what == What::Request => {
            let finding = finding(state);
            finding.map(|finding| finding.ranges.clone()).unwrap_or_default()
        }
        What::NothingMeasured => vec![Range {
            start_ms: line.from_ms,
            end_ms: line.to_ms,
        }],
        _ => analysis.tree.stretches(&line.spans),
    }
}

/// The finding that has its name above the heartbeat: not when a row is selected that has nothing to do with it.
pub(crate) fn named(state: &State) -> Option<&Finding> {
    let rows = state.rows()?;
    let line = &rows.lines[state.row(&rows)];
    finding(state).filter(|_| line.marked || line.key == REQUEST)
}

/// What stands above the marked part of the heartbeat, when that isn't the name of a finding.
pub(crate) fn label(state: &State) -> Option<String> {
    let rows = state.rows()?;
    let line = &rows.lines[state.row(&rows)];
    (named(state).is_none_or(|finding| finding.kind == Kind::Error) && line.key != REQUEST).then(|| stretch(line))
}

/// `706 ms to 1.65 s`.
fn stretch(line: &rows::Line) -> String {
    format!("{} to {}", texts::time(line.from_ms), texts::time(line.to_ms))
}

// ------------------------------------------------------------ keys and buttons

/// `E`: all that is known about the selected row, or one line of it.
pub(crate) fn toggle_text(state: &mut State, tx: &mut Tx) {
    state.whole_sql = !state.whole_sql;
    // That takes room from the rows.
    if let Some(row) = selected_row(state) {
        tx.scroll_into_view_in("trace", row);
    }
}

/// The key of the element of the selected row.
pub(crate) fn selected_row(state: &State) -> Option<String> {
    let rows = state.rows()?;
    Some(view::element_key(rows.lines[state.row(&rows)].key))
}

/// This many rows further.
pub(crate) fn step(state: &mut State, by: isize) {
    if let Some(rows) = state.rows() {
        let next = state.row(&rows).saturating_add_signed(by).min(rows.lines.len() - 1);
        select(state, &rows, next);
    }
}

fn select(state: &mut State, rows: &Rows, at: usize) {
    state.trace.row = Some(rows.lines[at].key);
    state.trace.clicked = None;
}

/// Whether the selected row is unfolded. `None` when there is nothing to unfold: the request itself always is.
pub(crate) fn is_unfolded(state: &State) -> Option<bool> {
    let rows = state.rows()?;
    let line = &rows.lines[state.row(&rows)];
    line.open.filter(|_| line.what != What::Request)
}

/// `Enter`: folds the selected row, or unfolds it.
pub(crate) fn toggle(state: &mut State) {
    if let Some((open, rows)) = is_unfolded(state).zip(state.rows()) {
        let at = state.row(&rows);
        state.trace.fold(rows.lines[at].key, !open);
        select(state, &rows, at);
    }
}

/// Unfolds the selected row, or goes into it.
pub(crate) fn unfold(state: &mut State) {
    let Some(rows) = state.rows() else { return };
    let is_request = rows.lines[state.row(&rows)].what == What::Request;
    match is_unfolded(state) {
        Some(false) => toggle(state),
        Some(true) => step(state, 1),
        None if is_request => step(state, 1),
        None => {}
    }
}

/// Folds the selected row, or goes to the one around it. False when there is none.
pub(crate) fn fold(state: &mut State) -> bool {
    let Some(rows) = state.rows() else { return false };
    let at = state.row(&rows);
    let depth = rows.lines[at].depth;
    if is_unfolded(state) == Some(true) {
        toggle(state);
        return true;
    }
    let around = rows.lines[..at].iter().rposition(|other| other.depth < depth);
    if let Some(around) = around {
        select(state, &rows, around);
    }
    around.is_some()
}

/// The SQL of the selected row, in full.
pub(crate) fn sql(state: &State) -> Option<String> {
    let (rows, analysis) = (state.rows()?, state.analysis()?);
    view::sql(analysis, &rows, state.row(&rows))
}

/// Beside the tabs.
pub(crate) fn back_button(state: &State, layout: &Layout) -> Option<El> {
    let is_here = state.tab == Tab::Trace && state.trace.finding.is_some();
    let place = if is_lost(state) {
        "Back to the findings"
    } else {
        "Back to the finding"
    };
    // In a small window what isn't measured has to fit beside it.
    let label = layout.pick("Back", place);
    is_here.then(|| button("back", Some(&icons::BACK), label, place, Look::Plain, back).help_keys(["Esc"]))
}

/// In the toolbar.
pub(crate) fn jaeger_button(state: &State, layout: &Layout) -> El {
    let label = layout.pick("", "Jaeger");
    let icon = Some(&icons::OUT);
    if !has_jaeger(state) {
        return disabled("jaeger", icon, label, NO_JAEGER, Look::Normal);
    }
    button(
        "jaeger",
        icon,
        label,
        "Open this request in Jaeger",
        Look::Normal,
        open_in_jaeger,
    )
    .help_keys(["O"])
}

/// Whether this trace can be opened there.
pub(crate) fn has_jaeger(state: &State) -> bool {
    url(state).is_some() && !state.snapshot.is_old()
}

fn url(state: &State) -> Option<String> {
    let request = &state.analysis()?.request;
    state.snapshot.project()?.trace_url(&request.trace_id)
}

const NO_JAEGER: &str = "Jaeger doesn’t answer";

/// The only place that leaves the window: the browser may have to do this in another way.
pub(crate) fn open_in_jaeger(state: &mut State, tx: &mut Tx) {
    if state.analysis().is_some() && !has_jaeger(state) {
        state.toast = Some(Toast::new(NO_JAEGER, false, tx));
    } else if let Some(url) = url(state) {
        // Only refuses what is no web address, and this always is one.
        let _ = tx.open_url(&url);
    }
}

/// Beside a finding.
pub(crate) fn show_button() -> El {
    let help = "Mark this finding in the trace";
    button(
        "to-trace",
        Some(&icons::TRACE),
        "Show in trace",
        help,
        Look::Normal,
        |state, _| open(state),
    )
    .help_keys(["Enter"])
}
