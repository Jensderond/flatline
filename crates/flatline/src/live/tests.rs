//! Projects and requests that a made-up Mac has.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use flatline_core::{Framework, JaegerAddress, Site, Trace};
use serde_json::json;

use super::*;

#[derive(Default)]
struct Mac {
    projects: Vec<Project>,
    docker_off: bool,
    docker_silent: bool,
    docker_hangs: bool,
    /// Projects of which reading the answer of Jaeger panics.
    broken: Vec<&'static str>,
    /// Projects of which Jaeger gives no answer, and those of which it never comes back with one.
    silent: Vec<&'static str>,
    hanging: Vec<&'static str>,
    /// What Jaeger of a project has that wasn't asked for yet.
    jaeger: HashMap<String, Vec<Analysis>>,
    newest: HashMap<String, u64>,
    /// Which projects were asked for their newest request.
    asked: Vec<String>,
    /// The seconds of the requests that Jaeger can still give, by trace ID.
    traces: HashMap<String, u64>,
}

impl Projects for Rc<RefCell<Mac>> {
    fn running(&mut self) -> Box<dyn FnOnce() -> Running + Send> {
        let mac = self.borrow();
        let hangs = mac.docker_hangs;
        let answer = if mac.docker_off {
            Err(DockerError::Off)
        } else if mac.docker_silent {
            Err(DockerError::Unreadable("timed out".into()))
        } else {
            Ok(mac.projects.clone())
        };
        Box::new(move || {
            if hangs {
                thread::sleep(Duration::from_secs(60));
            }
            answer
        })
    }

    fn arrivals(&mut self, project: &Project) -> Box<dyn FnOnce() -> Arrivals + Send> {
        let mut mac = self.borrow_mut();
        let name = project.name.as_str();
        let hangs = mac.hanging.contains(&name);
        let answer = if mac.silent.contains(&name) {
            Err(JaegerError::Unreachable("refused".into()))
        } else {
            Ok(mac.jaeger.remove(name).unwrap_or_default())
        };
        let breaks = mac.broken.contains(&name);
        Box::new(move || {
            assert!(!breaks, "on purpose");
            if hangs {
                thread::sleep(Duration::from_secs(60));
            }
            answer
        })
    }

    fn trace(&mut self, project: &Project, trace_id: &str) -> Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send> {
        let mac = self.borrow();
        let hangs = mac.hanging.contains(&project.name.as_str());
        let second = mac.traces.get(trace_id).copied();
        let trace_id = trace_id.to_owned();
        let breaks = mac.broken.contains(&project.name.as_str());
        Box::new(move || {
            assert!(!breaks, "on purpose");
            if hangs {
                thread::sleep(Duration::from_secs(60));
            }
            second
                .map(|second| json(&trace_id, second))
                .ok_or_else(|| "Jaeger lost it".to_owned())
        })
    }

    fn knows(&self, project: &str) -> bool {
        project != "wikki"
    }

    fn newest(&mut self, project: &Project, known: Option<u64>) -> Box<dyn FnOnce() -> Option<u64> + Send> {
        let mut mac = self.borrow_mut();
        mac.asked.push(project.name.clone());
        let hangs = mac.hanging.contains(&project.name.as_str());
        let newest = mac.newest.get(&project.name).copied();
        Box::new(move || {
            if hangs {
                thread::sleep(Duration::from_secs(60));
            }
            newest.filter(|newest| Some(*newest) > known)
        })
    }
}

fn project(name: &str) -> Project {
    Project {
        name: name.into(),
        root: "/".into(),
        project_type: "laravel".into(),
        php: "8.4".into(),
        url: None,
        service: name.into(),
        jaeger: Some(JaegerAddress {
            host: name.into(),
            http_port: 1,
            https_port: None,
        }),
        addon: true,
        tracing: true,
        insights: true,
    }
}

/// The trace of a request that started at this second.
fn json(id: &str, second: u64) -> Vec<u8> {
    let trace = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": [{
        "traceId": id, "spanId": "1", "flags": 0x100, "name": "GET", "kind": 2,
        "startTimeUnixNano": second * 1_000_000_000, "endTimeUnixNano": second * 1_000_000_000 + 1_000_000,
        "attributes": [{ "key": "url.path", "value": { "stringValue": "/" } }],
    }] }] }] } });
    trace.to_string().into_bytes()
}

