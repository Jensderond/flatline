//! The running projects and the requests of the open one, followed on a thread of its own.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use flatline_core::{Analysis, DockerError, JaegerError, Problem, Project};
use flatline_ui::{Listed, Snapshot, Source, Waker};

use crate::local::Local;

/// Between two questions to Docker and to Jaeger of the open project.
const PAUSE: Duration = Duration::from_secs(1);
/// Between two questions to Jaeger of a project that isn't open, for its newest request in the menu.
const PAUSE_OTHERS: Duration = Duration::from_secs(5);
/// Opening waits this long for the newest request of every project. One that doesn't answer isn't waited for longer.
const WAIT_FOR_OTHERS: Duration = Duration::from_secs(2);
/// Without an answer for this long, Docker or Jaeger is silent. A single missed answer is no news.
const PATIENCE: Duration = Duration::from_secs(3);
/// Per project, as many as Jaeger keeps.
const MOST_REQUESTS: usize = 100;

/// What is asked about the projects on this Mac.
pub trait Projects {
    fn running(&mut self) -> Result<Vec<Project>, DockerError>;
    /// Requests that are new, or that have grown, since the last time.
    fn arrivals(&mut self, project: &Project) -> Result<Vec<Analysis>, JaegerError>;
    /// Looks up when the newest request started, if there is one after `known`. Both in milliseconds since 1970.
    /// It runs on a thread of its own, so that a Jaeger that hangs doesn't hold up the open project.
    fn newest(&mut self, project: &Project, known: Option<u64>) -> Box<dyn FnOnce() -> Option<u64> + Send>;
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

/// Whether something that is asked again and again still answers.
#[derive(Default)]
struct Contact {
    answered: Option<Instant>,
    failing: bool,
}

impl Contact {
    fn heard(&mut self, answered: bool) {
        self.failing = !answered;
        if answered {
            self.answered = Some(Instant::now());
        }
    }

    fn is_silent(&self) -> bool {
        self.failing && self.answered.is_none_or(|answered| answered.elapsed() >= PATIENCE)
    }
}

struct Following<P> {
    source: P,
    docker_off: bool,
    docker: Contact,
    projects: Vec<Known>,
    /// The newest request per project, from the threads that looked it up.
    answers: (Sender<Answer>, Receiver<Answer>),
    open: Option<String>,
    /// The open project doesn't run any more. It stays open until another one is chosen.
    stopped: bool,
    /// With Jaeger of the open project.
    jaeger: Contact,
    /// The project that was opened hasn't been told about yet.
    switched: bool,
    problem: Option<Problem>,
    /// Newest first, per project. Those of a project that isn't open stay, because Jaeger may lose them.
    requests: HashMap<String, Vec<Arc<Analysis>>>,
}

/// The name of a project, and when its newest request started if that is news.
type Answer = (String, Option<u64>);

struct Known {
    listed: Listed,
    /// When its newest request was last looked up.
    asked: Option<Instant>,
    /// The answer isn't there yet.
    waiting: bool,
}

impl<P: Projects> Following<P> {
    fn new(source: P) -> Self {
        Self {
            source,
            docker_off: false,
            docker: Contact::default(),
            projects: Vec::new(),
            answers: channel(),
            open: None,
            stopped: false,
            jaeger: Contact::default(),
            switched: false,
            problem: None,
            requests: HashMap::new(),
        }
    }

