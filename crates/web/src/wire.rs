//! A snapshot can hold many megabytes, so only the requests that the page doesn't have yet are sent.

use std::sync::Arc;

use flatline_core::{Analysis, Problem};
use flatline_ui::{Listed, Snapshot};
use serde::{Deserialize, Serialize};

/// What the page asks. The first thing it says is which project to open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// The requests of this project, or of the one with the newest request.
    Open(Option<String>),
    /// Pins a request of the open project, or none, instead of the one that the page knows. All are trace IDs.
    Pin {
        wanted: Option<String>,
        seen: Option<String>,
    },
}

/// What the server says.
#[derive(Debug, Serialize, Deserialize)]
pub struct News {
    projects: Vec<Listed>,
    open: Option<String>,
    problem: Option<Problem>,
    /// The trace IDs of all requests, newest first.
    order: Vec<String>,
    /// Those that are new, or that have changed.
    requests: Vec<Arc<Analysis>>,
    pinned: Pinned,
    pin_problem: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Pinned {
    /// Still the same.
    Same,
    Now(Option<Arc<Analysis>>),
}

/// On the side of the server: what one page has.
#[derive(Default)]
pub struct Sent {
    /// The last one.
    snapshot: Snapshot,
    /// The trace IDs of what was pinned in the open project since this page looks at it: it can undo a change.
    pinned: Vec<String>,
}

/// On the side of the page.
#[derive(Default)]
pub struct Received {
    requests: Vec<Arc<Analysis>>,
    pinned: Option<Arc<Analysis>>,
}

fn id(analysis: &Analysis) -> &String {
    &analysis.request.trace_id
}

impl Sent {
    /// What to send, so that the page has this snapshot.
    pub fn news(&mut self, snapshot: &Snapshot) -> News {
        let before = std::mem::replace(&mut self.snapshot, snapshot.clone());
        if before.open != snapshot.open {
            self.pinned.clear();
        }
        if let Some(pinned) = &snapshot.pinned
            && !self.pinned.contains(id(pinned))
        {
            self.pinned.push(id(pinned).clone());
        }
        let same_pin = match (&before.pinned, &snapshot.pinned) {
            (Some(before), Some(now)) => Arc::ptr_eq(before, now),
            (before, now) => before.is_none() && now.is_none(),
        };
        // A trace that has grown is another analysis with the same ID.
        let is_new = |analysis: &&Arc<Analysis>| !before.requests.iter().any(|known| Arc::ptr_eq(known, analysis));
        News {
            projects: snapshot.projects.clone(),
            open: snapshot.open.clone(),
            problem: snapshot.problem,
            order: snapshot.requests.iter().map(|analysis| id(analysis).clone()).collect(),
            requests: snapshot.requests.iter().filter(is_new).cloned().collect(),
            pinned: match same_pin {
                true => Pinned::Same,
                false => Pinned::Now(snapshot.pinned.clone()),
            },
            pin_problem: snapshot.pin_problem.clone(),
        }
    }

    /// The project that the page shows, if it may pin this request: one that it has, or that was pinned there before.
    pub fn may_pin(&self, wanted: Option<&str>) -> Option<&str> {
        let mut requests = self.snapshot.requests.iter();
        let is_there = wanted.is_none_or(|wanted| {
            requests.any(|request| id(request) == wanted) || self.pinned.iter().any(|pinned| pinned == wanted)
        });
        self.snapshot.open.as_deref().filter(|_| is_there)
    }

    /// Says why a request can't be pinned.
    pub fn refusal(&mut self, why: &str) -> News {
        let snapshot = Snapshot {
            pin_problem: Some(why.to_owned()),
            ..self.snapshot.clone()
        };
        self.news(&snapshot)
    }
}

impl Received {
    pub fn snapshot(&mut self, news: News) -> Snapshot {
        let mut known = news.requests;
        // The new ones come first, so they win from what was known.
        known.append(&mut self.requests);
        let find = |wanted: &String| known.iter().find(|analysis| id(analysis) == wanted).cloned();
        self.requests = news.order.iter().filter_map(find).collect();
        if let Pinned::Now(pinned) = news.pinned {
            self.pinned = pinned;
        }
        Snapshot {
            projects: news.projects,
            open: news.open,
            requests: self.requests.clone(),
            problem: news.problem,
            pinned: self.pinned.clone(),
            pin_problem: news.pin_problem,
        }
    }
}
