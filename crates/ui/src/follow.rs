//! New data: which request comes on screen, and how its line draws itself.

use std::time::Duration;

use flatline_core::{Analysis, Problem, Request, same_page};
use rune::{El, Tx, el, row, text};

use crate::address;
use crate::command;
use crate::compare;
use crate::controls::{Look, button_led, icons, tile};
use crate::names;
use crate::pace;
use crate::part::Part;
use crate::snapshot::Snapshot;
use crate::state::{State, finding_ids};
use crate::tabs::Tab;
use crate::theme::*;
use crate::update;

// ---------------------------------------------------------------- the rule

/// What the window is used for when a request comes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The findings are as they opened.
    Watching,
    /// Someone reads a trace, a comparison, or a finding that they picked.
    Reading,
    /// An older request was selected by hand.
    LookingBack,
}

impl Use {
    /// `on`: no older request was selected. `compared`: there is something to compare with. `picked`: the finding
    /// was selected by hand or shows its prompt, or only a part of the request is shown. `scrolled`: its detail isn't
    /// at the top.
    fn of(on: bool, tab: Tab, compared: bool, picked: bool, scrolled: bool) -> Self {
        let reading = match tab {
            Tab::Findings => picked || scrolled,
            Tab::Trace => true,
            Tab::Compare => compared,
        };
        match (on, reading) {
            (false, _) => Self::LookingBack,
            (true, true) => Self::Reading,
            (true, false) => Self::Watching,
        }
    }

    fn now(state: &State) -> Self {
        let scrolled = state.finding().is_some() && state.window.scrolled.get()[0] > 0.0;
        let compared = compare::is_read(state);
        Self::of(
            state.follow.on,
            state.tab,
            compared,
            state.picked || state.prompt || state.part.shown.is_some(),
            scrolled,
        )
    }

    /// Whether a new request takes the place of the one on screen.
    fn lets_in(self, new: &Request, on_screen: &Request) -> bool {
        match self {
            Self::Watching => is_wanted(new, on_screen),
            Self::Reading => is_wanted(new, on_screen) && same_page(new, on_screen),
            Self::LookingBack => false,
        }
    }
}

/// Whether a request belongs in the place of another one when nobody is reading. Only one that started later does: older
/// ones can come in late.
fn is_wanted(new: &Request, on_screen: &Request) -> bool {
    is_known(new) && new.started_at_ms > on_screen.started_at_ms && new.takes_over(Some(on_screen))
}

/// While its last spans are missing, a request doesn't say which page it is.
fn is_known(request: &Request) -> bool {
    !request.partial || !request.path.is_empty()
}

// ---------------------------------------------------------------- what is remembered

pub(crate) struct Follow {
    /// New page loads take over, until an older request is selected.
    on: bool,
    /// Another project was asked for, and its requests aren't there yet.
    switching: bool,
    drawing: Drawing,
}

/// The line of a new request draws itself once.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drawing {
    Asked,
    /// Since this moment, and how much of it is there.
    Since(f64, f32),
    Done,
}

const DRAWING_SECONDS: f64 = 1.0;

impl Default for Follow {
    fn default() -> Self {
        Self {
            on: true,
            switching: false,
            drawing: Drawing::Done,
        }
    }
}

impl Follow {
    /// How much of the line is there, from 0 to 1.
    pub fn drawn(&self) -> f32 {
        match self.drawing {
            Drawing::Asked => 0.0,
            Drawing::Since(_, part) => part,
            Drawing::Done => 1.0,
        }
    }

    /// This request was selected by hand. Following goes on if no newer request would have taken its place.
    pub fn selected(&mut self, snapshot: &Snapshot, trace_id: &str) {
        self.on = newer_than(snapshot, trace_id).next().is_none();
        self.drawing = Drawing::Done;
    }