fn request(id: &str, second: u64) -> Analysis {
    let site = Site {
        name: "shop".into(),
        framework: Framework::Laravel,
    };
    Analysis::new(&Trace::from_json(&json(id, second)).unwrap(), &site)
}

/// With two projects, of which `shop` had the newest request.
fn start() -> (Rc<RefCell<Mac>>, Following<Rc<RefCell<Mac>>>) {
    let mac = Rc::new(RefCell::new(Mac {
        projects: vec![project("blog"), project("shop"), project("wiki")],
        newest: HashMap::from([("blog".into(), 10_000), ("shop".into(), 20_000)]),
        jaeger: HashMap::from([
            ("blog".into(), vec![request("b1", 10)]),
            ("shop".into(), vec![request("s1", 15), request("s2", 20)]),
        ]),
        traces: HashMap::from([("b1".into(), 10), ("s1".into(), 15), ("s2".into(), 20)]),
        ..Default::default()
    }));
    (mac.clone(), Following::new(mac, Keeper::new(None)))
}

/// The same, with the pins in this folder.
fn start_with_pins(folder: &Path) -> (Rc<RefCell<Mac>>, Following<Rc<RefCell<Mac>>>) {
    let (mac, mut following) = start();
    following.keeper = Keeper::new(Some(Pins::at(folder)));
    following.look();
    (mac, following)
}

/// The trace ID of the pinned request.
fn pinned(following: &Following<Rc<RefCell<Mac>>>) -> Option<String> {
    let pinned = following.snapshot().pinned?;
    Some(pinned.request.trace_id.clone())
}

/// From a window that knows which one is pinned.
fn pin(following: &mut Following<Rc<RefCell<Mac>>>, trace_id: Option<String>) {
    let seen = pinned(following);
    following.pin("shop", trace_id, seen);
}

fn ids(snapshot: &Snapshot) -> Vec<&str> {
    let requests = snapshot.requests.iter();
    requests.map(|analysis| analysis.request.trace_id.as_str()).collect()
}

#[test]
fn opens_the_project_with_the_newest_request() {
    let (_, mut following) = start();
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!((snapshot.open.as_deref(), snapshot.problem), (Some("shop"), None));
    assert_eq!(ids(&snapshot), ["s2", "s1"], "newest first");
    let newest: Vec<_> = snapshot.projects.iter().map(|listed| listed.newest_ms).collect();
    assert_eq!(newest, [Some(10_000), Some(20_000), None]);
    assert!(!following.look(), "nothing new");
}

#[test]
fn without_requests_a_project_that_can_be_measured_goes_first() {
    let (mac, mut following) = start();
    mac.borrow_mut().newest.clear();
    mac.borrow_mut().projects[2].tracing = false;
    mac.borrow_mut().jaeger.clear();
    following.look();
    assert_eq!(following.snapshot().open.as_deref(), Some("shop"));
    assert_eq!(following.snapshot().problem, Some(Problem::NoRequests));
}

#[test]
fn new_requests_come_first_and_a_grown_one_replaces_itself() {
    let (mac, mut following) = start();
    following.look();
    let mut grown = request("s2", 20);
    grown.totals.spans = 7;
    let news = vec![request("s3", 30), grown, request("late", 18)];
    mac.borrow_mut().jaeger.insert("shop".into(), news);
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(ids(&snapshot), ["s3", "s2", "late", "s1"]);
    assert_eq!(snapshot.requests[1].totals.spans, 7);
    assert_eq!(snapshot.projects[1].newest_ms, Some(30_000));

    let many = (0..150).map(|i| request(&format!("m{i}"), 100 + i)).collect();
    mac.borrow_mut().jaeger.insert("shop".into(), many);
    following.look();
    assert_eq!(following.snapshot().requests.len(), limits::KEPT);
    assert_eq!(ids(&following.snapshot())[0], "m149");
}

