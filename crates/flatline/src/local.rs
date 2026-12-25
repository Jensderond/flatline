//! The projects on this Mac: Docker says which run, and each has its own Jaeger.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flatline_core::{Analysis, Docker, DockerError, Feed, Jaeger, Project};

use crate::live::Projects;

/// How far back the newest request of a project is looked up.
const PERIOD: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub struct Local {
    docker: Docker,
    /// What was seen already, per project.
    feeds: HashMap<String, Feed>,
}

impl Projects for Local {
    fn running(&mut self) -> Result<Vec<Project>, DockerError> {
        let projects = self.docker.projects()?;
        self.feeds
            .retain(|name, _| projects.iter().any(|project| project.name == *name));
        Ok(projects)
    }

    fn arrivals(&mut self, project: &Project) -> Vec<Analysis> {
        let Some(jaeger) = Jaeger::of(project) else {
            return Vec::new();
        };
        let feed = self.feeds.entry(project.name.clone()).or_default();
        // Without an answer there is nothing new. The next time will tell.
        let arrivals = feed.poll(&jaeger).unwrap_or_default();
        let analyses = arrivals
            .iter()
            .map(|arrival| Analysis::new(&arrival.trace, &project.site()));
        analyses.collect()
    }

    fn newest(&mut self, project: &Project, known: Option<u64>) -> Option<u64> {
        let jaeger = Jaeger::of(project)?;
        let now = SystemTime::now();
        // Jaeger is asked in whole seconds, so a second after the known one.
        let from = known.map_or(now - PERIOD, |known| UNIX_EPOCH + Duration::from_millis(known + 1000));
        let summaries = jaeger.summaries(from, now + Duration::from_secs(60), 1, None).ok()?;
        summaries.iter().map(|summary| summary.start / 1_000_000).max()
    }
}
