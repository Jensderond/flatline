//! The running projects and the requests of the open one, followed on a thread of its own.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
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
/// Most answers of Jaeger are there within this time. After it, what the window asks for goes first.
const QUICK: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 100 });
/// Per project, as many as Jaeger keeps.
const MOST_REQUESTS: usize = 100;

/// What is asked runs on a thread of its own, so that something that hangs holds nothing else up.
type Running = Result<Vec<Project>, DockerError>;
type Arrivals = Result<Vec<Analysis>, JaegerError>;
/// For answers from threads, with the name of the project.
type Line<T> = (Sender<(String, T)>, Receiver<(String, T)>);

/// What is asked about the projects on this Mac.
pub trait Projects {
    fn running(&mut self) -> Box<dyn FnOnce() -> Running + Send>;
    /// Requests that are new, or that have grown, since the last time.
    fn arrivals(&mut self, project: &Project) -> Box<dyn FnOnce() -> Arrivals + Send>;
    /// Looks up when the newest request started, if there is one after `known`. Both in milliseconds since 1970.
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

/// Answers on another thread. Also when the question panics: who asked waits for it.
fn ask<T: Send + 'static>(
    answers: &Sender<(String, T)>,
    name: &str,
    question: impl FnOnce() -> T + Send + 'static,
    otherwise: T,
) {
    let (answers, name) = (answers.clone(), name.to_owned());
    thread::spawn(move || {
        let answer = catch_unwind(AssertUnwindSafe(question)).unwrap_or(otherwise);
        // Without a listener the window is closed.
        answers.send((name, answer)).ok();
    });
}

/// Runs until the window is gone.
fn follow(mut following: Following<impl Projects>, asked: &Receiver<String>, tell: impl Fn(Snapshot)) {
    loop {
        if following.look() {
            tell(following.snapshot());
        }
        let pause = if following.is_waiting() { QUICK / 2 } else { PAUSE };
        match asked.recv_timeout(pause) {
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

    /// Nothing was asked yet, or the first answer isn't there.
    fn is_unheard(&self) -> bool {
        self.answered.is_none() && !self.failing
    }

    fn is_silent(&self) -> bool {
        self.failing && self.answered.is_none_or(|answered| answered.elapsed() >= PATIENCE)
    }
}

struct Following<P> {
    source: P,
    docker_off: bool,
    docker: Contact,
    /// The running projects, from a thread, and whether that answer isn't there yet.
    running: Line<Running>,
    listing: bool,
    projects: Vec<Known>,
    /// The newest request per project, from the threads that looked it up.
    answers: Line<Option<u64>>,
    /// New requests per project, also from threads.
    arrivals: Line<Arrivals>,
    looked: Option<Instant>,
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

struct Known {
    listed: Listed,
    /// When its newest request was last looked up.
    asked: Option<Instant>,
    /// The answer isn't there yet.
    waiting: bool,
    /// The same for its new requests.
    fetching: bool,
}

impl<P: Projects> Following<P> {
    fn new(source: P) -> Self {
        Self {
            source,
            docker_off: false,
            docker: Contact::default(),
            running: channel(),
            listing: false,
            projects: Vec::new(),
            answers: channel(),
            arrivals: channel(),
            looked: None,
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
        let mut news = false;
        // While an answer is awaited this runs more often than Docker has to be asked.
        if !self.is_waiting() || self.looked.is_none_or(|looked| looked.elapsed() >= PAUSE) {
            self.looked = Some(Instant::now());
            news |= self.look_at_projects();
            news |= self.look_at_others();
        }
        if self.open.is_none() {
            let rank = |known: &&Known| (known.listed.newest_ms, known.listed.project.problem().is_none());
            let newest = self.projects.iter().max_by_key(rank);
            if let Some(name) = newest.map(|known| known.listed.project.name.clone()) {
                self.open(name);
            }
        }
        news |= self.look_at_requests();
        if self.switched && self.requests().is_empty() && self.is_waiting() && self.jaeger.is_unheard() {
            // The window says already that the project is opening.
            return false;
        }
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
        if !std::mem::replace(&mut self.listing, true) {
            let hung = Err(DockerError::Unreadable("no answer".to_owned()));
            ask(&self.running.0, "docker", self.source.running(), hung);
        }
        let Ok((_, running)) = self.running.1.recv_timeout(QUICK) else {
            return false;
        };
        self.listing = false;
        let projects = match running {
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
                fetching: known.as_ref().is_some_and(|known| known.fetching),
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
                ask(&self.answers.0, &known.listed.project.name, look_up, None);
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

    /// Whether Jaeger of the open project still has to answer.
    fn is_waiting(&self) -> bool {
        let mut projects = self.projects.iter();
        projects.any(|known| known.fetching && Some(&known.listed.project.name) == self.open.as_ref())
    }

    fn look_at_requests(&mut self) -> bool {
        let mut projects = self.projects.iter_mut();
        let open = projects.find(|known| Some(&known.listed.project.name) == self.open.as_ref());
        if let Some(known) = open.filter(|_| !self.stopped) {
            if known.listed.project.jaeger.is_none() {
                // Once it runs again, its first answer counts.
                self.jaeger = Contact::default();
            } else if !known.fetching {
                known.fetching = true;
                let look_up = self.source.arrivals(&known.listed.project);
                ask(&self.arrivals.0, &known.listed.project.name, look_up, Ok(Vec::new()));
            }
        }
        let until = Instant::now() + QUICK;
        let mut news = false;
        while let Some((name, arrivals)) = if self.is_waiting() {
            let left = until.saturating_duration_since(Instant::now());
            self.arrivals.1.recv_timeout(left).ok()
        } else {
            self.arrivals.1.try_recv().ok()
        } {
            news |= self.receive(&name, arrivals);
        }
        news
    }

    /// Also of a project that was left in the meantime: its requests are told only once.
    fn receive(&mut self, name: &str, arrivals: Arrivals) -> bool {
        let is_open = self.open.as_deref() == Some(name);
        let mut projects = self.projects.iter_mut();
        let Some(known) = projects.find(|known| known.listed.project.name == name) else {
            return false;
        };
        known.fetching = false;
        if is_open && !self.stopped {
            self.jaeger.heard(arrivals.is_ok());
        }
        let arrivals = arrivals.unwrap_or_default();
        if arrivals.is_empty() {
            return false;
        }
        let requests = self.requests.entry(name.to_owned()).or_default();
        for analysis in arrivals {
            // A trace that was still coming in arrives again.
            requests.retain(|known| known.request.trace_id != analysis.request.trace_id);
            requests.push(Arc::new(analysis));
        }
        requests.sort_by_key(|analysis| std::cmp::Reverse(analysis.request.started_at_ms));
        requests.truncate(MOST_REQUESTS);
        known.listed.newest_ms = requests.first().map(|analysis| analysis.request.started_at_ms);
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
            // Until its first answer nothing is known, so what was the matter still is.
            None | Some(Problem::TracingOff) if self.jaeger.is_unheard() => self.problem,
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