#[test]
fn what_is_no_web_request_is_not_listed() {
    // What `php-fpm -i` leaves behind: complete, and without a path.
    let command = |second| {
        let mut command = request("fpm", second);
        command.request.path.clear();
        command
    };
    let (mac, mut following) = start();
    mac.borrow_mut()
        .jaeger
        .insert("shop".into(), vec![command(20), request("s1", 15)]);
    following.look();
    assert_eq!(ids(&following.snapshot()), ["s1"]);
    assert_eq!(following.snapshot().projects[1].newest_ms, Some(15_000));

    let (mac, mut following) = start();
    mac.borrow_mut().jaeger.insert("shop".into(), vec![command(20)]);
    following.look();
    assert_eq!(following.snapshot().problem, Some(Problem::NoRequests));

    // While it comes in, it can still be a page.
    let mut coming_in = command(30);
    coming_in.request.partial = true;
    mac.borrow_mut().jaeger.insert("shop".into(), vec![coming_in]);
    assert!(following.look());
    assert_eq!(ids(&following.snapshot()), ["fpm"]);
    mac.borrow_mut().jaeger.insert("shop".into(), vec![command(30)]);
    assert!(following.look());
    assert!(following.snapshot().requests.is_empty());
}

#[test]
fn after_a_request_it_looks_again_soon() {
    let (mac, mut following) = start();
    following.look();
    assert!(following.pause() < PAUSE, "the rest of it can be there already");
    following.look();
    assert_eq!(following.pause(), PAUSE);
    mac.borrow_mut().jaeger.insert("shop".into(), vec![request("s3", 30)]);
    following.look();
    assert!(following.pause() < PAUSE);
}

#[test]
fn a_project_keeps_its_requests_while_another_is_open() {
    let (mac, mut following) = start();
    following.look();
    following.open("blog".into());
    assert!(following.look());
    assert_eq!(ids(&following.snapshot()), ["b1"]);
    // Jaeger has lost the old ones by now.
    mac.borrow_mut().jaeger.insert("shop".into(), vec![request("s3", 30)]);
    following.open("shop".into());
    assert_eq!(ids(&following.snapshot()), ["s2", "s1"], "before Jaeger answers");
    following.look();
    assert_eq!(ids(&following.snapshot()), ["s3", "s2", "s1"]);
}

#[test]
fn an_opened_project_is_told_about_even_without_requests() {
    let (mac, mut following) = start();
    mac.borrow_mut().jaeger.clear();
    following.look();
    following.open("wiki".into());
    assert!(following.look());
    assert_eq!(following.snapshot().open.as_deref(), Some("wiki"));
    assert_eq!(following.snapshot().problem, Some(Problem::NoRequests));
}

/// As if this much time went by without an answer.
fn passes(contact: &mut Contact, time: Duration) {
    contact.answered = contact.answered.and_then(|answered| answered.checked_sub(time));
}

#[test]
fn says_what_is_in_the_way() {
    let (mac, mut following) = start();
    let projects = std::mem::take(&mut mac.borrow_mut().projects);
    mac.borrow_mut().docker_off = true;
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!((snapshot.open, snapshot.problem), (None, Some(Problem::DockerOff)));
    mac.borrow_mut().docker_off = false;
    mac.borrow_mut().docker_silent = true;
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::DockerSilent));
    mac.borrow_mut().docker_silent = false;
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::NoProjects));
    let mut old = project("old");
    old.php = "7.4".into();
    mac.borrow_mut().projects.push(old);
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::PhpTooOld));
    // The one that was open first has to be gone before another opens by itself.
    following.open("shop".into());
    mac.borrow_mut().projects = projects;
    assert!(following.look());
    assert_eq!(following.snapshot().problem, None);
}

#[test]
fn a_project_that_stops_stays_with_its_last_requests_and_goes_on_when_it_is_back() {
    let (mac, mut following) = start();
    following.look();
    let shop = mac.borrow_mut().projects.remove(1);
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(
        (snapshot.open.as_deref(), snapshot.problem),
        (Some("shop"), Some(Problem::ProjectStopped))
    );
    assert_eq!(ids(&snapshot), ["s2", "s1"]);
    assert_eq!(snapshot.projects[1].project.name, "shop", "in its old place");
    assert!(snapshot.is_old());
    assert!(!following.look(), "that is told once");

    // It runs again, but its Jaeger is still starting.
    mac.borrow_mut().projects.insert(1, shop);
    mac.borrow_mut().silent.push("shop");
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::JaegerSilent));
    mac.borrow_mut().silent.clear();
    mac.borrow_mut().jaeger.insert("shop".into(), vec![request("s3", 60)]);
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!((snapshot.problem, ids(&snapshot)), (None, vec!["s3", "s2", "s1"]));
}

