//! What the screens show: finished data, however it got here.

use std::sync::Arc;

use flatline_core::{Analysis, Problem, Project};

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
}

/// A project in the menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub project: Project,
    /// When its newest request started, in milliseconds since 1970.
    pub newest_ms: Option<u64>,
}

impl Snapshot {
    pub fn project(&self) -> Option<&Project> {
        let listed = self
            .projects
            .iter()
            .find(|listed| Some(&listed.project.name) == self.open.as_ref());
        listed.map(|listed| &listed.project)
    }

    /// One of the requests.
    pub fn request(&self, trace_id: &str) -> Option<&Arc<Analysis>> {
        self.requests
            .iter()
            .find(|analysis| analysis.request.trace_id == trace_id)
    }

    /// Whether these requests are the last ones that could be read, because nothing answers any more.
    pub fn is_old(&self) -> bool {
        use Problem::{DockerOff, DockerSilent, JaegerOff, JaegerSilent, NoProjects, ProjectStopped};
        let silent = [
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
