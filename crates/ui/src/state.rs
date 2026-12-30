//! What is selected. `keys.rs` has what keys do with it, and `follow.rs` what new data does.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use flatline_core::{Analysis, Finding, ListItem, Range};
use rune::{Key, KeyEvent, TextEdit, Tx, Waker};

use crate::address::{self, Address};
use crate::command::Held;
use crate::compare::{self, Compare};
use crate::follow::Follow;
use crate::gather::{Entry, Opened};
use crate::menu::Menu;
use crate::pace::{self, Pace};
use crate::part::{self, Part};
use crate::snapshot::Snapshot;
use crate::tabs::Tab;
use crate::theme::Reds;
use crate::toast::Toast;
use crate::trace::{self, Trace};
use crate::update::{Leave, Update};

/// Where the data comes from: this Mac, or in a browser the server of the page.
pub trait Source {
    /// Starts looking. `waker` is called when there is something new.
    fn start(&mut self, waker: Waker);
    /// The newest data, once.
    fn latest(&mut self) -> Option<Snapshot>;
    /// Asks for the requests of another project.
    fn open(&mut self, project: &str);
    /// Asks to pin this request of a project instead of the one that is pinned, or none. The answer is in the next
    /// data. Of the request that was pinned before it also takes the trace ID, which undoes the change.
    /// `seen`: which one is pinned as far as the window knows. When that is another one by now, nothing changes.
    fn pin(&mut self, project: &str, trace_id: Option<&str>, seen: Option<&str>);
    /// The newer version of Flatline that there is. In a browser the program that serves the page looks for it.
    fn update(&mut self) -> Update {
        Update::None
    }
    /// Asks for that version now. The answer is in `leave`.
    fn install(&mut self) {}
    /// What the window has to do for that version, once.
    fn leave(&mut self) -> Option<Leave> {
        None
    }
    /// How long ago a key was pressed, in whatever program, if that is known. Keys like Shift and ⌘ don't count.
    fn last_key(&mut self) -> Option<Duration> {
        None
    }
    /// The window is about to close.
    fn quit(&mut self) {}
}

/// Which part of the window the arrow keys are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Requests,
    /// What is under the tabs.
    Main,
}

/// What only the window knows, kept from the last view for the handlers.
#[derive(Debug, Default)]
pub(crate) struct Window {
    pub small: Cell<bool>,
    /// The requests are over a small window. Closes when the window grows.
    pub drawer: Cell<bool>,
    pub reduced_motion: Cell<bool>,
    /// Milliseconds since 1970.
    pub now_ms: Cell<i64>,
    /// How far the detail of the finding is scrolled, and how far it can be.
    pub scrolled: Rc<Cell<[f32; 2]>>,
    /// The heights of the requests and of the list under the tabs.
    pub heights: [Rc<Cell<f32>>; 2],
}

pub struct State {
    pub(crate) source: Box<dyn Source>,
    pub snapshot: Snapshot,
    /// The trace ID of the request on screen.
    pub(crate) request: Option<String>,
    /// The ID of the selected finding.
    pub(crate) finding: Option<String>,
    /// It was selected by hand, and not because it is the first.
    pub(crate) picked: bool,
    pub(crate) follow: Follow,
    pub(crate) tab: Tab,
    pub(crate) part: Part,
    pub(crate) trace: Trace,
    pub(crate) compare: Compare,
    pub(crate) pane: Pane,
    pub(crate) pace: Pace,
    pub(crate) filter: TextEdit,
    pub(crate) opened: Opened,
    pub(crate) whole_sql: bool,
    /// The finding shows its prompt instead of the evidence.
    pub(crate) prompt: bool,
    pub(crate) show_side: bool,
    pub(crate) menu: Option<Menu>,
    pub(crate) command: Held,
    /// The overview of all keys is open.
    pub(crate) overview: bool,
    /// Where the pointer is on the heartbeat.
    pub(crate) pointer: Option<[f32; 2]>,
    /// The ID of the finding under the pointer in the list.
    pub(crate) peek: Option<String>,
    pub(crate) toast: Option<Toast>,
    pub(crate) update: Update,
    pub(crate) window: Window,
    /// Only in a browser.
    pub(crate) address: Option<Address>,
}

