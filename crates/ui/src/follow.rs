//! New data: which request comes on screen, and how its line draws itself.

use std::time::Duration;

use flatline_core::{Analysis, Request, same_page};
use rune::{El, Key, Tx, el, row, text};

use crate::snapshot::Snapshot;
use crate::state::{State, finding_ids};
use crate::theme::*;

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
        let requests = || snapshot.requests.iter().map(|analysis| &analysis.request);
        let on_screen = requests().find(|request| request.trace_id == trace_id);
        let mut newer = requests().take_while(|request| request.trace_id != trace_id);
        self.on = !newer.any(|request| request.takes_over(on_screen));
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

/// Runs at the start of every frame. True when there is something else to show.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let latest = state.source.latest();
    let mut changed = latest.is_some();
    if let Some(snapshot) = latest {
        receive(state, snapshot, tx);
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
    let before = std::mem::replace(&mut state.snapshot, snapshot);
    let first = before.open.is_none();
    let another = before.open != state.snapshot.open;
    if another {
        state.follow = Follow::default();
        state.leave_project();
    }

    let find = |id: &str| before.requests.iter().find(|known| known.request.trace_id == id);
    let on_screen = state.request.as_ref().and_then(|id| find(id));
    let next = next_request(state, &before, on_screen.map(|analysis| &analysis.request));
    if next != state.request {
        let is_new = next.as_ref().is_some_and(|id| find(id).is_none());
        if is_new && state.follow.on && !switched && (first || !another) {
            state.follow.drawing = Drawing::Asked;
        }
        state.request = next;
        keep_finding(state, on_screen.map(AsRef::as_ref), tx);
    }
    if state.finding().is_none() {
        state.finding = state.first_finding();
    }
}

/// The trace ID of the request to show now.
fn next_request(state: &State, before: &Snapshot, on_screen: Option<&Request>) -> Option<String> {
    let requests = || state.snapshot.requests.iter().map(|analysis| &analysis.request);
    let still_there = on_screen.and_then(|old| requests().find(|request| request.trace_id == old.trace_id));
    let mut next = still_there;
    if state.follow.on || still_there.is_none() {
        for request in requests().rev() {
            let mut known = before.requests.iter();
            let is_new = known.all(|known| known.request.trace_id != request.trace_id);
            if is_new && request.takes_over(next.or(on_screen)) {
                next = Some(request);
            }
        }
    }
    let next = next.or_else(|| requests().next());
    next.map(|request| request.trace_id.clone())
}

/// When the same page comes again, the list keeps its place and the finding that was picked stays.
fn keep_finding(state: &mut State, old: Option<&Analysis>, tx: &mut Tx) {
    let same = old
        .zip(state.analysis())
        .is_some_and(|(old, new)| same_page(&old.request, &new.request));
    let was_first = old.is_some_and(|old| finding_ids(old).first() == state.finding.as_ref());
    if !same || was_first {
        state.finding = None;
    }
    // The first finding gets selected, so it has to be in sight.
    if !same || (!was_first && state.finding().is_none()) {
        tx.scroll_to_instant("findings", 0.0, 0.0);
    }
}

/// Keys of this part of the window, such as the one for the newest request.
pub(crate) fn key(_: &mut State, _: &Key, _: &mut Tx) -> bool {
    false
}

/// In the toolbar: whether new requests come on screen by themselves.
pub(crate) fn status(state: &State) -> El {
    let partial = state.analysis().is_some_and(|analysis| analysis.request.partial);
    if state.analysis().is_none() {
        label(false, "Checking")
    } else if partial {
        label(true, "Still coming in")
    } else if state.follow.on {
        label(true, "Live").help("New requests appear here by themselves")
    } else {
        label(false, "Not following").help("Select the newest request to see new ones by themselves")
    }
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
        .px(6.0)
        .gap(7.0)
        .items_center()
        .child(dot)
        .child(text(words).font(BODY).color(color(SOFT)))
}
