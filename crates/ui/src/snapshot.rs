//! What the screens show: finished data, however it got here.

use std::sync::Arc;

use flatline_core::{Analysis, Problem, Project};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// All running projects.
    pub projects: Vec<Listed>,
    /// The name of the project whose requests these are.
    pub open: Option<String>,
    /// Newest first.
    pub requests: Vec<Arc<Analysis>>,
    /// What is in the way of new requests. Those that are here already stay.
    pub problem: Option<Problem>,
    /// The pinned request of the open project. It can be older than all `requests`.
    pub pinned: Option<Arc<Analysis>>,
    /// Why the pinned request can't be read, or couldn't be changed.
    pub pin_problem: Option<String>,
}

/// A project in the menu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub project: Project,
    /// When its newest request started, in milliseconds since 1970.
    pub newest_ms: Option<u64>,
}

impl Snapshot {
    /// For the window, when it hasn't seen the one before yet. Why a request couldn't be pinned is told only once, so
    /// that stays, unless the pin did change after all.
    pub fn instead_of(mut self, unseen: Option<Self>) -> Self {
        let pinned = |snapshot: &Self| snapshot.pinned.as_ref().map(|pinned| pinned.request.trace_id.clone());
        if let Some(unseen) = unseen
            && (&unseen.open, pinned(&unseen)) == (&self.open, pinned(&self))
        {
            self.pin_problem = self.pin_problem.or(unseen.pin_problem);
        }
        self
    }

    pub fn project(&self) -> Option<&Project> {
        let listed = self
            .projects
            .iter()
            .find(|listed| Some(&listed.project.name) == self.open.as_ref());
        listed.map(|listed| &listed.project)
    }

    /// One of the requests, or the pinned one.
    pub fn request(&self, trace_id: &str) -> Option<&Arc<Analysis>> {
        let mut all = self.requests.iter().chain(&self.pinned);
        all.find(|analysis| analysis.request.trace_id == trace_id)
    }

    /// Whether they are of more than one site, as one project can have: then `/` alone doesn't say which page it is.
    pub fn has_several_sites(&self) -> bool {
        let mut hosts = self.requests.iter().filter_map(|one| one.request.host.as_ref());
        let first = hosts.next();
        hosts.any(|host| Some(host) != first)
    }

    /// Whether these requests are the last ones that could be read, because nothing answers any more.
    pub fn is_old(&self) -> bool {
        use Problem::{DockerOff, DockerSilent, JaegerOff, JaegerSilent, NoProjects, ProjectStopped, ServerStopped};
        let silent = [
            ServerStopped,
            DockerOff,
            DockerSilent,
            NoProjects,
            ProjectStopped,
            JaegerOff,
            JaegerSilent,
        ];
        !self.requests.is_empty() && self.problem.is_some_and(|problem| silent.contains(&problem))
    }
}
