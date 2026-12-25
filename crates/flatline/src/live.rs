//! The running projects and the requests of the open one, followed on a thread of its own.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use flatline_core::{Analysis, DockerError, Problem, Project};
use flatline_ui::{Listed, Snapshot, Source, Waker};

use crate::local::Local;

/// Between two questions to Docker and to Jaeger of the open project.
const PAUSE: Duration = Duration::from_secs(1);
/// Between two questions to Jaeger of a project that isn't open, for its newest request in the menu.
const PAUSE_OTHERS: Duration = Duration::from_secs(5);
/// Per project, as many as Jaeger keeps.
const MOST_REQUESTS: usize = 100;

/// What is asked about the projects on this Mac.
pub trait Projects {
    fn running(&mut self) -> Result<Vec<Project>, DockerError>;
    /// Requests that are new, or that have grown, since the last time.
    fn arrivals(&mut self, project: &Project) -> Vec<Analysis>;
    /// When the newest request started, if there is one after `known`. Both in milliseconds since 1970.
    fn newest(&mut self, project: &Project, known: Option<u64>) -> Option<u64>;
}

#[derive(Default)]
pub struct Live {
    /// What the window hasn't seen yet.
    news: Arc<Mutex<Option<Snapshot>>>,
    /// The name of the project to open.
    open: Option<Sender<String>>,
}

impl Source for Live {
    fn start(&mut self, waker: Waker) {
        let (open, asked) = channel();
        self.open = Some(open);
        let news = self.news.clone();
        thread::spawn(move || {
            follow(Following::new(Local::default()), &asked, |snapshot| {
                *news.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot);
                waker();
            });
        });
    }

    fn latest(&mut self) -> Option<Snapshot> {
        self.news.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn open(&mut self, project: &str) {
        if let Some(open) = &self.open {
            // Without a listener the window is closing.
            open.send(project.to_owned()).ok();
        }
    }
}

/// Runs until the window is gone.
fn follow(mut following: Following<impl Projects>, asked: &Receiver<String>, tell: impl Fn(Snapshot)) {
    loop {
        if following.look() {
            tell(following.snapshot());
        }
        match asked.recv_timeout(PAUSE) {
            Ok(project) => {
                following.open(asked.try_iter().last().unwrap_or(project));
                // What is known already can be shown before Jaeger answers.
                if !following.requests().is_empty() {
                    tell(following.snapshot());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

struct Following<P> {
    source: P,
    docker_off: bool,
    projects: Vec<Known>,
    open: Option<String>,
    /// The project that was opened hasn't been told about yet.
    switched: bool,
    problem: Option<Problem>,
    /// Newest first, per project. Those of a project that isn't open stay, because Jaeger may lose them.
    requests: HashMap<String, Vec<Arc<Analysis>>>,
}

struct Known {
    listed: Listed,
    /// When its newest request was last looked up.
    asked: Option<Instant>,
}

impl<P: Projects> Following<P> {
    fn new(source: P) -> Self {
        Self {
            source,
            docker_off: false,
            projects: Vec::new(),
            open: None,
            switched: false,
            problem: None,
            requests: HashMap::new(),
        }
    }

    /// Looks for something new. True when there is.
    fn look(&mut self) -> bool {
        let mut news = self.look_at_projects();
        if self.open.is_none() {
            let rank = |known: &&Known| (known.listed.newest_ms, known.listed.project.problem().is_none());
            let newest = self.projects.iter().max_by_key(rank);
            if let Some(name) = newest.map(|known| known.listed.project.name.clone()) {
                self.open(name);
            }
        }
        news |= self.look_at_requests();
        news |= std::mem::take(&mut self.switched);
        let problem = self.find_problem();
        news |= self.problem != problem;
        self.problem = problem;
        news
    }

    fn open(&mut self, project: String) {
        self.open = Some(project);
        self.switched = true;
    }

    /// Of the open project.
    fn requests(&self) -> &[Arc<Analysis>] {
        let requests = self.open.as_ref().and_then(|open| self.requests.get(open));
        requests.map_or(&[], Vec::as_slice)
    }

    fn look_at_projects(&mut self) -> bool {
        let projects = match self.source.running() {
            Ok(projects) => {
                self.docker_off = false;
                projects
            }
            Err(DockerError::Off) => {
                self.docker_off = true;
                Vec::new()
            }
            // Such as a container that stopped while it was asked for: the next time will tell.
            Err(_) => return false,
        };
        let mut before = std::mem::take(&mut self.projects);
        let names_before: Vec<Listed> = before.iter().map(|known| known.listed.clone()).collect();
        for project in projects {
            let known = before
                .iter()
                .position(|known| known.listed.project.name == project.name);
            let known = known.map(|known| before.swap_remove(known));
            self.projects.push(Known {
                asked: known.as_ref().and_then(|known| known.asked),
                listed: Listed {
                    newest_ms: known.and_then(|known| known.listed.newest_ms),
                    project,
                },
            });
        }
        // The requests of the open project come in by themselves.
        for known in &mut self.projects {
            let listed = &mut known.listed;
            let is_open = self.open.as_ref() == Some(&listed.project.name);
            if !is_open && known.asked.is_none_or(|asked| asked.elapsed() >= PAUSE_OTHERS) {
                known.asked = Some(Instant::now());
                listed.newest_ms = self
                    .source
                    .newest(&listed.project, listed.newest_ms)
                    .or(listed.newest_ms);
            }
        }
        let running = |name: &str| self.projects.iter().any(|known| known.listed.project.name == name);
        self.requests.retain(|name, _| running(name));
        if self.open.as_ref().is_some_and(|open| !running(open)) {
            self.open = None;
            return true;
        }
        names_before.iter().ne(self.projects.iter().map(|known| &known.listed))
    }

    fn look_at_requests(&mut self) -> bool {
        let mut projects = self.projects.iter_mut().map(|known| &mut known.listed);
        let Some(listed) = projects.find(|listed| Some(&listed.project.name) == self.open.as_ref()) else {
            return false;
        };
        let arrivals = self.source.arrivals(&listed.project);
        if arrivals.is_empty() {
            return false;
        }
        let requests = self.requests.entry(listed.project.name.clone()).or_default();
        for analysis in arrivals {
            // A trace that was still coming in arrives again.
            requests.retain(|known| known.request.trace_id != analysis.request.trace_id);
            requests.push(Arc::new(analysis));
        }
        requests.sort_by_key(|analysis| std::cmp::Reverse(analysis.request.started_at_ms));
        requests.truncate(MOST_REQUESTS);
        listed.newest_ms = requests.first().map(|analysis| analysis.request.started_at_ms);
        true
    }

    fn find_problem(&self) -> Option<Problem> {
        let mut projects = self.projects.iter().map(|known| &known.listed.project);
        match projects.find(|project| Some(&project.name) == self.open.as_ref()) {
            _ if !self.requests().is_empty() => None,
            Some(project) => project.problem().or(Some(Problem::NoRequests)),
            None if self.docker_off => Some(Problem::DockerOff),
            None => Some(Problem::NoProjects),
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            projects: self.projects.iter().map(|known| known.listed.clone()).collect(),
            open: self.open.clone(),
            requests: self.requests().to_vec(),
            problem: self.problem.filter(|_| self.requests().is_empty()),
        }
    }
}

#[cfg(test)]
mod tests;