#[test]
fn a_stopped_project_can_be_left() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().projects.remove(1);
    following.look();
    following.open("blog".into());
    assert_eq!(following.snapshot().problem, None, "it is about the other one");
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!((snapshot.open.as_deref(), ids(&snapshot)), (Some("blog"), vec!["b1"]));
    assert_eq!(snapshot.projects.len(), 2);
}

#[test]
fn the_last_requests_stay_while_docker_is_away() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().docker_off = true;
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(
        (snapshot.problem, snapshot.requests.len()),
        (Some(Problem::DockerOff), 2)
    );
    mac.borrow_mut().docker_off = false;
    assert!(following.look());
    assert_eq!(following.snapshot().problem, None);
    // The others tell about their newest requests again.
    thread::sleep(Duration::from_millis(50));
    following.look();

    // A question that Docker doesn't answer says nothing about the project.
    mac.borrow_mut().docker_silent = true;
    passes(&mut following.docker, PATIENCE);
    assert!(!following.look());
}

#[test]
fn a_silent_jaeger_makes_the_requests_old_until_it_answers() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().silent.push("shop");
    passes(&mut following.jaeger, Duration::from_secs(2));
    assert!(!following.look(), "once can happen");
    passes(&mut following.jaeger, PATIENCE);
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(
        (snapshot.problem, snapshot.is_old()),
        (Some(Problem::JaegerSilent), true)
    );
    assert_eq!(ids(&snapshot), ["s2", "s1"]);

    // Its container is gone, and comes back without answering at once.
    let address = mac.borrow_mut().projects[1].jaeger.take();
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::JaegerOff));
    mac.borrow_mut().projects[1].jaeger = address;
    assert!(following.look());
    assert_eq!(following.snapshot().problem, Some(Problem::JaegerSilent));

    mac.borrow_mut().silent.clear();
    assert!(following.look());
    assert!(following.snapshot().problem.is_none());

    // Also when it answered just before.
    let address = mac.borrow_mut().projects[1].jaeger.take();
    following.look();
    mac.borrow_mut().silent.push("shop");
    mac.borrow_mut().projects[1].jaeger = address;
    following.look();
    assert_eq!(following.snapshot().problem, Some(Problem::JaegerSilent));
}

#[test]
fn a_jaeger_that_never_answered_is_not_a_project_without_requests() {
    let (mac, mut following) = start();
    mac.borrow_mut().silent.push("shop");
    following.look();
    let snapshot = following.snapshot();
    assert_eq!(
        (snapshot.problem, snapshot.is_old()),
        (Some(Problem::JaegerSilent), false)
    );
}

#[test]
fn tracing_can_go_off_and_on_while_the_requests_stay() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().projects[1].tracing = false;
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(
        (snapshot.problem, snapshot.is_old()),
        (Some(Problem::TracingOff), false)
    );
    assert_eq!(ids(&snapshot), ["s2", "s1"]);
    mac.borrow_mut().silent.push("shop");
    passes(&mut following.jaeger, PATIENCE);
    following.look();
    assert!(following.snapshot().is_old(), "that matters more");
    mac.borrow_mut().silent.clear();
    mac.borrow_mut().projects[1].tracing = true;
    mac.borrow_mut().projects[1].insights = false;
    assert!(following.look());
    let snapshot = following.snapshot();
    assert_eq!(snapshot.problem, None);
    assert!(!snapshot.projects[1].project.insights);
}

#[test]
fn another_project_that_hangs_holds_nothing_up() {
    let (mac, mut following) = start();
    mac.borrow_mut().hanging.push("wiki");
    let begin = Instant::now();
    following.look();
    assert_eq!(
        following.snapshot().open.as_deref(),
        Some("shop"),
        "of those that answer"
    );
    assert!(begin.elapsed() < WAIT_FOR_OTHERS + Duration::from_secs(1));
    let begin = Instant::now();
    for _ in 0..3 {
        for known in &mut following.projects {
            known.asked = known.asked.and_then(|asked| asked.checked_sub(PAUSE_OTHERS));
        }
        following.look();
    }
    assert!(begin.elapsed() < Duration::from_millis(500));
    let asked = mac.borrow().asked.iter().filter(|name| *name == "wiki").count();
    assert_eq!(asked, 1, "not again before it answered");
}

