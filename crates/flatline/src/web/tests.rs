//! The real server on a port of its own, with made-up projects behind it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use flatline_core::{Analysis, Framework, Problem, Project, Site, Trace};
use flatline_ui::{Listed, Snapshot, Source, Waker};
use futures_util::{SinkExt, StreamExt};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message as Said};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::*;

/// What stands in for Docker and Jaeger. It says something once, and again when a test wants it to.
#[derive(Default)]
struct Mac {
    /// For which project each source was started, and its waker.
    started: Vec<(Option<String>, Waker)>,
    dropped: usize,
    /// What had to be pinned: the project, the request, and the one that the page knew.
    asked: Vec<[Option<String>; 3]>,
    pinned: Option<Arc<Analysis>>,
    /// The only request besides the first one of each project. Without it, only that one.
    second: bool,
    stopped: Vec<&'static str>,
}

/// `shop-1`, or whatever its trace ID is.
fn request(id: &str) -> Arc<Analysis> {
    let trace = serde_json::json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": [{
        "traceId": id, "spanId": "1", "flags": 0x100, "name": "GET", "kind": 2,
        "startTimeUnixNano": 1_000_000_000, "endTimeUnixNano": 2_000_000_000,
    }] }] }] } });
    let site = Site {
        name: "shop".into(),
        framework: Framework::Laravel,
    };
    Arc::new(Analysis::new(
        &Trace::from_json(trace.to_string().as_bytes()).unwrap(),
        &site,
    ))
}

struct MadeUp {
    project: Option<String>,
    mac: Arc<Mutex<Mac>>,
}

const RUNNING: [&str; 3] = ["blog", "shop", "wiki"];

impl Source for MadeUp {
    fn start(&mut self, waker: Waker) {
        self.mac
            .lock()
            .unwrap()
            .started
            .push((self.project.clone(), waker.clone()));
        std::thread::spawn(move || waker());
    }

    fn latest(&mut self) -> Option<Snapshot> {
        let project = |name: &str, newest_ms| Listed {
            project: Project {
                name: name.into(),
                root: "/".into(),
                project_type: "laravel".into(),
                php: "8.4".into(),
                url: None,
                service: name.into(),
                jaeger: None,
                addon: true,
                tracing: true,
                insights: true,
            },
            newest_ms: Some(newest_ms),
        };
        let mac = self.mac.lock().unwrap();
        let newest = ["shop", "wiki", "blog"]
            .into_iter()
            .find(|name| !mac.stopped.contains(name));
        let open = self.project.clone().or(newest.map(str::to_owned));
        let Some(open) = open else {
            return Some(Snapshot {
                problem: Some(Problem::NoProjects),
                ..Snapshot::default()
            });
        };
        self.project = Some(open.clone());
        let runs = RUNNING.contains(&open.as_str()) && !mac.stopped.contains(&open.as_str());
        let second = mac.second.then(|| request(&format!("{open}-2")));
        Some(Snapshot {
            projects: [project("blog", 1), project("shop", 3), project("wiki", 2)]
                .into_iter()
                .filter(|listed| listed.project.name == open || !mac.stopped.contains(&listed.project.name.as_str()))
                .collect(),
            problem: (!runs).then_some(Problem::ProjectStopped),
            requests: second.into_iter().chain([request(&format!("{open}-1"))]).collect(),
            pinned: mac.pinned.clone(),
            open: Some(open),
            ..Snapshot::default()
        })
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, project: &str, trace_id: Option<&str>, seen: Option<&str>) {
        let mut mac = self.mac.lock().unwrap();
        mac.asked
            .push([Some(project), trace_id, seen].map(|id| id.map(str::to_owned)));
        mac.pinned = trace_id.map(request);
        for (_, waker) in mac.started.clone() {
            std::thread::spawn(move || waker());
        }
    }
}

impl Drop for MadeUp {
    fn drop(&mut self) {
        self.mac.lock().unwrap().dropped += 1;
    }
}

async fn start() -> (u16, Arc<Mutex<Mac>>) {
    let mac = Arc::new(Mutex::new(Mac::default()));
    let listener = listen(0).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let behind = mac.clone();
    let hub = Hub::new(move |project| {
        Box::new(MadeUp {
            project: project.map(str::to_owned),
            mac: behind.clone(),
        })
    });
    tokio::spawn(serve(listener, hub));
    (port, mac)
}

