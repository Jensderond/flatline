//! The pinned request beside the one on screen, and pinning itself.

use std::sync::Arc;

use flatline_core::{
    Analysis, Change, Comparison, Figure, Finding, Kind, Unit, Verdict, What, compare, same_page, texts,
};
use rune::{El, ScrollSpec, Span, TextStyle, Tx, col, el, rich, row, text};

use crate::controls::{Look, button, disabled, edge_below, edge_right, icons, list, list_row, tile_in};
use crate::state::{Pane, State};
use crate::tabs::{self, Tab};
use crate::theme::*;
use crate::toast::Toast;
use crate::{menu, names};

/// What is selected in it, and what was asked about pinning.
#[derive(Default)]
pub(crate) struct Compare {
    /// The ID of the finding in the selected row.
    row: Option<String>,
    /// Set while a finding that was opened from here is on screen.
    back: Option<Back>,
    asked: Option<Asked>,
    /// The trace ID that was pinned before the last change.
    before: Option<String>,
}

/// Which request to go back to.
enum Back {
    /// The one on screen: only the tab changed.
    Same,
    /// The newest of the page, which can be another one by now.
    Newest,
    Request(String),
}

/// A change of the pin that isn't in the data yet.
struct Asked {
    wanted: Option<String>,
    /// What to say when it is done.
    done: String,
    before: Option<String>,
}

impl Compare {
    /// Something else was chosen, so there is no way back.
    pub fn leave(&mut self) {
        self.back = None;
    }

    /// For the answer about a pin.
    pub fn is_waiting(&self) -> bool {
        self.asked.is_some()
    }
}

// ---------------------------------------------------------------- which two

fn id(analysis: &Analysis) -> &str {
    &analysis.request.trace_id
}

/// The pinned request, if the tab is open and the one on screen can be compared with it.
pub(crate) fn beside(state: &State) -> Option<&Arc<Analysis>> {
    let now = state.analysis()?;
    let pinned = state.snapshot.pinned.as_ref()?;
    let comparable = same_page(&now.request, &pinned.request) && id(now) != id(pinned) && is_whole(now);
    (state.tab == Tab::Compare && comparable).then_some(pinned)
}

/// Whether it can be pinned or compared: all of it is here.
pub(crate) fn is_whole(analysis: &Analysis) -> bool {
    !analysis.request.partial && analysis.too_large.is_none()
}

/// Whether someone reads a comparison, or waits for one: then other pages don't come in between.
pub(crate) fn is_read(state: &State) -> bool {
    let both = state.analysis().zip(state.snapshot.pinned.as_ref());
    both.is_some_and(|(now, pinned)| same_page(&now.request, &pinned.request))
}

/// The newest request of the pinned page, apart from the pinned one itself.
fn newest(state: &State) -> Option<&Arc<Analysis>> {
    let pinned = state.snapshot.pinned.as_ref()?;
    let mut requests = state.snapshot.requests.iter().filter(|other| other.too_large.is_none());
    requests.find(|other| id(other) != id(pinned) && same_page(&other.request, &pinned.request))
}

/// What to call the request on screen. An older one than the pinned isn't "now".
pub(crate) fn later(now: &Analysis, pinned: &Analysis) -> &'static str {
    if now.request.started_at_ms >= pinned.request.started_at_ms {
        "Now"
    } else {
        "This"
    }
}

/// The finding that a row is about: the current one, or the pinned one when there is none.
fn finding_of<'a>(change: &Change, now: &'a Analysis, pinned: &'a Analysis) -> &'a Finding {
    match change.current.first() {
        Some(i) => &now.findings[*i],
        None => &pinned.findings[change.pinned[0]],
    }
}

// ---------------------------------------------------------------- pinning