#[test]
fn asks_the_other_projects_now_and_then() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().asked.clear();
    mac.borrow_mut().newest.insert("blog".into(), 40_000);
    assert!(!following.look());
    assert!(mac.borrow().asked.is_empty());
    for known in &mut following.projects {
        known.asked = known.asked.and_then(|asked| asked.checked_sub(PAUSE_OTHERS));
    }
    following.look();
    assert_eq!(mac.borrow().asked, ["blog", "wiki"], "not the open one");
    // Their answers come from other threads, perhaps already during that look.
    let answered = (0..200).any(|_| {
        thread::sleep(Duration::from_millis(5));
        following.look();
        following.snapshot().projects[0].newest_ms == Some(40_000)
    });
    assert!(answered);
    assert_eq!(following.snapshot().open.as_deref(), Some("shop"), "it stays open");
}

#[test]
fn of_several_projects_asked_for_the_last_one_opens() {
    let (_, following) = start();
    let (open, asked) = channel();
    for name in ["blog", "wiki", "blog"] {
        open.send(Asked::Open(name.to_owned())).unwrap();
    }
    drop(open);
    let told = RefCell::new(Vec::new());
    follow(following, &asked, |snapshot| {
        told.borrow_mut().push(snapshot.open.unwrap())
    });
    assert_eq!(told.into_inner(), ["shop", "blog"]);
}

#[test]
fn a_project_whose_jaeger_hangs_can_be_left_at_once() {
    let (mac, mut following) = start();
    mac.borrow_mut().hanging.push("shop");
    mac.borrow_mut().newest.remove("blog");
    following.look();
    following.open("shop".into());
    assert!(!following.look(), "it is still opening, and not without requests");
    let (open, asked) = channel();
    let told = RefCell::new(Vec::new());
    let begin = Instant::now();
    open.send(Asked::Open("blog".to_owned())).unwrap();
    drop(open);
    follow(following, &asked, |snapshot| {
        told.borrow_mut().push((
            snapshot.open.clone().unwrap(),
            snapshot.requests.len(),
            snapshot.problem,
        ));
    });
    assert_eq!(told.into_inner(), [("blog".to_owned(), 1, None)]);
    assert!(begin.elapsed() < 3 * QUICK, "{:?}", begin.elapsed());
}

#[test]
fn a_project_that_restarts_with_a_hanging_jaeger_stays_old() {
    let (mac, mut following) = start();
    following.look();
    let shop = mac.borrow_mut().projects.remove(1);
    following.look();
    mac.borrow_mut().projects.insert(1, shop);
    mac.borrow_mut().hanging.push("shop");
    following.look();
    assert!(following.snapshot().is_old());

    // Another project doesn't wait for that answer.
    following.open("blog".into());
    following.look();
    let begin = Instant::now();
    for _ in 0..3 {
        following.look();
    }
    assert!(begin.elapsed() < QUICK);
}

#[test]
fn with_docker_hanging_pages_still_come_in_and_projects_still_open() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().docker_hangs = true;
    mac.borrow_mut().jaeger.insert("shop".into(), vec![request("s3", 30)]);
    let begin = Instant::now();
    assert!(following.look());
    assert_eq!(ids(&following.snapshot()), ["s3", "s2", "s1"]);
    following.open("blog".into());
    assert!(following.look());
    assert_eq!(ids(&following.snapshot()), ["b1"]);
    assert!(begin.elapsed() < 3 * QUICK, "{:?}", begin.elapsed());
}

#[test]
fn a_question_that_panics_is_asked_again() {
    let (mac, mut following) = start();
    following.look();
    mac.borrow_mut().broken.push("shop");
    assert!(!following.look());
    mac.borrow_mut().broken.clear();
    mac.borrow_mut().jaeger.insert("shop".into(), vec![request("s3", 30)]);
    assert!(following.look());
    assert_eq!(ids(&following.snapshot())[0], "s3");
}

