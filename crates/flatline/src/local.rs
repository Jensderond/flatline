//! The projects on this Mac: Docker says which run, and each has its own Jaeger.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flatline_core::{Analysis, Arrival, Docker, DockerError, Feed, Jaeger, JaegerError, Project};

use crate::live::Projects;

#[derive(Default)]
pub struct Local {
    docker: Arc<Mutex<Docker>>,
    /// What was seen already, per project.
    feeds: Arc<Mutex<HashMap<String, Arc<Mutex<Feed>>>>>,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Projects for Local {
    fn running(&mut self) -> Box<dyn FnOnce() -> Result<Vec<Project>, DockerError> + Send> {
        let (docker, feeds) = (self.docker.clone(), self.feeds.clone());
        Box::new(move || {
            let projects = lock(&docker).projects()?;
            lock(&feeds).retain(|name, _| projects.iter().any(|project| project.name == *name));
            Ok(projects)
        })
    }

    fn arrivals(&mut self, project: &Project) -> Box<dyn FnOnce() -> Result<Vec<Analysis>, JaegerError> + Send> {
        let (jaeger, site) = (Jaeger::of(project), project.site());
        let feed = lock(&self.feeds).entry(project.name.clone()).or_default().clone();
        Box::new(move || {
            // Without a Jaeger there is nothing to answer; the project says so itself.
            let Some(jaeger) = jaeger else { return Ok(Vec::new()) };
            let arrivals = lock(&feed).poll(&jaeger)?;
            // One that can't be analysed doesn't take the others along.
            let analyses = arrivals.iter().filter_map(|arrival| {
                let analysis = AssertUnwindSafe(|| match arrival {
                    Arrival::Read(trace) => Analysis::new(trace, &site),
                    Arrival::TooLarge(outline) => Analysis::too_large(outline),
                });
                catch_unwind(analysis).ok()
            });
            Ok(analyses.collect())
        })
    }

    fn trace(&mut self, project: &Project, trace_id: &str) -> Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send> {
        let (jaeger, trace_id) = (Jaeger::of(project), trace_id.to_owned());
        Box::new(move || {
            let jaeger = jaeger.ok_or("This request can’t be pinned: Jaeger isn’t running")?;
            let trace = jaeger.trace(&trace_id);
            let trace = trace.map_err(|error| match error {
                JaegerError::TooLarge => "This request can’t be pinned: its trace is too large",
                _ => "This request can’t be pinned: Jaeger doesn’t answer",
            })?;
            trace.ok_or_else(|| "This request can’t be pinned: Jaeger doesn’t have it any more".to_owned())
        })
    }

    fn knows(&self, project: &str) -> bool {
        // Of every project it has a line `name:` without anything before it.
        let list = std::env::home_dir().map(|home| home.join(".ddev/project_list.yaml"));
        let list = list.and_then(|list| std::fs::read_to_string(list).ok());
        // Without the list nothing can be said against it.
        list.is_none_or(|list| {
            list.lines()
                .any(|line| line.trim_end().strip_suffix(':') == Some(project))
        })
    }

    fn newest(&mut self, project: &Project, known: Option<u64>) -> Box<dyn FnOnce() -> Option<u64> + Send> {
        let jaeger = Jaeger::of(project);
        Box::new(move || jaeger?.newest(known).ok()?)
    }
}