    /// Shows at once that another project was asked for: its requests come later.
    pub fn switch(&mut self, snapshot: &mut Snapshot, project: &str) {
        snapshot.open = Some(project.to_owned());
        snapshot.requests.clear();
        snapshot.problem = None;
        *self = Self {
            switching: true,
            ..Self::default()
        };
    }

    pub fn is_switching(&self) -> bool {
        self.switching
    }

    fn draw_on(&mut self, now: f64, at_once: bool) {
        let since = match self.drawing {
            Drawing::Since(since, _) => since,
            _ => now,
        };
        let part = ((now - since) / DRAWING_SECONDS) as f32;
        self.drawing = if part >= 1.0 || at_once {
            Drawing::Done
        } else {
            Drawing::Since(since, part)
        };
    }
}

/// The requests that belong in the place of this one, newest first. Work in the background doesn't count.
fn newer_than<'a>(snapshot: &'a Snapshot, trace_id: &str) -> impl Iterator<Item = &'a Request> {
    let on_screen = snapshot.request(trace_id).map(|analysis| &analysis.request);
    let requests = snapshot.requests.iter().map(|analysis| &analysis.request);
    requests.filter(move |request| on_screen.is_some_and(|on_screen| is_wanted(request, on_screen)))
}

/// How many requests wait behind the button in the toolbar.
pub(crate) fn newer(state: &State) -> usize {
    let on_screen = state.request.as_ref().filter(|_| !state.snapshot.is_old());
    on_screen.map_or(0, |id| newer_than(&state.snapshot, id).count())
}

/// `N`: back to the newest request, and to following.
pub(crate) fn show_newest(state: &mut State, tx: &mut Tx) {
    if address::is_lost(state) {
        return address::show_newest(state, tx);
    }
    if newer(state) == 0 {
        return;
    }
    let on_screen = state.request.clone().unwrap_or_default();
    let newest = newer_than(&state.snapshot, &on_screen).next();
    if let Some(id) = newest.map(|request| request.trace_id.clone()) {
        state.select_request(&id, tx);
        state.go_to_main();
        tx.scroll_into_view_in("requests", id);
        if tx.focused() == Some("newest") {
            state.focus_list(tx);
        }
    }
}

/// Runs at the start of every frame. True when there is something else to show.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    address::chosen(state, now, tx);
    let latest = if state.holds_still() {
        None
    } else {
        state.source.latest()
    };
    let mut changed =
        latest.is_some() | update::poll(state, tx) | pace::poll(state, now, tx) | command::poll(state, now, tx);
    if let Some(snapshot) = latest {
        receive(state, snapshot, tx);
        compare::answered(state, tx);
        address::arrived(state, tx);
    }
    if state.follow.drawing != Drawing::Done {
        changed = true;
        state.follow.draw_on(now, state.window.reduced_motion.get());
        if state.follow.drawing != Drawing::Done {
            tx.wake_after(Duration::ZERO);
        }
    }
    if changed {
        tx.instant();
    }
    changed
}

fn receive(state: &mut State, snapshot: Snapshot, tx: &mut Tx) {
    let wanted = &state.snapshot.open;
    if state.follow.switching && snapshot.open != *wanted {
        let mut running = snapshot.projects.iter();
        if running.any(|listed| Some(&listed.project.name) == wanted.as_ref()) {
            // Sent before the source heard of the switch.
            state.snapshot.projects = snapshot.projects;
            return;
        }
    }
    let switched = std::mem::take(&mut state.follow.switching);
    let used = Use::now(state);
    let before = std::mem::replace(&mut state.snapshot, snapshot);
    let first = before.open.is_none();
    let another = before.open != state.snapshot.open;
    if another {
        state.follow = Follow::default();
        state.leave_project();
    }

    let on_screen = state.request.as_ref().and_then(|id| before.request(id));
    let next = next_request(state, used, &before, on_screen.map(AsRef::as_ref));
    if next != state.request {
        if state.follow.on && !switched && (first || !another) && next.as_ref().is_some_and(|id| is_news(&before, id)) {
            state.follow.drawing = Drawing::Asked;
        }
        state.request = next;
        // Its times are about the request that was there.
        state.part = Part::default();
        keep_finding(state, on_screen.map(AsRef::as_ref), used, tx);
    }
    if state.finding().is_none() {
        state.finding = state.first_finding();
        state.picked = false;
        state.prompt = false;
    }
    crate::trace::received(state);
}