#[test]
fn a_pinned_request_survives_quitting_and_a_restart_of_the_project() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));

    following.open("blog".into());
    assert_eq!(pinned(&following), None, "each project has its own");
    following.open("shop".into());

    // `ddev restart`: the project is gone for a while, and Jaeger has lost everything.
    let shop = mac.borrow_mut().projects.remove(1);
    following.looked = None;
    following.look();
    assert_eq!(following.snapshot().problem, Some(Problem::ProjectStopped));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));
    mac.borrow_mut().projects.push(shop);
    mac.borrow_mut().traces.clear();
    following.looked = None;
    following.look();
    assert_eq!(pinned(&following).as_deref(), Some("s1"));

    let (_, later) = start_with_pins(folder.path());
    assert_eq!(pinned(&later).as_deref(), Some("s1"), "after quitting");
    assert_eq!(later.snapshot().pinned.unwrap().request.started_at_ms, 15_000);
}

#[test]
fn a_replaced_or_unpinned_request_comes_back_without_jaeger() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s1".into()));
    pin(&mut following, Some("s2".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s2"));
    mac.borrow_mut().traces.clear();
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));

    pin(&mut following, None);
    assert_eq!(pinned(&following), None);
    assert_eq!(pinned(&start_with_pins(folder.path()).1), None, "on disk as well");
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));
    assert_eq!(following.snapshot().pin_problem, None);
}

#[test]
fn a_change_that_fails_keeps_the_pinned_request() {
    let folder = tempfile::tempdir().unwrap();
    let (_, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s1".into()));
    pin(&mut following, Some("lost".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));
    assert_eq!(following.snapshot().pin_problem.as_deref(), Some("Jaeger lost it"));
    assert!(following.look(), "with the next answer of Jaeger that is over");
    assert_eq!(following.snapshot().pin_problem, None);
    pin(&mut following, Some("lost".into()));
    pin(&mut following, Some("s2".into()));
    assert_eq!(following.snapshot().pin_problem, None);

    let no_folder = folder.path().join("file");
    std::fs::write(&no_folder, "").unwrap();
    let (_, mut following) = start_with_pins(&no_folder);
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following), None);
    let problem = following.snapshot().pin_problem.unwrap();
    assert!(problem.starts_with("The pinned request can’t be"), "{problem}");
}

#[test]
fn a_damaged_pin_is_told_about_and_can_be_replaced() {
    let folder = tempfile::tempdir().unwrap();
    pin(&mut start_with_pins(folder.path()).1, Some("s1".into()));
    let file = folder.path().join("shop.json");
    let whole = std::fs::read(&file).unwrap();
    std::fs::write(&file, &whole[..whole.len() / 2]).unwrap();

    let (_, mut following) = start_with_pins(folder.path());
    let snapshot = following.snapshot();
    assert_eq!(ids(&snapshot), ["s2", "s1"], "the rest just works");
    assert!(snapshot.pinned.is_none() && snapshot.pin_problem.unwrap().contains("damaged"));
    pin(&mut following, Some("s2".into()));
    assert_eq!(
        (pinned(&following).as_deref(), following.snapshot().pin_problem),
        (Some("s2"), None)
    );
}

#[test]
fn a_change_of_the_pin_is_told_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let (_, following) = start_with_pins(folder.path());
    let (ask, asked) = channel();
    ask.send(Asked::Pin("shop".into(), Some("s1".into()), None)).unwrap();
    ask.send(Asked::Pin("gone".into(), Some("s2".into()), None)).unwrap();
    drop(ask);
    let told = RefCell::new(Vec::new());
    follow(following, &asked, |snapshot| {
        told.borrow_mut()
            .push(snapshot.pinned.map(|pinned| pinned.request.trace_id.clone()));
    });
    assert_eq!(told.into_inner(), [Some("s1".to_owned())]);
}

#[test]
fn a_jaeger_that_hangs_does_not_hold_up_pinning_or_leaving() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s1".into()));
    mac.borrow_mut().hanging.push("shop");
    let begin = Instant::now();
    pin(&mut following, Some("s2".into()));
    assert!(begin.elapsed() < QUICK * 2, "it isn't waited for longer");
    assert_eq!(pinned(&following).as_deref(), Some("s1"), "until the new one is there");
    // Another choice counts, also when the first answer comes later.
    pin(&mut following, None);
    assert!(following.pinning.is_empty());
    assert_eq!(pinned(&following), None);

    // The same request again: a late failure of the first time isn't its answer.
    mac.borrow_mut().hanging.clear();
    let late = ("shop".to_owned(), (following.pins_asked, Err("no answer".to_owned())));
    following.traces.0.send(late).unwrap();
    pin(&mut following, Some("s2".into()));
    assert_eq!(
        (pinned(&following).as_deref(), following.snapshot().pin_problem),
        (Some("s2"), None)
    );
}