/// Asks to pin another request, or none.
fn ask(state: &mut State, wanted: Option<String>, done: String, before: Option<String>, tx: &Tx) {
    let Some(project) = state.snapshot.open.clone() else {
        return;
    };
    let seen = state.snapshot.pinned.as_ref().map(|pinned| id(pinned));
    state.source.pin(&project, wanted.as_deref(), seen);
    // Mostly this is there for a moment only, but Jaeger can take longer.
    let doing = if wanted.is_some() { "Pinning…" } else { "Unpinning…" };
    state.toast = Some(Toast::busy(doing, tx));
    state.compare.asked = Some(Asked { wanted, done, before });
}

/// Pins the request on screen, or unpins it.
pub(crate) fn pin(state: &mut State, tx: &mut Tx) {
    let Some(now) = state.analysis() else { return };
    let pinned = state.snapshot.pinned.as_ref();
    if pinned.is_some_and(|pinned| id(pinned) == id(now)) {
        return unpin(state, tx);
    }
    if !is_whole(now) {
        state.toast = Some(Toast::new(not_whole(now, tx.unix_ms()), false, tx));
        return;
    }
    let done = match pinned {
        None => "Pinned".to_owned(),
        Some(old) => {
            let (age, _) = names::age(old.request.started_at_ms, tx.unix_ms());
            format!("Pinned instead of {}, {age}", texts::time(old.totals.duration_ms))
        }
    };
    let (wanted, before) = (id(now).to_owned(), pinned.map(|old| id(old).to_owned()));
    ask(state, Some(wanted), done, before, tx);
}

pub(crate) fn unpin(state: &mut State, tx: &mut Tx) {
    if let Some(before) = state.snapshot.pinned.as_ref().map(|old| id(old).to_owned()) {
        ask(state, None, "Unpinned".to_owned(), Some(before), tx);
    }
}

/// While its message is there, the last change can be undone.
pub(crate) fn undo(state: &mut State, tx: &mut Tx) {
    let shown = state.toast.as_ref();
    let can = shown.is_some_and(|toast| toast.undo && !toast.is_over(tx.unix_ms()));
    if let Some(before) = state.compare.before.take_if(|_| can) {
        ask(state, Some(before), "Pinned again".to_owned(), None, tx);
        if tx.focused() == Some("undo") {
            state.focus_list(tx);
        }
    }
}

/// Says what became of the change that was asked for, once the new data tells.
pub(crate) fn answered(state: &mut State, tx: &mut Tx) {
    let pinned = state.snapshot.pinned.as_ref().map(|pinned| id(pinned));
    let compare = &mut state.compare;
    if let Some(asked) = compare.asked.take_if(|asked| asked.wanted.as_deref() == pinned) {
        state.toast = Some(Toast::new(asked.done, asked.before.is_some(), tx));
        compare.before = asked.before;
    } else if let Some(problem) = &state.snapshot.pin_problem
        && compare.asked.take().is_some()
    {
        state.toast = Some(Toast::new(problem.clone(), false, tx));
    }
}

/// Why a request can't be pinned.
fn not_whole(now: &Analysis, now_ms: i64) -> &'static str {
    if now.too_large.is_some() {
        "This request is too large to pin"
    } else if names::is_coming_in(now, now_ms) {
        "Wait until the whole request is in"
    } else {
        "The end of this request never came in, so it can’t be pinned"
    }
}

const KEEP: &str = "Keep this request to compare with";

/// In the toolbar.
pub(crate) fn pin_button(state: &State, layout: &Layout) -> El {
    let Some(now) = state.analysis() else { return el() };
    let (label, help, look) = match &state.snapshot.pinned {
        None => ("Pin", KEEP.to_owned(), Look::Normal),
        Some(pinned) if id(pinned) == id(now) => ("Pinned", "Unpin this request".to_owned(), Look::On),
        Some(pinned) => {
            let time = texts::time(pinned.totals.duration_ms);
            let help = format!("Replaces the pinned {}, {time}", pinned.request.path);
            (layout.pick("Pin instead", "Pin this instead"), help, Look::Normal)
        }
    };
    if !is_whole(now) {
        return disabled(
            "pin",
            Some(&icons::PIN),
            label,
            not_whole(now, state.window.now_ms.get()),
            look,
        );
    }
    button("pin", Some(&icons::PIN), label, &help, look, pin).help_keys(["P"])
}