/// Whether this request wasn't there yet, or didn't say yet which page it is.
fn is_news(before: &Snapshot, trace_id: &str) -> bool {
    let mut known = before.requests.iter().map(|known| &known.request);
    known.all(|known| known.trace_id != trace_id || !is_known(known))
}

/// The trace ID of the request to show now. `old` was on screen.
fn next_request(state: &mut State, used: Use, before: &Snapshot, old: Option<&Analysis>) -> Option<String> {
    let requests = || state.snapshot.requests.iter().map(|analysis| &analysis.request);
    let there = old.and_then(|old| state.snapshot.request(&old.request.trace_id));
    let next = if let Some(there) = there {
        let news = requests().filter(|request| is_news(before, &request.trace_id));
        let mut wanted = news.filter(|request| used.lets_in(request, &there.request));
        Some(wanted.next().unwrap_or(&there.request))
    } else {
        // Nothing was on screen, or it fell off the end of the list.
        let newest = requests().find(|request| is_known(request) && request.takes_over(None));
        newest.or_else(|| requests().next())
    };
    let next = next.map(|request| request.trace_id.clone());
    state.follow.on |= there.is_none();
    next
}

/// When the same page comes again, the list keeps its place and the finding that was picked stays.
fn keep_finding(state: &mut State, old: Option<&Analysis>, used: Use, tx: &mut Tx) {
    let same = old
        .zip(state.analysis())
        .is_some_and(|(old, new)| same_page(&old.request, &new.request));
    let was_first = old.is_some_and(|old| finding_ids(old, None).first() == state.finding.as_ref());
    if !same || used == Use::Watching {
        state.finding = None;
    }
    if !same {
        crate::trace::reset(state, tx);
    }
    // The first finding gets selected, so it has to be in sight.
    if !same || (!was_first && state.finding().is_none()) {
        state.show_first_finding(tx);
    }
}

/// In the toolbar: whether new requests come on screen by themselves, or how many wait.
pub(crate) fn status(state: &State) -> El {
    let Some(analysis) = state.analysis() else {
        let words = match state.snapshot.problem {
            Some(Problem::NoAddon | Problem::PhpTooOld) => "Not live",
            None if address::is_lost(state) => return label(true, "Live"),
            _ => "Checking",
        };
        return label(false, words);
    };
    let not_live = || label(false, "Not live").help("New requests can’t come in now");
    if state.snapshot.is_old() {
        return not_live();
    }
    match newer(state) {
        0 => {}
        1 => return newest_button(state, "1 newer request"),
        n => return newest_button(state, &format!("{n} newer requests")),
    }
    if state.snapshot.problem.is_some() {
        not_live()
    } else if names::is_coming_in(analysis, state.window.now_ms.get()) {
        label(true, "Still coming in")
    } else if analysis.request.partial {
        label(false, "Incomplete").help("The end of this request never came in. It may have broken off")
    } else if Use::now(state) == Use::Reading {
        label(true, "Live").help(
            "This page appears by itself when you load it again. Other requests are only announced while you read",
        )
    } else {
        label(true, "Live").help("New requests appear here by themselves")
    }
}

fn newest_button(state: &State, words: &str) -> El {
    let on_screen = state.request.as_deref().unwrap_or_default();
    let mut failed = newer_than(&state.snapshot, on_screen).filter_map(|request| request.status);
    let lead = match failed.find(|status| *status >= 400) {
        Some(status) => tile(&status.to_string(), BOLD, 6.0),
        None => rune::icon(&icons::UP, 16.0).color(color(INK)),
    };
    let help = "Show the newest request";
    button_led("newest", Some(lead), words, help, Look::Normal, show_newest).help_keys(["N"])
}

