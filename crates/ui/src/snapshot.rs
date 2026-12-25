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
    /// Why there are no requests.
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
}