/// Sends exactly these lines. `PORT` in them is the port of the server.
async fn ask(port: u16, lines: &str) -> String {
    let request = lines.replace("PORT", &port.to_string()) + "\r\nConnection: close\r\n\r\n";
    let answer = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).ok();
        String::from_utf8_lossy(&answer).into_owned()
    });
    answer.await.unwrap()
}

fn status(answer: &str) -> &str {
    answer.split(' ').nth(1).unwrap_or("none")
}

/// The addresses of the server: the page, a file of it, and the data.
fn addresses() -> [String; 4] {
    let build = page::BUILD;
    [
        "/".into(),
        "/shop/4bf92f3/findings".into(),
        format!("/_/{build}/app.js"),
        format!("/_/{build}/live"),
    ]
}

const UPGRADE: &str = "\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==";

#[tokio::test]
async fn refuses_every_other_website() {
    let (port, mac) = start().await;
    let ours = "Host: 127.0.0.1:PORT";
    let foreign = [
        // Rebinding: the name of the attacker points at this Mac.
        "Host: evil.test".into(),
        "Host: evil.test:PORT".into(),
        "Host: 127.0.0.1:PORT.evil.test".into(),
        "Host: 127.0.0.1".into(),
        "Host: 127.0.0.1:1".into(),
        "Host: 0.0.0.0:PORT".into(),
        "Host: ".into(),
        "X-Host: 127.0.0.1:PORT".into(),
        format!("{ours}\r\nHost: evil.test"),
        format!("Host: evil.test\r\n{ours}"),
        format!("{ours}\r\nOrigin: https://evil.test"),
        format!("{ours}\r\nOrigin: null"),
        format!("{ours}\r\nOrigin: "),
        format!("{ours}\r\nOrigin: http://127.0.0.1"),
        // Another site on this Mac.
        format!("{ours}\r\nOrigin: http://localhost:3000"),
        format!("{ours}\r\nOrigin: http://localhost:PORT"),
        format!("{ours}\r\nOrigin: https://127.0.0.1:PORT"),
        format!("{ours}\r\nOrigin: http://127.0.0.1:PORT\r\nOrigin: https://evil.test"),
        // An image, a script, a frame, a form.
        format!("{ours}\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: image"),
        format!("{ours}\r\nSec-Fetch-Site: same-site\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: script"),
        format!("{ours}\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: iframe"),
        format!("{ours}\r\nSec-Fetch-Site: cross-site"),
        format!("{ours}\r\nSec-Fetch-Site: nonsense"),
        format!(
            "{ours}\r\nOrigin: https://evil.test\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document"
        ),
    ];
    for address in addresses() {
        for headers in &foreign {
            for method in ["GET", "POST", "HEAD", "OPTIONS"] {
                let upgrade = if address.ends_with("live") { UPGRADE } else { "" };
                let answer = ask(port, &format!("{method} {address} HTTP/1.1\r\n{headers}{upgrade}")).await;
                // Without a `Host` there may be no answer at all.
                assert!(
                    ["403", "400"].contains(&status(&answer)),
                    "{method} {address} {headers}: {answer}"
                );
                assert!(!answer.contains("shop"), "{answer}");
                assert!(!answer.to_lowercase().contains("access-control"), "{answer}");
            }
        }
        let other = format!("GET http://evil.test{address} HTTP/1.1\r\n{ours}");
        assert_eq!(status(&ask(port, &other).await), "403");
    }
    assert!(mac.lock().unwrap().started.is_empty(), "nothing was looked up for them");
}