fn label(on: bool, words: &str) -> El {
    let dot = el().size(7.0, 7.0).radius(3.5);
    let dot = if on {
        dot.fill(color(SECOND))
    } else {
        dot.border(1.5, color(SOFT))
    };
    row()
        .key("status")
        .role("status")
        .label(words)
        .px(6.0)
        .gap(7.0)
        .items_center()
        .child(dot)
        .child(text(words).font(BODY).color(color(SOFT)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_the_window_is_used_for() {
        use Use::{LookingBack, Reading, Watching};
        let (yes, no) = (true, false);
        // Following, tab, compared, picked, scrolled.
        for (on, tab, compared, picked, scrolled, expected) in [
            (yes, Tab::Findings, no, no, no, Watching),
            (yes, Tab::Findings, yes, no, no, Watching),
            (yes, Tab::Findings, no, yes, no, Reading),
            (yes, Tab::Findings, no, no, yes, Reading),
            (yes, Tab::Findings, no, yes, yes, Reading),
            (yes, Tab::Trace, no, no, no, Reading),
            (yes, Tab::Compare, yes, no, no, Reading),
            // Without a pinned request there is nothing to read there.
            (yes, Tab::Compare, no, yes, yes, Watching),
        ] {
            let used = Use::of(on, tab, compared, picked, scrolled);
            assert_eq!(used, expected, "{tab:?} {compared} {picked} {scrolled}");
        }
        for tab in [Tab::Findings, Tab::Trace, Tab::Compare] {
            for others in 0..8 {
                let [compared, picked, scrolled] = [1, 2, 4].map(|bit| others & bit > 0);
                assert_eq!(Use::of(no, tab, compared, picked, scrolled), LookingBack);
            }
        }
    }

    fn request(method: &str, path: &str, status: u16, page_load: bool, second: u64) -> Request {
        Request {
            trace_id: second.to_string(),
            method: method.into(),
            host: None,
            path: path.into(),
            query: None,
            status: Some(status),
            started_at_ms: second * 1000,
            page_load,
            partial: false,
        }
    }

    #[test]
    fn lets_in_what_belongs_on_screen() {
        let on_screen = request("GET", "/cart", 200, true, 10);
        let unknown = |second| Request {
            partial: true,
            status: None,
            ..request("", "", 0, false, second)
        };
        let cases = [
            // What comes in, and whether it comes on screen while watching, reading and looking back.
            ("another page", request("GET", "/", 200, true, 20), [true, false, false]),
            (
                "the same page",
                request("GET", "/cart", 200, true, 20),
                [true, true, false],
            ),
            (
                "it fails now",
                request("GET", "/cart", 500, true, 20),
                [true, true, false],
            ),
            (
                "another one fails",
                request("POST", "/pay", 500, false, 20),
                [true, false, false],
            ),
            (
                "another method",
                request("POST", "/cart", 200, false, 20),
                [false, false, false],
            ),
            (
                "background work",
                request("GET", "/api/prices", 200, false, 20),
                [false, false, false],
            ),
            (
                "a missing picture",
                request("GET", "/a.jpg", 404, false, 20),
                [false, false, false],
            ),
            ("not known yet", unknown(20), [false, false, false]),
            (
                "an older page",
                request("GET", "/", 200, true, 9),
                [false, false, false],
            ),
            (
                "an older load of it",
                request("GET", "/cart", 200, true, 9),
                [false, false, false],
            ),
        ];
        for (what, new, expected) in cases {
            let used = [Use::Watching, Use::Reading, Use::LookingBack];
            assert_eq!(used.map(|used| used.lets_in(&new, &on_screen)), expected, "{what}");
        }
        // Two that don't say what they are, aren't the same page.
        assert!(!Use::Reading.lets_in(&unknown(20), &unknown(10)));
    }
}