#[test]
fn a_question_about_a_pin_that_panics_is_answered_too() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    mac.borrow_mut().broken.push("shop");
    pin(&mut following, Some("s1".into()));
    assert!(following.pinning.is_empty(), "nobody waits for it any more");
    assert!(following.snapshot().pin_problem.unwrap().contains("can’t be read"));
    mac.borrow_mut().broken.clear();
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));
}

#[test]
fn with_docker_hanging_a_request_can_be_pinned() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    mac.borrow_mut().docker_hangs = true;
    following.looked = None;
    following.look();
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"));
}

#[test]
fn a_pin_that_is_awaited_does_not_hold_up_a_project_without_jaeger() {
    let folder = tempfile::tempdir().unwrap();
    let (mac, mut following) = start_with_pins(folder.path());
    mac.borrow_mut().projects[2].jaeger = None;
    following.looked = None;
    following.look();
    mac.borrow_mut().hanging.push("shop");
    pin(&mut following, Some("s1".into()));
    following.open("wiki".into());
    assert!(following.look(), "it doesn't wait for the pin of another project");
    assert_eq!(following.snapshot().open.as_deref(), Some("wiki"));
    assert!(following.snapshot().problem.is_some());
}

#[test]
fn why_a_request_was_not_pinned_waits_until_the_window_has_seen_it() {
    let folder = tempfile::tempdir().unwrap();
    let (_, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("lost".into()));
    let refused = following.snapshot();
    assert!(following.look(), "Jaeger answers again");
    let later = following.snapshot();
    assert_eq!(later.pin_problem, None);
    let shown = later.clone().instead_of(Some(refused.clone()));
    assert_eq!(shown.pin_problem.as_deref(), Some("Jaeger lost it"));
    assert_eq!(later.instead_of(None).pin_problem, None, "it was seen");

    pin(&mut following, Some("s1".into()));
    assert_eq!(following.snapshot().instead_of(Some(refused.clone())).pin_problem, None);
    following.open("blog".into());
    assert_eq!(following.snapshot().instead_of(Some(refused)).pin_problem, None);
}

/// Two Flatlines with the same pins, such as the app and `flatline web`.
#[test]
fn a_pin_of_another_flatline_shows_up_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let [(_, mut app), (_, mut web)] = [(); 2].map(|()| start_with_pins(folder.path()));
    let news = |following: &mut Following<Rc<RefCell<Mac>>>| {
        following.looked = None;
        (following.look(), pinned(following))
    };
    news(&mut web);
    assert!(!news(&mut web).0);
    pin(&mut app, Some("s1".into()));
    assert_eq!(news(&mut web), (true, Some("s1".into())));
    assert_eq!(news(&mut web), (false, Some("s1".into())), "told once");
    pin(&mut web, Some("s2".into()));
    assert_eq!(news(&mut app), (true, Some("s2".into())));
    pin(&mut app, None);
    assert_eq!(news(&mut web), (true, None));
}

#[test]
fn a_pin_that_the_window_has_not_seen_is_never_lost() {
    // What the other window does, without looking first: replace, unpin, undo.
    for change in [Some("s1"), None, Some("s0")] {
        let folder = tempfile::tempdir().unwrap();
        let [(mac, mut app), (_, mut web)] = [(); 2].map(|()| start_with_pins(folder.path()));
        mac.borrow_mut().traces.insert("s0".into(), 5);
        pin(&mut app, Some("s0".into()));
        pin(&mut app, Some("s1".into()));
        web.looked = None;
        web.look();
        pin(&mut web, Some("s2".into()));

        app.pin("shop", change.map(str::to_owned), Some("s1".into()));
        assert_eq!(pinned(&app).as_deref(), Some("s2"), "{change:?}: it is shown now");
        assert_eq!(app.snapshot().pin_problem.as_deref(), Some(crate::pins::OTHER));
        assert_eq!(
            pinned(&start_with_pins(folder.path()).1).as_deref(),
            Some("s2"),
            "on disk"
        );
        // Now that it has been seen, the choice counts.
        pin(&mut app, change.map(str::to_owned));
        assert_eq!((pinned(&app).as_deref(), app.snapshot().pin_problem), (change, None));
    }
}

