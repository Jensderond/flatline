//! New data: which request comes on screen, and how its line draws itself.

use std::time::Duration;

use flatline_core::{Analysis, Problem, Request, same_page};
use rune::{El, Key, Tx, el, row, text};

use crate::controls::{Look, button_led, icons, tile};
use crate::names;
use crate::snapshot::Snapshot;
use crate::state::{Pane, State, finding_ids};
use crate::states;
use crate::tabs::Tab;
use crate::theme::*;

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
    /// `on`: no older request was selected. `compared`: there is something to compare with. `picked`: another finding
    /// than the first is selected. `scrolled`: its detail isn't at the top.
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
        let first = state.first_finding();
        let picked = first.is_some() && state.finding != first;
        let scrolled = first.is_some() && state.window.scrolled.get();
        // The pinned request isn't here yet; until then the tab can't be opened.
        let compared = true;
        Self::of(state.follow.on, state.tab, compared, picked, scrolled)
    }

    /// Whether a new request takes the place of the one on screen.
    ///
    /// The one that finished last wins: a slow page from a quick one that started later, but not a trace that only came
    /// in late from the page that was loaded after it.
    fn lets_in(self, new: &Analysis, on_screen: &Analysis) -> bool {
        let (request, old) = (&new.request, &on_screen.request);
        let fits = match self {
            Self::Watching => is_wanted(request, Some(old)),
            Self::Reading => is_known(request) && same_page(request, old),
            Self::LookingBack => false,
        };
        fits && ended_ms(new) >= ended_ms(on_screen)
    }
}

/// In milliseconds since 1970.
fn ended_ms(analysis: &Analysis) -> f64 {
    analysis.request.started_at_ms as f64 + analysis.totals.duration_ms
}

/// While its last spans are missing, a request doesn't say which page it is.
fn is_known(request: &Request) -> bool {
    !request.partial || !request.path.is_empty()
}

/// Whether a request would come on screen if nobody was reading.
fn is_wanted(new: &Request, on_screen: Option<&Request>) -> bool {
    is_known(new) && new.takes_over(on_screen)
}

// ---------------------------------------------------------------- what is remembered

pub(crate) struct Follow {
    /// New page loads take over, until an older request is selected.
    on: bool,
    /// A request was kept off the screen, because someone was reading.
    held_back: bool,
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
            held_back: false,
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
        self.held_back = false;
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

/// The requests above this one in the list that would have taken its place. Work in the background doesn't count.
fn newer_than<'a>(snapshot: &'a Snapshot, trace_id: &'a str) -> impl Iterator<Item = &'a Request> {
    let requests = || snapshot.requests.iter().map(|analysis| &analysis.request);
    let on_screen = requests().find(|request| request.trace_id == trace_id);
    let newer = requests().take_while(move |request| request.trace_id != trace_id);
    newer.filter(move |request| is_wanted(request, on_screen))
}

/// How many requests wait behind the button in the toolbar.
pub(crate) fn newer(state: &State) -> usize {
    // A slow page can come on screen after a quick one that started later. Nothing was missed then.
    let missed = !state.follow.on || state.follow.held_back;
    let on_screen = state.request.as_ref().filter(|_| missed && !state.snapshot.is_old());
    on_screen.map_or(0, |id| newer_than(&state.snapshot, id).count())
}

/// Back to the newest request, and to following.
fn show_newest(state: &mut State, tx: &mut Tx) {
    let on_screen = state.request.clone().unwrap_or_default();
    let newest = newer_than(&state.snapshot, &on_screen).next();
    if let Some(id) = newest.map(|request| request.trace_id.clone()) {
        state.select_request(&id, tx);
        state.pane = Pane::Main;
        tx.scroll_into_view_in("requests", id);
    }
}

/// Runs at the start of every frame. True when there is something else to show.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let latest = state.source.latest();
    let mut changed = latest.is_some() | states::poll(state, now);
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
    let used = Use::now(state);
    let before = std::mem::replace(&mut state.snapshot, snapshot);
    let first = before.open.is_none();
    let another = before.open != state.snapshot.open;
    if another {
        state.follow = Follow::default();
        state.leave_project();
    }

    let find = |id: &str| before.requests.iter().find(|known| known.request.trace_id == id);
    let on_screen = state.request.as_ref().and_then(|id| find(id));
    let next = next_request(state, used, &before, on_screen.map(AsRef::as_ref));
    if next != state.request {
        if state.follow.on && !switched && (first || !another) && next.as_ref().is_some_and(|id| is_news(&before, id)) {
            state.follow.drawing = Drawing::Asked;
        }
        state.request = next;
        state.follow.held_back = false;
        keep_finding(state, on_screen.map(AsRef::as_ref), used, tx);
    }
    if state.finding().is_none() {
        state.finding = state.first_finding();
    }
}

/// Whether this request wasn't there yet, or didn't say yet which page it is.
fn is_news(before: &Snapshot, trace_id: &str) -> bool {
    let mut known = before.requests.iter().map(|known| &known.request);
    known.all(|known| known.trace_id != trace_id || !is_known(known))
}