#[tokio::test]
async fn lets_in_its_own_page() {
    let (port, _) = start().await;
    let found = if page::FILES.is_empty() { "404" } else { "200" };
    let own = [
        "Host: 127.0.0.1:PORT",
        "Host: localhost:PORT",
        "Host: 127.0.0.1:PORT\r\nSec-Fetch-Site: none\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document",
        "Host: 127.0.0.1:PORT\r\nSec-Fetch-Site: same-origin",
        "Host: localhost:PORT\r\nOrigin: http://localhost:PORT\r\nSec-Fetch-Site: same-origin",
    ];
    let [index, inside, script, live] = addresses();
    for headers in own {
        for address in [&index, &inside, &script] {
            let answer = ask(port, &format!("GET {address} HTTP/1.1\r\n{headers}")).await;
            assert_eq!(status(&answer), found, "{address} {headers}");
        }
    }
    let link =
        "Host: 127.0.0.1:PORT\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document";
    let by_link = async |address: &str| ask(port, &format!("GET {address} HTTP/1.1\r\n{link}")).await;
    assert_eq!(status(&by_link(&inside).await), found, "a link may open the page");
    assert_eq!(status(&by_link(&script).await), "403", "but nothing else");
    assert_eq!(status(&by_link(&live).await), "403");
}

#[tokio::test]
async fn every_answer_protects_itself() {
    let (port, _) = start().await;
    let [index, _, script, live] = addresses();
    let requests = [
        format!("GET {index} HTTP/1.1\r\nHost: 127.0.0.1:PORT"),
        format!("GET {script} HTTP/1.1\r\nHost: 127.0.0.1:PORT"),
        format!("GET {live} HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\nOrigin: http://127.0.0.1:PORT{UPGRADE}"),
        "GET /a/b/c/d HTTP/1.1\r\nHost: 127.0.0.1:PORT".into(),
        "POST / HTTP/1.1\r\nHost: 127.0.0.1:PORT".into(),
        "GET / HTTP/1.1\r\nHost: evil.test".into(),
    ];
    for request in requests {
        let answer = ask(port, &request).await.to_lowercase();
        let policy = answer
            .lines()
            .find(|line| line.starts_with("content-security-policy: "));
        let policy = policy.unwrap_or_else(|| panic!("{request}: {answer}"));
        for part in [
            "default-src 'none'",
            "frame-ancestors 'none'",
            "form-action 'none'",
            "base-uri 'none'",
        ] {
            assert!(policy.contains(part), "{policy}");
        }
        let scripts = policy.split("; ").find(|part| part.starts_with("script-src"));
        assert_eq!(scripts, Some("script-src 'self' 'wasm-unsafe-eval'"));
        for header in [
            "x-frame-options: deny",
            "x-content-type-options: nosniff",
            "referrer-policy: no-referrer",
            "cross-origin-resource-policy: same-origin",
            "cross-origin-opener-policy: same-origin",
        ] {
            assert!(answer.contains(header), "{request}: {header}");
        }
        let is_kept = answer.contains("immutable");
        assert_eq!(
            is_kept,
            request.contains("app.js") && !page::FILES.is_empty(),
            "{request}"
        );
        assert!(is_kept || answer.contains("cache-control: no-store"), "{request}");
    }
}

