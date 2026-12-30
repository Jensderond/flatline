//! The running projects and the requests of the open one, followed on a thread of its own.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use flatline_core::{Analysis, DockerError, JaegerError, Pins, Problem, Project, limits};
use flatline_ui::{Listed, Snapshot, Source, Waker};
#[cfg(target_os = "macos")]
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};

use crate::local::Local;
use crate::pins::Keeper;

/// Between two questions to Docker and to Jaeger of the open project.
const PAUSE: Duration = Duration::from_secs(1);
/// The same when something came in: the rest of a request, or more of many, can be there already.
const PAUSE_SHORT: Duration = Duration::from_millis(100);
/// Between two questions to Jaeger of a project that isn't open, for its newest request in the menu.
const PAUSE_OTHERS: Duration = Duration::from_secs(5);
/// Opening waits this long for the newest request of every project. One that doesn't answer isn't waited for longer.
const WAIT_FOR_OTHERS: Duration = Duration::from_secs(2);
/// Without an answer for this long, Docker or Jaeger is silent. A single missed answer is no news.
const PATIENCE: Duration = Duration::from_secs(3);
/// Most answers of Jaeger are there within this time. After it, what the window asks for goes first.
const QUICK: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 100 });

/// What is asked runs on a thread of its own, so that something that hangs holds nothing else up.
type Running = Result<Vec<Project>, DockerError>;
type Arrivals = Result<Vec<Analysis>, JaegerError>;
/// For answers from threads, with the name of the project.
type Line<T> = (Sender<(String, T)>, Receiver<(String, T)>);
/// A request to pin: which question this answers, and the request as Jaeger sent it.
type Traced = (u64, Result<Vec<u8>, String>);

/// What is asked about the projects on this Mac.
pub trait Projects {
    fn running(&mut self) -> Box<dyn FnOnce() -> Running + Send>;
    /// Requests that are new, or that have grown, since the last time.
    fn arrivals(&mut self, project: &Project) -> Box<dyn FnOnce() -> Arrivals + Send>;
    /// Looks up one request as Jaeger sent it, or why it isn't there.
    fn trace(&mut self, project: &Project, trace_id: &str) -> Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;
    /// Whether DDEV has a project with this name, running or not.
    fn knows(&self, project: &str) -> bool;
    /// Looks up when the newest request started, if there is one after `known`. Both in milliseconds since 1970.
    fn newest(&mut self, project: &Project, known: Option<u64>) -> Box<dyn FnOnce() -> Option<u64> + Send>;
}

#[derive(Default)]
pub struct Live {
    /// What the window hasn't seen yet.
    news: Arc<Mutex<Option<Snapshot>>>,
    ask: Option<Sender<Asked>>,
    /// The project to open first. Without it, the one with the newest request.
    first: Option<String>,
}

/// What the window asks for.
enum Asked {
    /// The name of the project to open.
    Open(String),
    /// Pin this request of a project, or none, instead of the one that the window knows.
    Pin(String, Option<String>, Option<String>),
}

impl Live {
    pub fn of(project: Option<&str>) -> Self {
        Self {
            first: project.map(str::to_owned),
            ..Self::default()
        }
    }
}

impl Source for Live {
    fn start(&mut self, waker: Waker) {
        let (ask, asked) = channel();
        self.ask = Some(ask);
        let news = self.news.clone();
        let mut following = Following::new(Local::default(), Keeper::new(Pins::of_user()));
        if let Some(first) = self.first.take() {
            following.open(first);
        }
        thread::spawn(move || {
            follow(following, &asked, |snapshot| {
                let mut news = news.lock().unwrap_or_else(PoisonError::into_inner);
                *news = Some(snapshot.instead_of(news.take()));
                drop(news);
                waker();
            });
        });
    }