/// Beside the tabs.
pub(crate) fn unpin_button(state: &State) -> Option<El> {
    let shown = state.tab == Tab::Compare && state.snapshot.pinned.is_some();
    shown.then(|| button("unpin", None, "Unpin", FORGET, Look::Plain, unpin).help_keys(["U"]))
}

const FORGET: &str = "Unpin the pinned request";

// ---------------------------------------------------------------- to a finding and back

/// Shows the finding of the selected row, in the request that has it.
pub(crate) fn open_row(state: &mut State, tx: &mut Tx) {
    let (Some(now), Some(pinned)) = (state.analysis().cloned(), beside(state).cloned()) else {
        return;
    };
    let changes = compare(&pinned, &now).changes;
    let chosen = changes.iter().find(|change| {
        let finding = finding_of(change, &now, &pinned);
        Some(&finding.id) == state.compare.row.as_ref()
    });
    let Some(change) = chosen else { return };
    let back = if !change.current.is_empty() {
        Back::Same
    } else {
        let is_newest = newest(state).is_some_and(|newest| id(newest) == id(&now));
        state.select_request(id(&pinned), tx);
        if is_newest {
            Back::Newest
        } else {
            Back::Request(id(&now).to_owned())
        }
    };
    let finding = finding_of(change, &now, &pinned).id.clone();
    state.select_finding(&finding);
    tabs::open(state, Tab::Findings);
    state.compare.back = Some(back);
    tx.scroll_into_view_in("findings", finding);
}

/// To the row where the finding on screen was opened.
pub(crate) fn back(state: &mut State, tx: &mut Tx) {
    let Some(back) = state.compare.back.take() else { return };
    let request = match back {
        Back::Newest => newest(state).map(|newest| id(newest).to_owned()),
        Back::Request(id) => state.snapshot.request(&id).map(|_| id),
        Back::Same => None,
    };
    if let Some(request) = request {
        state.select_request(&request, tx);
    }
    tabs::open(state, Tab::Compare);
    if let Some(row) = state.compare.row.clone() {
        tx.scroll_into_view_in("changes", row_key(&row));
    }
}

/// Beside the tabs.
pub(crate) fn back_button(state: &State, layout: &Layout) -> Option<El> {
    state.compare.back.as_ref().filter(|_| state.tab == Tab::Findings)?;
    let place = "Back to compare";
    let label = layout.pick("Back", place);
    Some(button("back", Some(&icons::BACK), label, place, Look::Plain, back).help_keys(["Esc"]))
}

/// Shows the last request of the pinned page.
fn compare_newest(state: &mut State, tx: &mut Tx) {
    if let Some(newest) = newest(state).map(|newest| id(newest).to_owned()) {
        state.select_request(&newest, tx);
        state.go_to_main();
    }
}

/// `Enter`: opens the selected finding, or goes to what can be compared.
pub(crate) fn enter(state: &mut State, tx: &mut Tx) {
    if beside(state).is_some() {
        open_row(state, tx);
    } else if other_page(state) {
        compare_newest(state, tx);
    }
}

/// The finding of the selected row, to copy, or why that makes no sense. `None` when nothing is compared.
pub(crate) fn chosen(state: &State) -> Option<Result<&Finding, &'static str>> {
    let (now, pinned) = (state.analysis()?, beside(state)?);
    let Some(row) = &state.compare.row else {
        return Some(Err("Select a finding first"));
    };
    let mut findings = now.findings.iter();
    if let Some(finding) = findings.find(|finding| finding.id == *row) {
        return Some(Ok(finding));
    }
    let was_there = pinned.findings.iter().any(|finding| finding.id == *row);
    Some(Err(if was_there {
        "This finding is gone, so there is nothing to fix"
    } else {
        "Select a finding first"
    }))
}