/// The trace ID of the request to show now. `old` was on screen.
fn next_request(state: &mut State, used: Use, before: &Snapshot, old: Option<&Analysis>) -> Option<String> {
    let requests = &state.snapshot.requests;
    let id = |analysis: &Analysis| analysis.request.trace_id.clone();
    let there = old.and_then(|old| requests.iter().find(|analysis| id(analysis) == id(old)));
    let Some(there) = there else {
        // Nothing was on screen, or it fell off the end of the list.
        state.follow.on = true;
        let newest = requests.iter().find(|analysis| is_wanted(&analysis.request, None));
        return newest.or(requests.first()).map(|analysis| id(analysis));
    };
    let mut next = there;
    let news = requests.iter().rev();
    for new in news.filter(|analysis| is_news(before, &analysis.request.trace_id)) {
        if used.lets_in(new, next) {
            next = new;
        } else if used == Use::Reading && is_wanted(&new.request, Some(&next.request)) {
            state.follow.held_back = true;
        }
    }
    Some(id(next))
}

/// When the same page comes again, the list keeps its place and the finding that was picked stays.
fn keep_finding(state: &mut State, old: Option<&Analysis>, used: Use, tx: &mut Tx) {
    let same = old
        .zip(state.analysis())
        .is_some_and(|(old, new)| same_page(&old.request, &new.request));
    let was_first = old.is_some_and(|old| finding_ids(old).first() == state.finding.as_ref());
    if !same || used == Use::Watching {
        state.finding = None;
    }
    // The first finding gets selected, so it has to be in sight.
    if !same || (!was_first && state.finding().is_none()) {
        tx.scroll_to_instant("findings", 0.0, 0.0);
    }
}

/// `N`: the newest request.
pub(crate) fn key(state: &mut State, key: &Key, tx: &mut Tx) -> bool {
    let is_n = matches!(key, Key::Text(letter) if letter == "n");
    let used = is_n && newer(state) > 0;
    if used {
        show_newest(state, tx);
    }
    used
}

/// In the toolbar: whether new requests come on screen by themselves, or how many wait.
pub(crate) fn status(state: &State) -> El {
    let Some(analysis) = state.analysis() else {
        let words = match state.snapshot.problem {
            Some(Problem::NoAddon | Problem::PhpTooOld) => "Not live",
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
        label(true, "Live").help("This page appears again by itself. Other requests are only announced while you read")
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
        .px(6.0)
        .gap(7.0)
        .items_center()
        .child(dot)
        .child(text(words).font(BODY).color(color(SOFT)))
}

#[cfg(test)]
mod tests {
    use flatline_core::{Framework, Site, Trace};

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

    /// Started at this second and took one.
    fn request(method: &str, path: &str, status: u16, second: u64) -> Analysis {
        let text = |key: &str, value: &str| format!(r#"{{"key":"{key}","value":{{"stringValue":"{value}"}}}}"#);
        let attributes = [
            text("http.request.method", method),
            text("url.path", path),
            text("http.response.status_code", &status.to_string()),
        ];
        let span = format!(
            r#"{{"traceId":"{second}","spanId":"1","flags":256,"kind":2,"startTimeUnixNano":"{second}000000000",
            "endTimeUnixNano":"{}000000000","attributes":[{}]}}"#,
            second + 1,
            attributes.join(",")
        );
        let trace = format!(r#"{{"result":{{"resourceSpans":[{{"scopeSpans":[{{"spans":[{span}]}}]}}]}}}}"#);
        let site = Site {
            name: "shop".into(),
            framework: Framework::Laravel,
        };
        Analysis::new(&Trace::from_json(trace.as_bytes()).unwrap(), &site)
    }

    #[test]
    fn lets_in_what_belongs_on_screen() {
        let on_screen = request("GET", "/cart", 200, 10);
        let unknown = |second| {
            let mut unknown = request("", "", 0, second);
            unknown.request.partial = true;
            unknown.request.status = None;
            unknown
        };
        let cases = [
            // What comes in, and whether it comes on screen while watching, reading and looking back.
            ("another page", request("GET", "/", 200, 20), [true, false, false]),
            ("the same page", request("GET", "/cart", 200, 20), [true, true, false]),
            ("it fails now", request("GET", "/cart", 500, 20), [true, true, false]),
            (
                "another one fails",
                request("POST", "/pay", 500, 20),
                [true, false, false],
            ),
            (
                "another method",
                request("POST", "/cart", 200, 20),
                [false, false, false],
            ),
            (
                "background work",
                request("GET", "/api/prices", 200, 20),
                [false, false, false],
            ),
            (
                "a missing picture",
                request("GET", "/a.jpg", 404, 20),
                [false, false, false],
            ),
            ("not known yet", unknown(20), [false, false, false]),
            (
                "finished before it",
                request("GET", "/cart", 200, 9),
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