impl State {
    pub fn new(source: impl Source + 'static) -> Self {
        Self {
            source: Box::new(source),
            snapshot: Snapshot::default(),
            request: None,
            finding: None,
            picked: false,
            follow: Follow::default(),
            tab: Tab::Findings,
            part: Part::default(),
            trace: Trace::default(),
            compare: Compare::default(),
            pane: Pane::Main,
            pace: Pace::default(),
            filter: TextEdit::new(""),
            opened: Opened::new(),
            whole_sql: false,
            prompt: false,
            show_side: true,
            menu: None,
            command: Held::No,
            overview: false,
            pointer: None,
            peek: None,
            toast: None,
            update: Update::None,
            window: Window::default(),
            address: None,
        }
    }

    /// In a browser, on a page with this address.
    pub(crate) fn at(url: &str, source: impl Source + 'static) -> Self {
        Self {
            address: Some(Address::new(url)),
            ..Self::new(source)
        }
    }

    /// The request on screen.
    pub fn analysis(&self) -> Option<&Arc<Analysis>> {
        self.snapshot.request(self.request.as_ref()?)
    }

    pub fn finding(&self) -> Option<&Finding> {
        let id = self.finding.as_ref()?;
        self.analysis()?.findings.iter().find(|finding| finding.id == *id)
    }

    /// The reds for the figures on screen: darker when nothing answers any more.
    pub(crate) fn reds(&self) -> Reds {
        if self.snapshot.is_old() { Reds::OLD } else { Reds::LIVE }
    }

    /// The requests that the filter lets through. It looks in the host too.
    pub(crate) fn listed(&self) -> impl Iterator<Item = &Arc<Analysis>> {
        let wanted = self.filter.text.trim().to_lowercase();
        let requests = self.snapshot.requests.iter();
        requests.filter(move |analysis| analysis.request.full_address().to_lowercase().contains(&wanted))
    }

    pub(crate) fn start(&mut self, waker: Waker) {
        self.source.start(waker);
        address::start(self);
    }

    pub(crate) fn first_finding(&self) -> Option<String> {
        finding_ids(self.analysis()?, self.part().as_ref()).into_iter().next()
    }

    // ------------------------------------------------------------ choosing

    pub(crate) fn select_request(&mut self, trace_id: &str, tx: &mut Tx) {
        self.pane = Pane::Requests;
        self.forget_step();
        self.compare.leave();
        if self.request.as_deref() == Some(trace_id) {
            return;
        }
        self.request = Some(trace_id.to_owned());
        self.part = Part::default();
        self.show_first_finding(tx);
        self.pointer = None;
        self.peek = None;
        self.follow.selected(&self.snapshot, trace_id);
        trace::reset(self, tx);
    }

    /// Selects it by itself, with the list and its detail at the top. Other pages can have a finding with the same ID.
    pub(crate) fn show_first_finding(&mut self, tx: &mut Tx) {
        self.finding = self.first_finding();
        self.picked = false;
        self.prompt = false;
        self.window.scrolled.set([0.0; 2]);
        tx.scroll_to_instant("findings", 0.0, 0.0);
        if let Some(id) = &self.finding {
            tx.scroll_to_instant(detail_key(id), 0.0, 0.0);
        }
    }

    pub(crate) fn select_finding(&mut self, id: &str) {
        self.pane = Pane::Main;
        self.finding = Some(id.to_owned());
        self.picked = true;
        self.peek = None;
        // It was chosen somewhere else than in the list, so it has to come in sight.
        if self
            .finding()
            .is_some_and(|finding| !part::is_in(finding, self.part.shown.as_ref()))
        {
            self.part.shown = None;
        }
    }

