//! The rows of the list of requests. The images and files that come after a page stand together in one row, which opens
//! to show them one by one: otherwise a site without its uploads pushes its pages out of sight.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use flatline_core::{Analysis, Media};
use rune::Tx;

use crate::state::{Pane, State};

pub(crate) enum Entry<'a> {
    One(&'a Arc<Analysis>),
    Media(Gathered<'a>),
}

/// Two or more requests for images and files, with no page load in between.
pub(crate) struct Gathered<'a> {
    /// Stays the same while more of them come in: it has the trace ID of the page that was loaded before them.
    pub key: String,
    /// Newest first.
    pub requests: Vec<&'a Arc<Analysis>>,
    pub open: bool,
}

impl Gathered<'_> {
    pub fn has(&self, trace_id: &str) -> bool {
        self.requests.iter().any(|one| one.request.trace_id == trace_id)
    }

    /// `6 image transforms`, `6 images`, `6 files`, `6 images and files`.
    pub fn name(&self) -> String {
        let has = |media| self.requests.iter().any(|one| one.request.media() == Some(media));
        let what = match (has(Media::Transform), has(Media::Image), has(Media::File)) {
            (true, false, false) => "image transforms",
            (_, _, false) => "images",
            (false, false, true) => "files",
            _ => "images and files",
        };
        format!("{} {what}", self.requests.len())
    }

    /// How many failed, by status.
    pub fn failed(&self) -> BTreeMap<u16, usize> {
        let mut failed = BTreeMap::new();
        for status in self.requests.iter().filter_map(|one| one.request.status) {
            if status >= 400 {
                *failed.entry(status).or_default() += 1;
            }
        }
        failed
    }
}

/// Which groups were opened by hand.
pub(crate) type Opened = HashSet<String>;

impl State {
    /// The rows of the list, newest first, with what the filter lets through.
    pub(crate) fn entries(&self) -> Vec<Entry<'_>> {
        let listed: HashSet<&str> = self.listed().map(|one| one.request.trace_id.as_str()).collect();
        let mut entries = Vec::new();
        // Where the images and files after the next page stand, which is where the newest of them is.
        let mut place = None;
        let after = |entries: &mut Vec<Entry>, place: &mut Option<usize>, page: &str| {
            let Some(at) = place.take() else { return };
            let Some(Entry::Media(group)) = entries.get_mut(at) else {
                return;
            };
            if let [only] = group.requests[..] {
                entries[at] = Entry::One(only);
                return;
            }
            group.key = format!("media-{page}");
            group.open = self.opened.contains(&group.key);
        };
        for analysis in &self.snapshot.requests {
            let request = &analysis.request;
            // Also a page that the filter hides divides them, so that typing doesn't close what is open.
            if request.page_load {
                after(&mut entries, &mut place, &request.trace_id);
            }
            if !listed.contains(request.trace_id.as_str()) {
                continue;
            }
            if request.media().is_none() {
                entries.push(Entry::One(analysis));
            } else if let Some(Entry::Media(group)) = place.and_then(|at| entries.get_mut(at)) {
                group.requests.push(analysis);
            } else {
                place = Some(entries.len());
                entries.push(Entry::Media(Gathered {
                    key: String::new(),
                    requests: vec![analysis],
                    open: false,
                }));
            }
        }
        after(&mut entries, &mut place, "");
        entries
    }

    /// The key of the row that the request on screen is in: its own, or the one of its group when that is closed.
    pub(crate) fn request_row(&self) -> Option<String> {
        let id = self.request.as_ref()?;
        self.entries().into_iter().find_map(|entry| match entry {
            Entry::One(one) => (one.request.trace_id == *id).then(|| id.clone()),
            Entry::Media(group) if !group.has(id) => None,
            Entry::Media(group) => Some(if group.open { id.clone() } else { group.key }),
        })
    }

    pub(crate) fn toggle_group(&mut self, key: &str) {
        self.pane = Pane::Requests;
        if !self.opened.remove(key) {
            self.opened.insert(key.to_owned());
        }
    }

    /// This many requests further. A closed group is passed by.
    pub(crate) fn step_requests(&mut self, by: isize, tx: &mut Tx) {
        let mut rows: Vec<String> = Vec::new();
        // The first row after the closed group that the request on screen is in.
        let mut hidden = None;
        for entry in self.entries() {
            match entry {
                Entry::One(one) => rows.push(one.request.trace_id.clone()),
                Entry::Media(group) if group.open => {
                    rows.extend(group.requests.iter().map(|one| one.request.trace_id.clone()));
                }
                Entry::Media(group) => {
                    if self.request.as_ref().is_some_and(|id| group.has(id)) {
                        hidden = Some(rows.len());
                    }
                }
            }
        }
        let next = match hidden {
            // From the group itself one step down is to that row.
            Some(below) if by > 0 => (below < rows.len()).then(|| below.saturating_add_signed(by - 1)),
            Some(below) => (below > 0).then(|| below.saturating_add_signed(by)),
            None => {
                let at = rows.iter().position(|row| Some(row) == self.request.as_ref());
                Some(at.map_or(0, |at| at.saturating_add_signed(by)))
            }
        };
        let next = next.and_then(|next| rows.get(next.min(rows.len().saturating_sub(1))));
        if let Some(id) = next.cloned() {
            self.select_request(&id, tx);
            tx.scroll_into_view_in("requests", id);
        }
    }
}