/// The key of the element of the selected row.
pub(crate) fn selected_row(state: &State) -> Option<String> {
    beside(state)?;
    state.compare.row.as_deref().map(row_key)
}

/// This many rows further.
pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
    let (Some(now), Some(pinned)) = (state.analysis(), beside(state)) else {
        return;
    };
    let changes = compare(pinned, now).changes;
    let ids: Vec<&String> = changes
        .iter()
        .map(|change| &finding_of(change, now, pinned).id)
        .collect();
    let at = ids.iter().position(|id| Some(*id) == state.compare.row.as_ref());
    let next = at.map_or(0, |at| at.saturating_add_signed(by).min(ids.len().saturating_sub(1)));
    if let Some(id) = ids.get(next).map(|id| (*id).clone()) {
        tx.scroll_into_view_in("changes", row_key(&id));
        state.compare.row = Some(id);
    }
}

// ---------------------------------------------------------------- the tab

/// Until a request says which page it is, it isn't another one.
fn other_page(state: &State) -> bool {
    let both = state.analysis().zip(state.snapshot.pinned.as_ref());
    both.is_some_and(|(now, pinned)| !now.request.path.is_empty() && !same_page(&now.request, &pinned.request))
}

/// Under the tabs.
pub(crate) fn view(state: &State, now: &Analysis, layout: &Layout) -> El {
    if let Some(pinned) = beside(state) {
        let comparison = compare(pinned, now);
        return row()
            .key("comparison")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(figures_beside(&comparison, now, pinned, layout))
            .child(changes(state, &comparison, now, pinned, layout));
    }
    let unpin = || button("unpin-here", None, "Unpin", FORGET, Look::Normal, unpin).help_keys(["U"]);
    let Some(pinned) = &state.snapshot.pinned else {
        let pin = match now.request.partial {
            true => disabled(
                "pin-here",
                Some(&icons::PIN),
                PIN_THIS,
                not_whole(now, state.window.now_ms.get()),
                Look::Main,
            ),
            false => button("pin-here", Some(&icons::PIN), PIN_THIS, KEEP, Look::Main, pin).help_keys(["P"]),
        };
        let (title, words) = match &state.snapshot.pin_problem {
            Some(problem) => (
                "Nothing to compare with",
                format!("{problem}. Pin a request to start again."),
            ),
            None => ("Nothing is pinned yet", HOW.to_owned()),
        };
        return blank(title, text(words), vec![pin], layout);
    };
    if id(pinned) == id(now) {
        return blank("This is the pinned request", text(RELOAD), vec![unpin()], layout);
    }
    if other_page(state) {
        let last = newest(state).map(|_| {
            let label = format!(
                "Compare the last {}",
                names::middle(&pinned.request.path, |path| path.len() <= 40)
            );
            let help = "Go back to the page you pinned";
            button("last", None, &label, help, Look::Main, compare_newest).help_keys(["Enter"])
        });
        let buttons = last.into_iter().chain([unpin()]).collect();
        return blank("Two pages can’t be compared", which(pinned, now), buttons, layout);
    }
    blank("This request isn’t complete", text(INCOMPLETE), vec![unpin()], layout)
}

const PIN_THIS: &str = "Pin this request";
const HOW: &str = "Pin this request, change the code and load the page again. Flatline then shows what got better, \
worse or is gone.";
const RELOAD: &str = "Change the code and load the page again. The new request appears next to this one by itself.";
const INCOMPLETE: &str = "Part of it is still coming in, or it broke off. Without that part it would look faster than \
it is.";

/// Which two pages these are.
fn which(pinned: &Analysis, now: &Analysis) -> El {
    let mut words = String::new();
    let mut spans = Vec::new();
    let other_site = pinned.request.host != now.request.host;
    for (before, request, after) in [
        ("The pinned request is ", &pinned.request, ", this one is "),
        ("", &now.request, "."),
    ] {
        words.push_str(before);
        let start = words.len();
        let address = if other_site {
            request.full_address()
        } else {
            request.address()
        };
        words.push_str(&format!("{} {address}", request.method));
        spans.push(Span::new(start, words.len()).mono().size(12.0).color(color(INK)));
        words.push_str(after);
    }
    rich(words, spans).wrap_anywhere()
}

