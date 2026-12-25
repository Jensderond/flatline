//! The projects on this Mac: Docker says which run, and each has its own Jaeger.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flatline_core::{Analysis, Docker, DockerError, Feed, Jaeger, JaegerError, Project};

use crate::live::Projects;

/// How far back the newest request of a project is looked up.
const PERIOD: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub struct Local {
    docker: Docker,
    /// What was seen already, per project.
    feeds: HashMap<String, Arc<Mutex<Feed>>>,
}

impl Projects for Local {
    fn running(&mut self) -> Result<Vec<Project>, DockerError> {
        let projects = self.docker.projects()?;
        self.feeds
            .retain(|name, _| projects.iter().any(|project| project.name == *name));
        Ok(projects)
    }

    fn arrivals(&mut self, project: &Project) -> Box<dyn FnOnce() -> Result<Vec<Analysis>, JaegerError> + Send> {
        let (jaeger, site) = (Jaeger::of(project), project.site());
        let feed = self.feeds.entry(project.name.clone()).or_default().clone();
        Box::new(move || {
            // Without a Jaeger there is nothing to answer; the project says so itself.
            let Some(jaeger) = jaeger else { return Ok(Vec::new()) };
            let arrivals = feed.lock().unwrap_or_else(PoisonError::into_inner).poll(&jaeger)?;
            let analyses = arrivals.iter().map(|arrival| Analysis::new(&arrival.trace, &site));
            Ok(analyses.collect())
        })
    }

    fn newest(&mut self, project: &Project, known: Option<u64>) -> Box<dyn FnOnce() -> Option<u64> + Send> {
        let jaeger = Jaeger::of(project);
        Box::new(move || newest(&jaeger?, known))
    }
}

fn newest(jaeger: &Jaeger, known: Option<u64>) -> Option<u64> {
    let now = SystemTime::now();
    // Jaeger is asked in whole seconds, so a second after the known one.
    let from = known.map_or(now - PERIOD, |known| UNIX_EPOCH + Duration::from_millis(known + 1000));
    let summaries = jaeger.summaries(from, now + Duration::from_secs(60), 1, None).ok()?;
    summaries.iter().map(|summary| summary.start / 1_000_000).max()
}