    fn latest(&mut self) -> Option<Snapshot> {
        self.news.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    #[cfg(target_os = "macos")]
    fn last_key(&mut self) -> Option<Duration> {
        // Only when that was, and not which key. macOS asks no permission for it.
        let from = CGEventSourceStateID::HIDSystemState;
        let seconds = CGEventSource::seconds_since_last_event_type(from, CGEventType::KeyDown);
        Duration::try_from_secs_f64(seconds).ok()
    }

    fn open(&mut self, project: &str) {
        self.send(Asked::Open(project.to_owned()));
    }

    fn pin(&mut self, project: &str, trace_id: Option<&str>, seen: Option<&str>) {
        let own = |id: Option<&str>| id.map(str::to_owned);
        self.send(Asked::Pin(project.to_owned(), own(trace_id), own(seen)));
    }
}

impl Live {
    fn send(&self, asked: Asked) {
        if let Some(ask) = &self.ask {
            // Without a listener the window is closing.
            ask.send(asked).ok();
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
fn follow(mut following: Following<impl Projects>, asked: &Receiver<Asked>, tell: impl Fn(Snapshot)) {
    loop {
        if following.look() {
            tell(following.snapshot());
        }
        match asked.recv_timeout(following.pause()) {
            Ok(first) => {
                let mut is_pin = false;
                for asked in std::iter::once(first).chain(asked.try_iter()) {
                    match asked {
                        Asked::Open(project) => following.open(project),
                        Asked::Pin(project, trace_id, seen) => {
                            following.pin(&project, trace_id, seen);
                            is_pin = true;
                        }
                    }
                }
                // What is known already can be shown before Jaeger answers. The window waits to hear about a pin.
                if !following.requests().is_empty() || is_pin && !following.switched {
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
    keeper: Keeper,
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
    /// Requests to pin, also from threads. Per project the question of which the answer is awaited, and how many were
    /// asked: a late answer to an earlier one doesn't count, not even about the same request.
    traces: Line<Traced>,
    pinning: HashMap<String, (u64, Option<String>)>,
    pins_asked: u64,
    looked: Option<Instant>,
    open: Option<String>,
    /// The open project doesn't run any more. It stays open until another one is chosen.
    stopped: bool,
    /// And DDEV doesn't know it.
    unknown: bool,
    /// With Jaeger of the open project.
    jaeger: Contact,
    /// Requests came in at the last look.
    more: bool,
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
    fn new(source: P, keeper: Keeper) -> Self {
        Self {
            source,
            keeper,
            docker_off: false,
            docker: Contact::default(),
            running: channel(),
            listing: false,
            projects: Vec::new(),
            answers: channel(),
            arrivals: channel(),
            traces: channel(),
            pinning: HashMap::new(),
            pins_asked: 0,
            looked: None,
            open: None,
            stopped: false,
            unknown: false,
            jaeger: Contact::default(),
            more: false,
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
            news |= self.open.as_ref().is_some_and(|open| self.keeper.look(open));
        }
        if self.open.is_none() {
            let rank = |known: &&Known| (known.listed.newest_ms, known.listed.project.problem().is_none());
            let newest = self.projects.iter().max_by_key(rank);
            if let Some(name) = newest.map(|known| known.listed.project.name.clone()) {
                self.open(name);
            }
        }
        news |= self.look_at_requests();
        news |= self.look_at_pins(Duration::ZERO);
        if self.switched && self.requests().is_empty() && self.is_fetching() && self.jaeger.is_unheard() {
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
        self.keeper.open(&project);
        self.open = Some(project);
        self.switched = true;
        self.stopped = false;
        self.unknown = false;
        self.problem = None;
        self.jaeger = Contact::default();
    }

    /// Pins this request of a project, or none, instead of the one that was `seen`.
    fn pin(&mut self, project: &str, trace_id: Option<String>, seen: Option<String>) {
        // What was asked before it doesn't count any more.
        self.pinning.remove(project);
        let Some(trace_id) = trace_id else {
            return self.keeper.unpin(project, seen.as_deref());
        };
        let mut projects = self.projects.iter().map(|known| &known.listed.project);
        // It is gone in the meantime, and then nothing of it is on screen any more.
        let Some(running) = projects.find(|running| running.name == project) else {
            return;
        };
        if self.keeper.restore(project, &trace_id, seen.as_deref()) {
            return;
        }
        let look_up = self.source.trace(running, &trace_id);
        self.pins_asked += 1;
        let question = self.pins_asked;
        self.pinning.insert(project.to_owned(), (question, seen));
        let unreadable = Err("This request can’t be pinned: its trace can’t be read".to_owned());
        ask(
            &self.traces.0,
            project,
            move || (question, look_up()),
            (question, unreadable),
        );
        self.look_at_pins(QUICK);
    }

    /// Pins the requests that Jaeger gave. Waits at most this long for them.
    fn look_at_pins(&mut self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        let mut news = false;
        while !self.pinning.is_empty()
            && let Ok((name, (question, trace))) = self
                .traces
                .1
                .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            if self.pinning.get(&name).is_none_or(|(awaited, _)| *awaited != question) {
                continue;
            }
            let seen = self.pinning.remove(&name).and_then(|(_, seen)| seen);
            let mut projects = self.projects.iter().map(|known| &known.listed.project);
            if let Some(project) = projects.find(|project| project.name == name) {
                self.keeper.pin(&project.site(), trace, seen.as_deref());
                news = true;
            }
        }
        news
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
            // It stays, with its requests, because it probably only restarts. One that was asked for by name wasn't
            // there before, and opens once it starts.
            let gone = before.iter().position(|known| name(known) == *open);
            let gone = gone.map(|gone| before.swap_remove(gone)).unwrap_or_else(|| {
                self.unknown = !self.source.knows(open);
                Known {
                    listed: Listed {
                        project: Project::absent(open),
                        newest_ms: None,
                    },
                    asked: None,
                    waiting: false,
                    fetching: false,
                }
            });
            self.projects.push(gone);
            self.projects.sort_by_key(name);
            self.stopped = true;
            self.jaeger = Contact::default();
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

    /// How long until the next look.
    fn pause(&self) -> Duration {
        if self.is_waiting() {
            QUICK / 2
        } else if self.more {
            PAUSE_SHORT
        } else {
            PAUSE
        }
    }

    /// Whether Jaeger of the open project still has to answer, or a request to pin isn't there yet.
    fn is_waiting(&self) -> bool {
        !self.pinning.is_empty() || self.is_fetching()
    }

    fn is_fetching(&self) -> bool {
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
        self.more = false;
        while let Some((name, arrivals)) = if self.is_fetching() {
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
        // That a request couldn't be pinned has been told by now, and Jaeger answers again.
        let forgot = arrivals.is_ok() && self.keeper.forget_refusal(name);
        let arrivals = arrivals.unwrap_or_default();
        if arrivals.is_empty() {
            return forgot && is_open;
        }
        self.more |= is_open;
        let requests = self.requests.entry(name.to_owned()).or_default();
        for analysis in arrivals {
            // A trace that was still coming in arrives again.
            requests.retain(|known| known.request.trace_id != analysis.request.trace_id);
            if analysis.request.is_web() {
                requests.push(Arc::new(analysis));
            }
        }
        requests.sort_by_key(|analysis| std::cmp::Reverse(analysis.request.started_at_ms));
        requests.truncate(limits::KEPT);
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
            let is_known = !self.docker.is_unheard();
            return self.docker_problem().or(is_known.then_some(Problem::NoProjects));
        };
        match project.problem() {
            _ if self.stopped && self.unknown => self.docker_problem().or(Some(Problem::UnknownProject)),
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
        let pinned = self.open.as_ref().map(|open| self.keeper.of(open)).unwrap_or_default();
        Snapshot {
            pinned: pinned.request.clone(),
            pin_problem: pinned.problem(),
            projects: self.projects.iter().map(|known| known.listed.clone()).collect(),
            open: self.open.clone(),
            requests: self.requests().to_vec(),
            problem: self.problem,
        }
    }
}

#[cfg(test)]
mod tests;