/// When there is nothing to compare.
fn blank(title: &'static str, words: El, buttons: Vec<El>, layout: &Layout) -> El {
    let title = text(title).role("heading").font(ui(21.0, 24.0, 650.0));
    let words = words.font(ui(14.0, 21.0, 400.0)).color(color(SOFT)).wrap();
    col()
        .key("blank")
        .w(620.0)
        .px(20.0)
        .py(26.0)
        .child(title.color(color(INK)))
        .child(words.mt(6.0))
        .child(row().mt(layout.pick(12.0, 18.0)).gap(8.0).children(buttons))
}

// ---------------------------------------------------------------- the figures

fn figures_beside(comparison: &Comparison, now: &Analysis, pinned: &Analysis, layout: &Layout) -> El {
    let (x, top, gap) = layout.pick((18.0, 12.0, 8.0), (20.0, 16.0, 12.0));
    // A sentence is longer than a difference.
    let (size, line) = if comparison.other_outcome {
        (22.0, 27.0)
    } else {
        (34.0, 38.0)
    };
    let headline = text(comparison.headline.clone())
        .role("heading")
        .font(ui(size, line, 800.0).tracking(size * -0.02))
        .color(color(INK))
        .wrap()
        .ml(-1.0);
    let mut real = comparison.changes.iter().filter(|change| !change.dev);
    let changed = comparison.other_outcome || real.any(|change| change.what != What::Same);
    // Next to "About as fast" the figures below are easily missed, and fewer queries are a gain all the same.
    let is_hidden = comparison.verdict == Verdict::NoDifference && !comparison.counts.is_empty();
    let words = if is_hidden {
        format!("{} {}", comparison.counts_text(), comparison.summary)
    } else {
        comparison.summary.clone()
    };
    let changed = changed || is_hidden;
    let summary = text(words).font(BODY).color(color(if changed { INK } else { SOFT }));
    let small = ui(12.0, 17.0, 400.0);
    let note = |words: &str| text(words.to_owned()).font(small).color(color(SOFT)).wrap().max_w(NOTE);
    let measured = |figure: &Figure| figure.pinned.is_some() && figure.current.is_some();
    let width = ((layout.left - 41.0) * 0.195).round();
    let widths = if comparison.figures.iter().all(measured) {
        [width; 3]
    } else {
        // Has room for "not measured".
        [width.max(80.0), width.max(80.0), 58.0]
    };
    let change = if comparison.other_outcome { "" } else { "Change" };
    let head = ["", "Pinned", later(now, pinned), change];
    let head = head.map(|words| text(words).font(ui(12.0, 22.0, 400.0)).color(color(SOFT)));
    let body = col()
        .child(headline)
        .child(summary.wrap().mt(2.0))
        .children(comparison.other_values.as_ref().map(|words| {
            let words = text(words.clone()).font(BODY).color(color(INK));
            words.wrap_anywhere().mt(2.0).key("other-values")
        }))
        .child(columns(head, widths).h(22.0).mt(gap))
        .children(
            comparison
                .figures
                .iter()
                .map(|figure| figure_row(figure, !comparison.other_outcome, widths, layout)),
        )
        .children(unmeasured(pinned, now).map(|words| note(&words).mt(12.0)))
        .child(note(&comparison.note).mt(12.0));
    let scroll = col()
        .key("measure")
        .w(layout.left - 1.0)
        .h_full()
        .px(x)
        .pt(top)
        .pb(12.0)
        .scroll(ScrollSpec::default())
        .child(body);
    el().w(layout.left).h_full().child(scroll).child(edge_right(HAIR))
}