    /// Looks for something new. True when there is.
    fn look(&mut self) -> bool {
        let mut news = self.look_at_projects();
        news |= self.look_at_others();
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
        self.stopped = false;
        self.problem = None;
        self.jaeger = Contact::default();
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
                self.docker.heard(true);
                projects
            }
            Err(DockerError::Off) => {
                self.docker_off = true;
                self.docker = Contact::default();
                Vec::new()
            }
            // Such as a container that stopped while it was asked for: the next time will tell.
            Err(_) => {
                self.docker_off = false;
                self.docker.heard(false);
                return false;
            }
        };
        let mut before = std::mem::take(&mut self.projects);
        let listed_before: Vec<Listed> = before.iter().map(|known| known.listed.clone()).collect();
        for project in projects {
            let known = before
                .iter()
                .position(|known| known.listed.project.name == project.name);
            let known = known.map(|known| before.swap_remove(known));
            self.projects.push(Known {
                asked: known.as_ref().and_then(|known| known.asked),
                waiting: known.as_ref().is_some_and(|known| known.waiting),
                listed: Listed {
                    newest_ms: known.and_then(|known| known.listed.newest_ms),
                    project,
                },
            });
        }
        let name = |known: &Known| known.listed.project.name.clone();
        let was_stopped = std::mem::take(&mut self.stopped);
        if let Some(open) = &self.open
            && !self.projects.iter().any(|known| name(known) == *open)
        {
            // It stays, with its requests, because it probably only restarts.
            match before.iter().position(|known| name(known) == *open) {
                Some(gone) => {
                    self.projects.push(before.swap_remove(gone));
                    self.projects.sort_by_key(name);
                    self.stopped = true;
                    self.jaeger = Contact::default();
                }
                None => self.open = None,
            }
        }
        let projects = &self.projects;
        self.requests
            .retain(|project, _| projects.iter().any(|known| name(known) == *project));
        self.stopped != was_stopped || listed_before.iter().ne(projects.iter().map(|known| &known.listed))
    }

    /// Looks up the newest request of the projects that aren't open, for the menu.
    fn look_at_others(&mut self) -> bool {
        // The requests of the open project come in by themselves.
        let others = self.projects.iter_mut();
        for known in others.filter(|known| self.open.as_ref() != Some(&known.listed.project.name)) {
            let is_due = known.asked.is_none_or(|asked| asked.elapsed() >= PAUSE_OTHERS);
            if is_due && !known.waiting {
                (known.asked, known.waiting) = (Some(Instant::now()), true);
                let look_up = self.source.newest(&known.listed.project, known.listed.newest_ms);
                let (name, answers) = (known.listed.project.name.clone(), self.answers.0.clone());
                // Without a listener the window is closed.
                thread::spawn(move || answers.send((name, look_up())).ok());
            }
        }
        let until = Instant::now() + WAIT_FOR_OTHERS;
        let mut news = false;
        loop {
            // Which project to open depends on all of them.
            let wait = self.open.is_none() && self.projects.iter().any(|known| known.waiting);
            let answer = if wait {
                let left = until.saturating_duration_since(Instant::now());
                self.answers.1.recv_timeout(left).ok()
            } else {
                self.answers.1.try_recv().ok()
            };
            let Some((name, newest_ms)) = answer else { return news };
            let mut projects = self.projects.iter_mut();
            if let Some(known) = projects.find(|known| known.listed.project.name == name) {
                known.waiting = false;
                known.listed.newest_ms = newest_ms.or(known.listed.newest_ms);
                news |= newest_ms.is_some();
            }
        }
    }

    fn look_at_requests(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        let mut projects = self.projects.iter_mut().map(|known| &mut known.listed);
        let Some(listed) = projects.find(|listed| Some(&listed.project.name) == self.open.as_ref()) else {
            return false;
        };
        if listed.project.jaeger.is_none() {
            // Once it runs again, its first answer counts.
            self.jaeger = Contact::default();
            return false;
        }
        let arrivals = self.source.arrivals(&listed.project);
        self.jaeger.heard(arrivals.is_ok());
        let arrivals = arrivals.unwrap_or_default();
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

    fn docker_problem(&self) -> Option<Problem> {
        if self.docker_off {
            Some(Problem::DockerOff)
        } else {
            self.docker.is_silent().then_some(Problem::DockerSilent)
        }
    }

    fn find_problem(&self) -> Option<Problem> {
        let mut projects = self.projects.iter().map(|known| &known.listed.project);
        let Some(project) = projects.find(|project| Some(&project.name) == self.open.as_ref()) else {
            return Some(self.docker_problem().unwrap_or(Problem::NoProjects));
        };
        match project.problem() {
            _ if self.stopped => self.docker_problem().or(Some(Problem::ProjectStopped)),
            // With tracing off, the requests of before can still be read.
            None | Some(Problem::TracingOff) if self.jaeger.is_silent() => Some(Problem::JaegerSilent),
            None if self.requests().is_empty() => Some(Problem::NoRequests),
            problem => problem,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            projects: self.projects.iter().map(|known| known.listed.clone()).collect(),
            open: self.open.clone(),
            requests: self.requests().to_vec(),
            problem: self.problem,
        }
    }
}

#[cfg(test)]
mod tests;