    /// Of the findings at this moment the first one, or the next one if it was selected already.
    pub(crate) fn select_finding_at(&mut self, ms: f64, slack: f64) {
        if self.tab == Tab::Compare {
            return;
        }
        let Some(analysis) = self.analysis() else { return };
        let mut here: Vec<&Finding> = crate::beat::findings_at(analysis, ms, slack);
        // Not one that is just past the edge.
        here.retain(|finding| part::is_in(finding, self.part().as_ref()));
        let now = here
            .iter()
            .position(|finding| Some(&finding.id) == self.finding.as_ref());
        let next = now.map_or(0, |now| (now + 1) % here.len());
        if let Some(id) = here.get(next).map(|finding| finding.id.clone()) {
            self.select_finding(&id);
        }
    }

    pub(crate) fn open_project(&mut self, name: &str) {
        self.menu = None;
        self.go_to_main();
        if self.snapshot.open.as_deref() != Some(name) {
            self.ask_for_project(name);
        }
    }

    pub(crate) fn ask_for_project(&mut self, name: &str) {
        self.source.open(name);
        self.follow.switch(&mut self.snapshot, name);
        self.snapshot.pinned = None;
        self.leave_project();
    }

    /// Nothing that was selected or typed is about the next project.
    pub(crate) fn leave_project(&mut self) {
        self.forget_step();
        self.request = None;
        self.part = Part::default();
        self.finding = None;
        self.picked = false;
        self.prompt = false;
        self.pointer = None;
        self.peek = None;
        if self.compare.is_waiting() {
            // Its answer is about the project that was left, so it never takes the place of this message.
            self.toast = None;
        }
        self.compare = Compare::default();
        self.filter = TextEdit::new("");
        self.opened.clear();
    }

    pub(crate) fn toggle_side(&mut self, tx: &mut Tx) {
        // These two move to the toolbar and back, and the focus moves along.
        if let Some(key) = tx.focused().filter(|key| ["side-button", "project"].contains(key)) {
            let (key, ring) = (key.to_owned(), tx.focus_visible());
            tx.focus(key, ring);
        }
        if self.window.small.get() {
            let shown = !self.window.drawer.get();
            self.window.drawer.set(shown);
            self.pane = if shown { Pane::Requests } else { Pane::Main };
        } else {
            self.show_side = !self.show_side;
            self.pane = Pane::Main;
        }
    }

    pub(crate) fn go_to_requests(&mut self) {
        self.pane = Pane::Requests;
        if self.window.small.get() {
            self.window.drawer.set(true);
        } else {
            self.show_side = true;
        }
    }

    /// To what is under the tabs.
    pub(crate) fn go_to_main(&mut self) {
        self.pane = Pane::Main;
        self.window.drawer.set(false);
    }

    pub(crate) fn clear_filter(&mut self) {
        self.filter = TextEdit::new("");
    }

    /// Shows the prompt of the finding, or what was measured.
    pub(crate) fn show_prompt(&mut self, shown: bool, tx: &mut Tx) {
        if self.finding().is_none() || self.tab != Tab::Findings {
            return;
        }
        self.prompt = shown;
        self.go_to_main();
        if self.window.small.get() {
            // It starts at the lower edge there.
            tx.scroll_key_to("evidence-top", 10.0);
        }
    }

    // ------------------------------------------------------------ moving

    /// Keys in the filter that do something else than typing.
    pub(crate) fn key_in_filter(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.mods.cmd {
            // Such as ⌘V, which the field does. A number comes back as a key that it doesn't take.
            self.command = Held::Used;
        }
        self.settle_step(tx);
        match &event.key {
            Key::Down => pace::step(self, 1, tx),
            Key::Up => pace::step(self, -1, tx),
            // The first time only empties the field.
            Key::Escape if !self.filter.text.is_empty() => {
                self.clear_filter();
                tx.focus("filter", false);
            }
            Key::Escape => {
                tx.blur();
                self.go_to_main();
            }
            Key::Enter => {
                tx.blur();
                // The first one that can be seen, or the first in a group when there is nothing else.
                let entries = self.entries();
                let seen = entries.iter().find_map(|entry| match entry {
                    Entry::One(one) => Some(*one),
                    Entry::Media(group) => group.requests.first().copied().filter(|_| group.open),
                });
                let first = seen.or_else(|| self.listed().next());
                let first = first.map(|first| first.request.trace_id.clone());
                if let Some(first) = first.filter(|_| self.request_row().is_none()) {
                    self.select_request(&first, tx);
                }
                self.go_to_main();
            }
            _ => return false,
        }
        tx.instant();
        true
    }