/// A name and three columns of figures.
fn columns(cells: [El; 4], widths: [f32; 3]) -> El {
    let [name, pinned, now, change] = cells;
    let cell = |cell: El, width: f32| row().w(width).justify_end().child(cell);
    row()
        .items_center()
        .child(row().grow(1.0).child(name))
        .child(cell(pinned, widths[0]))
        .child(cell(now, widths[1]))
        .child(cell(change, widths[2]))
}

/// `claims`: say how much it changed.
fn figure_row(figure: &Figure, claims: bool, widths: [f32; 3], layout: &Layout) -> El {
    let show = |value: f64| match figure.unit {
        Unit::Ms => texts::time(value),
        Unit::Count => texts::count(value as usize),
        Unit::Bytes => texts::size(value as u64),
    };
    let cell = |words: String, weight: f32, ink: u32| text(words).font(figures(14.0, 18.0, weight)).color(color(ink));
    let value = |value: Option<f64>, weight: f32, ink: u32| match value {
        Some(value) => cell(show(value), weight, ink),
        None => text("not measured").font(ui(12.0, 18.0, 400.0)).color(color(SOFT)),
    };
    let change = figure.pinned.zip(figure.current).map(|(was, now)| match figure.change {
        // Not a change that can't be seen in the two figures.
        _ if show(was) == show(now) => "same".to_owned(),
        Some(change) => {
            // From ten times as much on, a percentage says little and gets too long.
            let times = change + 1.0;
            let sign = if change < 0.0 { '−' } else { '+' };
            if times >= 10.0 {
                format!("{}×", texts::count(times.round() as usize))
            } else {
                format!("{sign}{:.0}%", change.abs() * 100.0)
            }
        }
        None if was == 0.0 && now > 0.0 => format!("+{}", show(now)),
        None => "same".to_owned(),
    });
    let change = change.filter(|_| claims).unwrap_or_default();
    let ink = if change == "same" { SOFT } else { INK };
    columns(
        [
            cell(figure.name.clone(), 400.0, SOFT),
            value(figure.pinned, 400.0, SECOND),
            value(figure.current, 700.0, INK),
            cell(change, 400.0, ink),
        ],
        widths,
    )
    .key(format!("figure-{}", figure.name))
    .h(layout.pick(24.0, 27.0))
    .child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(color(HAIR)))
}

/// That findings about templates and files are missing, when only one of the two measured them.
fn unmeasured(pinned: &Analysis, now: &Analysis) -> Option<String> {
    let measured = |analysis: &Analysis| analysis.totals.templates.is_some() && analysis.totals.files.is_some();
    let which = match (measured(pinned), measured(now)) {
        (true, false) => "This request",
        (false, true) => "The pinned request",
        _ => return None,
    };
    Some(format!(
        "{which} has no figures for templates and files, so findings about those aren’t compared."
    ))
}

// ---------------------------------------------------------------- the changes

const COLUMN: f32 = 72.0;
/// The widest line under the figures, so that no single word is left for the next one.
const NOTE: f32 = 380.0;
/// The height of a row.
pub(crate) const ROW: f32 = 34.0;

fn changes(state: &State, comparison: &Comparison, now: &Analysis, pinned: &Analysis, layout: &Layout) -> El {
    let first = layout.pick(104.0, 108.0);
    let small = |words: &'static str| text(words).font(ui(12.0, 18.0, 400.0)).color(color(SOFT));
    let right = |cell: El| row().w(COLUMN).justify_end().child(cell);
    let head = row()
        .h(30.0)
        .px(20.0)
        .items_center()
        .child(small("Change").w(first))
        .child(small("Finding").grow(1.0))
        .child(right(small("Pinned")))
        .child(right(small(later(now, pinned))))
        .child(edge_below(HAIR));
    let rows = comparison
        .changes
        .iter()
        .map(|change| change_row(state, change, now, pinned, first));
    let none = if comparison.other_outcome {
        "Findings aren’t compared: one of the two didn’t make the page."
    } else {
        "Neither request has findings."
    };
    let none = text(none).font(BODY).color(color(SOFT)).wrap();
    let height = state.window.heights[1].clone();
    let list = list(col().key("changes"), Pane::Main, "Changes", selected_row(state));
    let list = list
        .on_scroll_offset(move |place| height.set(place.viewport[1]))
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .py(6.0)
        .scroll(ScrollSpec::default())
        .scroll_margin(8.0)
        .children(rows)
        .children(comparison.changes.is_empty().then(|| none.px(12.0).py(10.0)));
    col().grow(1.0).min_w(0.0).h_full().child(head).child(list)
}