#[test]
fn what_was_pinned_elsewhere_while_jaeger_was_asked_stays() {
    let folder = tempfile::tempdir().unwrap();
    let [(mac, mut app), (_, mut web)] = [(); 2].map(|()| start_with_pins(folder.path()));
    mac.borrow_mut().hanging.push("shop");
    pin(&mut app, Some("s1".into()));
    pin(&mut web, Some("s2".into()));
    app.looked = None;
    app.look();
    let trace = json("s1", 15);
    app.traces
        .0
        .send(("shop".to_owned(), (app.pins_asked, Ok(trace))))
        .unwrap();
    app.look_at_pins(QUICK);
    assert_eq!(pinned(&app).as_deref(), Some("s2"));
    assert_eq!(app.snapshot().pin_problem.as_deref(), Some(crate::pins::OTHER));
}

#[test]
fn asking_for_the_same_pin_twice_does_nothing_more() {
    let folder = tempfile::tempdir().unwrap();
    let (_, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s1".into()));
    pin(&mut following, Some("s2".into()));
    // Again, by a window that still thinks that the first one is pinned.
    following.pin("shop", Some("s2".into()), Some("s1".into()));
    assert_eq!(
        (pinned(&following).as_deref(), following.snapshot().pin_problem),
        (Some("s2"), None)
    );
    pin(&mut following, Some("s1".into()));
    assert_eq!(pinned(&following).as_deref(), Some("s1"), "undo still works");
    pin(&mut following, None);
    following.pin("shop", None, Some("s1".into()));
    assert_eq!((pinned(&following), following.snapshot().pin_problem), (None, None));
}

#[test]
fn a_project_that_was_asked_for_opens_once_it_runs() {
    for (name, problem) in [("wiki", Problem::ProjectStopped), ("wikki", Problem::UnknownProject)] {
        let (mac, mut following) = start();
        mac.borrow_mut().projects.retain(|project| project.name != name);
        following.open(name.into());
        let mut look = || {
            following.looked = None;
            following.look();
            following.snapshot()
        };
        for _ in 0..2 {
            let snapshot = look();
            assert_eq!(
                (snapshot.open.as_deref(), snapshot.problem),
                (Some(name), Some(problem))
            );
            assert_eq!(snapshot.project().unwrap().name, name, "the window has a name for it");
        }
        mac.borrow_mut().docker_off = true;
        assert_eq!(look().problem, Some(Problem::DockerOff));
        mac.borrow_mut().docker_off = false;
        mac.borrow_mut().projects.push(project(name));
        mac.borrow_mut().jaeger.insert(name.into(), vec![request("w1", 30)]);
        let snapshot = look();
        assert_eq!((ids(&snapshot), snapshot.problem), (vec!["w1"], None));
        assert_eq!(
            snapshot
                .projects
                .iter()
                .filter(|listed| listed.project.name == name)
                .count(),
            1
        );
        // Left again, it is only in the menu when it runs.
        mac.borrow_mut().projects.pop();
        look();
        following.open("shop".into());
        following.looked = None;
        following.look();
        let listed = following.snapshot().projects;
        assert!(listed.iter().all(|listed| listed.project.name != name));
    }
}

#[test]
fn the_window_hears_that_a_pin_is_gone_also_without_requests() {
    let folder = tempfile::tempdir().unwrap();
    let (_, mut following) = start_with_pins(folder.path());
    pin(&mut following, Some("s2".into()));

    // Quit, `ddev restart`, and open again: the pin is still there, and Jaeger is empty.
    let (mac, mut following) = start();
    following.keeper = Keeper::new(Some(Pins::at(folder.path())));
    mac.borrow_mut().jaeger.clear();
    let (ask, asked) = channel();
    ask.send(Asked::Pin("shop".into(), None, Some("s2".into()))).unwrap();
    drop(ask);
    let told = RefCell::new(Vec::new());
    follow(following, &asked, |snapshot| {
        assert!(snapshot.requests.is_empty());
        told.borrow_mut()
            .push(snapshot.pinned.map(|pinned| pinned.request.trace_id.clone()));
    });
    assert_eq!(told.into_inner(), [Some("s2".to_owned()), None]);
}