#[tokio::test]
async fn gives_nothing_but_its_files() {
    let (port, _) = start().await;
    let build = page::BUILD;
    let paths = [
        "/../Cargo.toml".into(),
        "/%2e%2e/%2e%2e/%2e%2e/Cargo.toml".into(),
        format!("/_/{build}/../../Cargo.toml"),
        format!("/_/{build}/%2e%2e/%2e%2e/Cargo.toml"),
        format!("/_/{build}//etc/hosts"),
        "/_/0/app.js".into(),
        "/_/".into(),
    ];
    for path in paths {
        let answer = ask(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:PORT")).await;
        let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        assert!(body.is_empty() || body.contains("<!doctype html>"), "{path}: {answer}");
    }
    for method in ["POST", "PUT", "DELETE", "HEAD", "OPTIONS"] {
        for address in addresses() {
            let answer = ask(port, &format!("{method} {address} HTTP/1.1\r\nHost: 127.0.0.1:PORT")).await;
            assert_eq!(status(&answer), "405", "{method} {address}");
        }
    }
}

// ---------------------------------------------------------------- live

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(port: u16, build: &str, origin: Option<&str>) -> Result<Socket, Error> {
    let mut request = format!("ws://127.0.0.1:{port}/_/{build}/live").into_client_request()?;
    if let Some(origin) = origin {
        request.headers_mut().insert("origin", origin.parse().unwrap());
    }
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}

async fn tab(port: u16, project: Option<&str>) -> Socket {
    let origin = format!("http://127.0.0.1:{port}");
    let mut socket = connect(port, page::BUILD, Some(&origin)).await.unwrap();
    open(&mut socket, project).await;
    socket
}

async fn asks(socket: &mut Socket, asked: Asked) {
    let asked = serde_json::to_string(&asked).unwrap();
    socket.send(Said::text(asked)).await.unwrap();
}

async fn open(socket: &mut Socket, project: Option<&str>) {
    asks(socket, Asked::Open(project.map(str::to_owned))).await;
}

async fn pin(socket: &mut Socket, wanted: Option<&str>, seen: Option<&str>) {
    let [wanted, seen] = [wanted, seen].map(|id| id.map(str::to_owned));
    asks(socket, Asked::Pin { wanted, seen }).await;
}

async fn next(socket: &mut Socket) -> serde_json::Value {
    let message = timeout(Duration::from_secs(5), socket.next()).await;
    let message = message.expect("it says something").unwrap().unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

/// The project in the next message.
async fn hears(socket: &mut Socket) -> String {
    next(socket).await["open"].as_str().unwrap().to_owned()
}

/// The next pinned request, or `None` when there is none any more.
async fn hears_pin(socket: &mut Socket) -> Option<String> {
    loop {
        if let Some(pinned) = next(socket).await["pinned"].get("now") {
            return pinned["request"]["trace_id"].as_str().map(str::to_owned);
        }
    }
}

#[tokio::test]
async fn a_websocket_needs_our_origin() {
    let (port, mac) = start().await;
    for origin in [
        None,
        Some("https://evil.test"),
        Some("http://localhost:3000"),
        Some("null"),
    ] {
        match connect(port, page::BUILD, origin).await {
            Err(Error::Http(answer)) => assert_eq!(answer.status(), 403, "{origin:?}"),
            other => panic!("{origin:?}: {other:?}"),
        }
    }
    assert!(mac.lock().unwrap().started.is_empty());
}

#[tokio::test]
async fn every_tab_has_its_own_project_and_the_same_one_is_followed_once() {
    let (port, mac) = start().await;
    let started = || {
        let mac = mac.lock().unwrap();
        mac.started
            .iter()
            .map(|(project, _)| project.clone())
            .collect::<Vec<_>>()
    };
    let mut one = tab(port, None).await;
    assert_eq!(hears(&mut one).await, "shop", "the newest");
    let mut two = tab(port, None).await;
    let mut three = tab(port, Some("shop")).await;
    assert_eq!(
        (hears(&mut two).await, hears(&mut three).await),
        ("shop".into(), "shop".into())
    );
    assert_eq!(started(), [None], "three tabs, one question");

    open(&mut two, Some("blog")).await;
    assert_eq!(hears(&mut two).await, "blog");
    assert_eq!(started(), [None, Some("blog".into())]);
    // News about one project only reaches its own tabs.
    let waker = mac.lock().unwrap().started[0].1.clone();
    waker();
    assert_eq!(
        (hears(&mut one).await, hears(&mut three).await),
        ("shop".into(), "shop".into())
    );
    let quiet = timeout(Duration::from_millis(200), hears(&mut two)).await;
    assert!(quiet.is_err(), "{quiet:?}");
}

#[tokio::test]
async fn a_tab_that_comes_back_soon_finds_its_project_followed() {
    let (port, mac) = start().await;
    let mut one = tab(port, Some("wiki")).await;
    hears(&mut one).await;
    drop(one);
    sleep(Duration::from_millis(300)).await;
    let mut again = tab(port, Some("wiki")).await;
    assert_eq!(hears(&mut again).await, "wiki");
    assert_eq!(mac.lock().unwrap().started.len(), 1);
    // The first tab has left long ago, but this one is still there.
    sleep(Duration::from_millis(1200)).await;
    assert_eq!(mac.lock().unwrap().dropped, 0);
    let mut beside = tab(port, Some("wiki")).await;
    hears(&mut beside).await;
    assert_eq!(mac.lock().unwrap().started.len(), 1, "and is still found");
    drop((again, beside));
    sleep(Duration::from_millis(1400)).await;
    assert_eq!(mac.lock().unwrap().dropped, 1, "nobody looks, so nothing is asked");
}

#[tokio::test]
async fn an_address_without_a_project_opens_one_that_runs() {
    let (port, mac) = start().await;
    let mut old = tab(port, None).await;
    assert_eq!(hears(&mut old).await, "shop");
    let stop = |name| {
        mac.lock().unwrap().stopped.push(name);
        let started = mac.lock().unwrap().started.clone();
        started.iter().for_each(|(_, waker)| waker());
    };
    // With a tab still open on the one that stopped, which had the newest request.
    stop("shop");
    assert_eq!(hears(&mut old).await, "shop", "that tab stays there");
    let mut new = tab(port, None).await;
    assert_eq!(hears(&mut new).await, "wiki");
    stop("wiki");
    stop("blog");
    // Nothing runs: not the old one, but what a fresh start says.
    let mut none = tab(port, None).await;
    let news = next(&mut none).await;
    assert_eq!(
        (news["open"].as_str(), news["problem"].as_str()),
        (None, Some("no_projects"))
    );
}

#[tokio::test]
async fn a_project_that_is_not_running_is_followed_once_and_stays() {
    let (port, mac) = start().await;
    let mut gone = tab(port, Some("gone")).await;
    assert_eq!(hears(&mut gone).await, "gone");
    let mut again = tab(port, Some("gone")).await;
    assert_eq!(hears(&mut again).await, "gone");
    assert_eq!(mac.lock().unwrap().started.len(), 1);
    let mut other = tab(port, None).await;
    assert_eq!(hears(&mut other).await, "shop");
}

#[tokio::test]
async fn a_page_of_another_build_is_told_to_load_again() {
    let (port, _) = start().await;
    let origin = format!("http://127.0.0.1:{port}");
    let mut socket = connect(port, "0", Some(&origin)).await.unwrap();
    let answer = timeout(Duration::from_secs(5), socket.next()).await;
    match answer.expect("it says so at once") {
        Some(Ok(Said::Close(Some(close)))) => assert_eq!(u16::from(close.code), OTHER_BUILD),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_port_that_is_taken_is_said_with_a_way_out() {
    let (port, _) = start().await;
    let message = listen(port).await.unwrap_err();
    assert!(message.contains("is taken") && message.contains("--port"), "{message}");
}

#[tokio::test]
async fn only_this_mac_can_reach_it() {
    let (port, _) = start().await;
    let addresses = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    // Picks the network address without sending anything.
    if addresses.connect("192.0.2.1:9").is_ok() {
        let own = addresses.local_addr().unwrap().ip();
        let reached = TcpStream::connect_timeout(&(own, port).into(), Duration::from_secs(1));
        assert!(own.is_loopback() || reached.is_err());
    }
}

// ---------------------------------------------------------------- pinning

#[tokio::test]
async fn a_pin_reaches_the_source_once_and_every_tab() {
    let (port, mac) = start().await;
    let mut one = tab(port, Some("shop")).await;
    let mut two = tab(port, Some("shop")).await;
    hears(&mut one).await;
    hears(&mut two).await;
    pin(&mut one, Some("shop-1"), None).await;
    assert_eq!(hears_pin(&mut one).await.as_deref(), Some("shop-1"));
    assert_eq!(hears_pin(&mut two).await.as_deref(), Some("shop-1"), "without asking");
    pin(&mut two, None, Some("shop-1")).await;
    assert_eq!((hears_pin(&mut one).await, hears_pin(&mut two).await), (None, None));
    let own = |id: &str| Some(id.to_owned());
    let expected = [[own("shop"), own("shop-1"), None], [own("shop"), None, own("shop-1")]];
    assert_eq!(mac.lock().unwrap().asked, expected);
}

#[tokio::test]
async fn a_tab_only_pins_requests_that_it_has() {
    let (port, mac) = start().await;
    mac.lock().unwrap().second = true;
    let mut socket = tab(port, Some("shop")).await;
    // Before it has anything.
    pin(&mut socket, Some("shop-1"), None).await;
    for unknown in ["blog-1", "nonsense", "../../shop-1", ""] {
        pin(&mut socket, Some(unknown), None).await;
    }
    let mut refused = 0;
    let mut has_list = false;
    // On a busy machine its list can come after all of those.
    while refused < 4 || !has_list {
        let news = next(&mut socket).await;
        refused += usize::from(news["pin_problem"] == NOT_HERE);
        has_list |= news["order"].as_array().unwrap().contains(&"shop-2".into());
    }
    assert!(
        mac.lock()
            .unwrap()
            .asked
            .iter()
            .all(|asked| asked[1].as_deref() == Some("shop-1"))
    );

    // One that fell off the list can still be pinned again, to undo a change. In another project it can't.
    pin(&mut socket, Some("shop-2"), None).await;
    assert_eq!(hears_pin(&mut socket).await.as_deref(), Some("shop-2"));
    mac.lock().unwrap().second = false;
    pin(&mut socket, None, Some("shop-2")).await;
    assert_eq!(hears_pin(&mut socket).await, None);
    pin(&mut socket, Some("shop-2"), None).await;
    assert_eq!(hears_pin(&mut socket).await.as_deref(), Some("shop-2"));
    pin(&mut socket, None, Some("shop-2")).await;
    assert_eq!(hears_pin(&mut socket).await, None);
    open(&mut socket, Some("blog")).await;
    while hears(&mut socket).await != "blog" {}
    let before = mac.lock().unwrap().asked.len();
    pin(&mut socket, Some("shop-2"), None).await;
    while next(&mut socket).await["pin_problem"] != NOT_HERE {}
    assert_eq!(mac.lock().unwrap().asked.len(), before);
}

// ---------------------------------------------------------------- limits

/// Sends this and gives how long the server keeps the connection open after it.
async fn stays_open(port: u16, bytes: Vec<u8>) -> Duration {
    let open = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        stream.write_all(&bytes).unwrap();
        let since = Instant::now();
        // Until the server closes it, or for as long as is waited.
        stream.read_to_end(&mut Vec::new()).ok();
        since.elapsed()
    });
    open.await.unwrap()
}

#[tokio::test]
async fn a_refused_connection_is_closed_at_once_and_an_unfinished_one_soon() {
    let (port, _) = start().await;
    let refused = stays_open(port, b"GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n".to_vec()).await;
    assert!(refused < Duration::from_millis(700), "{refused:?}");
    for unfinished in ["", "GET / HTTP/1.1\r\nHost: 127.0.0.1"] {
        let waited = stays_open(port, unfinished.into()).await;
        assert!(
            waited > Duration::from_millis(700) && waited < Duration::from_secs(3),
            "{waited:?}"
        );
    }
}

#[tokio::test]
async fn a_long_frame_is_refused_before_it_is_read() {
    let (port, _) = start().await;
    let live = format!("/_/{}/live", page::BUILD);
    let head =
        format!("GET {live} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}{UPGRADE}\r\n\r\n");
    // Says that a megabyte follows, and then nothing comes.
    let mut frame = vec![0x81, 0xff];
    frame.extend((1u64 << 20).to_be_bytes());
    frame.extend([0; 4]);
    let waited = stays_open(port, [head.into_bytes(), frame].concat()).await;
    assert!(waited < Duration::from_secs(1), "{waited:?}");
}

#[tokio::test]
async fn there_are_never_many_followers() {
    let (port, mac) = start().await;
    let alive = || {
        let mac = mac.lock().unwrap();
        (mac.started.len(), mac.started.len() - mac.dropped)
    };
    // One page that asks for one project after another.
    let mut socket = tab(port, None).await;
    for i in 0..40 {
        open(&mut socket, Some(&format!("made-up-{i}"))).await;
        hears(&mut socket).await;
    }
    sleep(Duration::from_millis(200)).await;
    let (started, now) = alive();
    assert!(started > 30 && now <= 4, "{started} {now}");
    // Many pages with a project each.
    let mut tabs = Vec::new();
    for i in 0..50 {
        let mut one = tab(port, Some(&format!("other-{i}"))).await;
        hears(&mut one).await;
        tabs.push(one);
    }
    assert!(alive().1 <= 32, "{:?}", alive());
}
