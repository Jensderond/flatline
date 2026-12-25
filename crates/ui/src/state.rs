//! What is selected, and what keys do with it. `follow.rs` has what new data does.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use flatline_core::{Analysis, Finding, ListItem};
use rune::{Key, KeyEvent, TextEdit, Tx, Waker};

use crate::address::{self, Address};
use crate::compare::{self, Compare};
use crate::follow::{self, Follow};
use crate::snapshot::Snapshot;
use crate::states::{self, Copied};
use crate::tabs::Tab;
use crate::theme::Reds;
use crate::trace::{self, Trace};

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
    /// The detail of the finding isn't at its top any more.
    pub scrolled: Rc<Cell<bool>>,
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
    pub(crate) trace: Trace,
    pub(crate) compare: Compare,
    pub(crate) pane: Pane,
    pub(crate) filter: TextEdit,
    pub(crate) whole_sql: bool,
    pub(crate) show_side: bool,
    /// The project menu, with the name of the project that is marked in it.
    pub(crate) menu: Option<String>,
    /// Where the pointer is on the heartbeat.
    pub(crate) pointer: Option<[f32; 2]>,
    /// The ID of the finding under the pointer in the list.
    pub(crate) peek: Option<String>,
    pub(crate) copied: Copied,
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
            trace: Trace::default(),
            compare: Compare::default(),
            pane: Pane::Main,
            filter: TextEdit::new(""),
            whole_sql: false,
            show_side: true,
            menu: None,
            pointer: None,
            peek: None,
            copied: Copied::default(),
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

    /// The requests that the filter lets through.
    pub(crate) fn listed(&self) -> impl Iterator<Item = &Arc<Analysis>> {
        let wanted = self.filter.text.trim().to_lowercase();
        let requests = self.snapshot.requests.iter();
        requests.filter(move |analysis| analysis.request.path.to_lowercase().contains(&wanted))
    }

    pub(crate) fn start(&mut self, waker: Waker) {
        self.source.start(waker);
        address::start(self);
    }

    pub(crate) fn first_finding(&self) -> Option<String> {
        finding_ids(self.analysis()?).into_iter().next()
    }

    // ------------------------------------------------------------ choosing

    pub(crate) fn select_request(&mut self, trace_id: &str, tx: &mut Tx) {
        self.pane = Pane::Requests;
        self.compare.leave();
        if self.request.as_deref() == Some(trace_id) {
            return;
        }
        self.request = Some(trace_id.to_owned());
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
        self.window.scrolled.set(false);
        tx.scroll_to_instant("findings", 0.0, 0.0);
        if let Some(id) = &self.finding {
            tx.scroll_to_instant(format!("detail-{id}"), 0.0, 0.0);
        }
    }

    pub(crate) fn select_finding(&mut self, id: &str) {
        self.pane = Pane::Main;
        self.finding = Some(id.to_owned());
        self.picked = true;
        self.peek = None;
    }

    /// Of the findings at this moment the first one, or the next one if it was selected already.
    pub(crate) fn select_finding_at(&mut self, ms: f64, slack: f64) {
        if self.tab == Tab::Compare {
            return;
        }
        let Some(analysis) = self.analysis() else { return };
        let here: Vec<&Finding> = crate::beat::findings_at(analysis, ms, slack);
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
        self.request = None;
        self.finding = None;
        self.picked = false;
        self.pointer = None;
        self.peek = None;
        self.compare = Compare::default();
        self.filter = TextEdit::new("");
    }

    pub(crate) fn toggle_menu(&mut self) {
        let mut projects = self.snapshot.projects.iter().map(|listed| &listed.project.name);
        let first = projects.next();
        self.menu = match self.menu {
            None => self.snapshot.open.as_ref().or(first).cloned(),
            Some(_) => None,
        };
    }

    pub(crate) fn toggle_side(&mut self) {
        if self.window.small.get() {
            let shown = !self.window.drawer.get();
            self.window.drawer.set(shown);
            self.pane = if shown { Pane::Requests } else { Pane::Main };
        } else {
            self.show_side = !self.show_side;
            self.pane = Pane::Main;
        }
    }

    fn go_to_requests(&mut self) {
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

    // ------------------------------------------------------------ keys

    pub(crate) fn key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let mods = event.mods;
        if mods.cmd || mods.ctrl || mods.alt {
            return false;
        }
        tx.instant();
        if self.menu.is_some() {
            return self.key_in_menu(&event.key);
        }
        // The parts of the window have keys of their own, which come first.
        let parts = [follow::key, states::key, trace::key, compare::key];
        if parts.iter().any(|key| key(self, &event.key, tx)) {
            return true;
        }
        match &event.key {
            Key::Down => self.step(1, tx),
            Key::Up => self.step(-1, tx),
            Key::Left => self.go_to_requests(),
            Key::Right | Key::Enter => self.go_to_main(),
            Key::Escape => self.escape(),
            Key::Text(text) => match text.as_str() {
                "/" => {
                    self.go_to_requests();
                    tx.focus("filter", false);
                }
                "b" => self.toggle_side(),
                "s" => self.toggle_menu(),
                "e" => self.whole_sql = !self.whole_sql,
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn key_in_menu(&mut self, key: &Key) -> bool {
        let Some(marked) = self.menu.clone() else { return false };
        let projects = self.snapshot.projects.iter().map(|listed| listed.project.name.clone());
        let projects: Vec<String> = projects.collect();
        match key {
            Key::Down => self.menu = beside(&projects, Some(&marked), 1).map(|(name, _)| name),
            Key::Up => self.menu = beside(&projects, Some(&marked), -1).map(|(name, _)| name),
            Key::Enter => self.open_project(&marked),
            Key::Escape => self.menu = None,
            Key::Text(text) if text == "s" => self.menu = None,
            _ => return false,
        }
        true
    }

    /// Keys in the filter that do something else than typing.
    pub(crate) fn key_in_filter(&mut self, key: &Key, tx: &mut Tx) -> bool {
        match key {
            Key::Down => self.step(1, tx),
            Key::Up => self.step(-1, tx),
            Key::Escape => {
                // The first time only empties the field.
                if self.filter.text.is_empty() {
                    tx.blur();
                } else {
                    tx.focus("filter", false);
                }
                self.escape();
            }
            Key::Enter => {
                tx.blur();
                let first = self.listed().next().map(|first| first.request.trace_id.clone());
                let listed = self
                    .listed()
                    .any(|analysis| Some(&analysis.request.trace_id) == self.request.as_ref());
                if let Some(first) = first.filter(|_| !listed) {
                    self.select_request(&first, tx);
                }
                self.go_to_main();
            }
            _ => return false,
        }
        tx.instant();
        true
    }

    fn escape(&mut self) {
        if self.pane == Pane::Requests && !self.filter.text.is_empty() {
            self.filter = TextEdit::new("");
        } else {
            self.go_to_main();
        }
    }

    /// To the next row, or the previous one.
    fn step(&mut self, by: isize, tx: &mut Tx) {
        match self.pane {
            Pane::Requests => {
                let rows: Vec<String> = self
                    .listed()
                    .map(|analysis| analysis.request.trace_id.clone())
                    .collect();
                if let Some((id, _)) = beside(&rows, self.request.as_ref(), by) {
                    self.select_request(&id, tx);
                    tx.scroll_into_view_in("requests", id);
                }
            }
            Pane::Main => {
                let Some(analysis) = self.analysis() else { return };
                let rows = finding_ids(analysis);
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
fn beside(rows: &[String], selected: Option<&String>, by: isize) -> Option<(String, usize)> {
    let at = rows.iter().position(|row| Some(row) == selected);
    let next = at.map_or(0, |at| at.saturating_add_signed(by).min(rows.len().saturating_sub(1)));
    Some((rows.get(next)?.clone(), next))
}

/// In the order of the list.
pub(crate) fn finding_ids(analysis: &Analysis) -> Vec<String> {
    let findings = analysis.list().into_iter().filter_map(|item| match item {
        ListItem::Finding(finding) => Some(finding.id.clone()),
        ListItem::Group(_) => None,
    });
    findings.collect()
}