    /// The key of the selected row in the list that the arrow keys are for.
    pub(crate) fn selected_row(&self) -> Option<String> {
        match (self.pane, self.tab) {
            (Pane::Requests, _) => self.request_row(),
            (Pane::Main, Tab::Findings) => self.finding.clone(),
            (Pane::Main, Tab::Trace) => trace::selected_row(self),
            (Pane::Main, Tab::Compare) => compare::selected_row(self),
        }
    }

    /// Most of what is in sight further, in the finding or in the list.
    pub(crate) fn page(&mut self, by: isize, tx: &mut Tx) {
        let (height, row) = match (self.pane, self.tab) {
            (Pane::Requests, _) => (self.window.heights[0].get(), 53.0),
            (Pane::Main, Tab::Findings) => {
                let [at, end] = self.window.scrolled.get();
                let page = self.window.heights[1].get() - 40.0;
                return self.scroll_finding_to((at + by as f32 * page).clamp(0.0, end), tx);
            }
            (Pane::Main, Tab::Trace) => (self.window.heights[1].get(), trace::ROW),
            (Pane::Main, Tab::Compare) => (self.window.heights[1].get(), compare::ROW),
        };
        let rows = (height / row) as isize - 1;
        self.step(by * rows.max(1), tx);
    }

    /// Whether the keys are for a finding that can't be scrolled further down.
    pub(crate) fn finding_is_at_its_end(&self) -> bool {
        let [at, end] = self.window.scrolled.get();
        (self.pane, self.tab) == (Pane::Main, Tab::Findings) && at >= end - 2.0
    }

    pub(crate) fn scroll_finding_to(&self, y: f32, tx: &mut Tx) {
        if let Some(id) = &self.finding {
            tx.scroll_to_instant(detail_key(id), 0.0, y);
        }
    }

    /// This many rows further.
    pub(crate) fn step(&mut self, by: isize, tx: &mut Tx) {
        match self.pane {
            Pane::Requests => self.step_requests(by, tx),
            Pane::Main if self.tab == Tab::Trace => trace::step(self, by),
            Pane::Main if self.tab == Tab::Compare => compare::step(self, by, tx),
            Pane::Main => {
                let Some(analysis) = self.analysis() else { return };
                let rows = finding_ids(analysis, self.part().as_ref());
                if let Some((id, at)) = beside(&rows, self.finding.as_ref(), by) {
                    self.select_finding(&id);
                    if at == 0 {
                        tx.scroll_to_instant("findings", 0.0, 0.0);
                    } else {
                        tx.scroll_into_view_in("findings", id);
                    }
                }
            }
        }
    }
}

/// The row that is this many further than the selected one, and its place. The first row if none is selected.
pub(crate) fn beside(rows: &[String], selected: Option<&String>, by: isize) -> Option<(String, usize)> {
    let at = rows.iter().position(|row| Some(row) == selected);
    let next = at.map_or(0, |at| at.saturating_add_signed(by).min(rows.len().saturating_sub(1)));
    Some((rows.get(next)?.clone(), next))
}

/// The key of the element that shows this finding in full.
pub(crate) fn detail_key(finding: &str) -> String {
    format!("detail-{finding}")
}

/// In the order of the list, of the whole request or of a part.
pub(crate) fn finding_ids(analysis: &Analysis, part: Option<&Range>) -> Vec<String> {
    let findings = part::listed(analysis, part).into_iter().filter_map(|item| match item {
        ListItem::Finding(finding) => Some(finding.id.clone()),
        ListItem::Group(_) => None,
    });
    findings.collect()
}