/// Not the ID itself: the list of findings has rows with that key.
fn row_key(finding: &str) -> String {
    format!("change-{finding}")
}

fn change_row(state: &State, change: &Change, now: &Analysis, pinned: &Analysis, first: f32) -> El {
    let finding = finding_of(change, now, pinned);
    let on = state.compare.row.as_ref() == Some(&finding.id);
    let active = on && state.pane == Pane::Main;
    let soft = if active { SOFT_ON } else { SOFT };
    let word = match change.what {
        What::Gone => "gone",
        What::Better => "better",
        What::New => "new",
        What::Worse => "worse",
        What::Same => "about the same",
    };
    let word = if change.alarm {
        tile_in(state.reds(), word, ui(14.0, 18.0, 700.0), 6.0)
    } else if change.what == What::Same || change.dev {
        text(word).font(BODY).color(color(soft))
    } else {
        text(word).font(ui(14.0, 18.0, 600.0)).color(color(INK))
    };
    let about = if finding.subject.is_empty() {
        names::about(finding)
    } else {
        finding.subject.clone()
    };
    let cost = |ms: Option<f64>, style: TextStyle, ink: u32| {
        ms.map(|ms| match finding.kind {
            Kind::Error => text("error").font(BODY).color(color(ink)),
            _ => text(texts::time(ms)).font(style).color(color(ink)),
        })
    };
    let styles = [(figures(14.0, 18.0, 400.0), SECOND), (figures(14.0, 18.0, 700.0), INK)];
    let [was, is] = match change.bytes {
        Some(bytes) => [0, 1].map(|i| Some(text(texts::size(bytes[i])).font(styles[i].0).color(color(styles[i].1)))),
        None => [
            cost(change.pinned_ms, styles[0].0, styles[0].1),
            cost(change.current_ms, styles[1].0, styles[1].1),
        ],
    };
    let is = is.unwrap_or_else(|| text("–").font(BODY).color(color(soft)));
    let right = |cell: Option<El>| row().w(COLUMN).justify_end().children(cell);
    let dev = change.dev.then(|| text("dev").font(BODY).color(color(SECOND)));
    let help = if change.current.is_empty() {
        "Double-click to see it in the pinned request"
    } else {
        "Double-click to see it"
    };
    let (chosen, opened) = (finding.id.clone(), finding.id.clone());
    let select = |state: &mut State, finding: &str| {
        state.pane = Pane::Main;
        state.compare.row = Some(finding.to_owned());
    };
    let with_menu = finding.id.clone();
    let shape = menu::on_row(row(), move |state, _| select(state, &with_menu))
        .key(row_key(&finding.id))
        .help(help)
        .help_keys(["Enter"])
        .h(ROW)
        .px(12.0)
        .items_center()
        .radius(7.0)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            select(state, &chosen);
        })
        .on_double_press(move |state: &mut State, tx: &mut Tx| {
            tx.instant();
            state.compare.row = Some(opened.clone());
            open_row(state, tx);
        })
        .child(row().w(first).child(word))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .pr(8.0)
                .gap(8.0)
                .child(text(finding.kind.label()).font(BODY).color(color(INK)))
                .children(dev)
                .child(text(about).font(BODY).color(color(soft)).truncate()),
        )
        .child(right(was))
        .child(right(Some(is)));
    list_row(shape, "changes", on, active, ROW_HOVER)
}
