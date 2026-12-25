//! `flatline web`: the same window in a browser, from a small server for this Mac only.
//!
//! Traces can hold data of customers, so `guard.rs` lets nobody in but the page itself.

mod guard;
mod hub;

use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use flatline_web::{Asked, News, OTHER_BUILD, Sent};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;

use crate::live::Live;
use guard::Guard;
use hub::Hub;

/// `FILES` and `BUILD`, from `build.rs`.
mod page {
    include!(concat!(env!("OUT_DIR"), "/page.rs"));
}

/// The page asks for very little.
const LONGEST_MESSAGE: usize = 4096;
/// After this, a connection without a whole request is closed. A browser just makes another one.
const LONGEST_HEADERS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
/// The answer when a page wants to pin a request that it doesn't have.
const NOT_HERE: &str = "This request isn’t in the list any more, so it can’t be pinned";

#[derive(Debug, PartialEq)]
pub struct Options {
    pub port: u16,
    /// Whether to open the browser.
    pub open: bool,
}

/// Runs until it is stopped.
pub fn run(options: &Options) -> Result<(), String> {
    if page::FILES.is_empty() {
        return Err(
            "this build has no page for the browser. Build it with ./install.sh, or run scripts/build-web.sh first"
                .to_owned(),
        );
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let runtime = runtime.map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let listener = listen(options.port).await?;
        let url = format!("http://127.0.0.1:{}", options.port);
        println!("Flatline is at {url}. Stop it with Ctrl+C.");
        if options.open {
            open(&url);
        }
        serve(listener, Hub::new(|project| Box::new(Live::of(project)))).await
    })
}

/// Only this Mac can reach it.
async fn listen(port: u16) -> Result<TcpListener, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await;
    listener.map_err(|error| match error.kind() {
        ErrorKind::AddrInUse => format!(
            "port {port} is taken. Flatline may be running already: look at http://127.0.0.1:{port}, or use another port: flatline web --port {}",
            port.checked_add(1).unwrap_or(flatline_ui::PORT)
        ),
        _ => format!("port {port} can’t be used: {error}"),
    })
}

/// In the browser that the user chose for this Mac.
fn open(url: &str) {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if Command::new(program).arg(url).spawn().is_err() {
        eprintln!("flatline: the browser can’t be opened. Go to {url} yourself.");
    }
}

async fn serve(listener: TcpListener, hub: Arc<Hub>) -> Result<(), String> {
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    // What belongs to a build has its number in the address, so a browser never mixes two. A project can’t be named `_`.
    let app = Router::new()
        .route("/_/{build}/live", get(live))
        .route("/_/{build}/{*file}", get(file))
        .fallback(index)
        .with_state(hub)
        .layer(axum::middleware::from_fn_with_state(Guard::new(port), guard::check));
    let service = TowerToHyperService::new(app);
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // Mostly too many open files, which passes when others close.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(LONGEST_HEADERS)
            .serve_connection(TokioIo::new(stream), service.clone())
            .with_upgrades();
        // How a connection ends is only the business of its browser.
        tokio::spawn(connection);
    }
}

/// The page is the same for every address in it. Which project and request to open, it reads there itself.
async fn index(uri: axum::http::Uri) -> Response {
    let parts = uri.path().trim_matches('/').split('/').count();
    let html = page::FILES.iter().find(|(name, _)| *name == "index.html");
    match html.and_then(|(_, html)| std::str::from_utf8(html).ok()) {
        Some(html) if parts <= 3 && !uri.path().starts_with("/_/") => {
            Html(html.replace("BUILD", page::BUILD)).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn file(Path((build, file)): Path<(String, String)>) -> Response {
    let found = page::FILES.iter().find(|(name, _)| *name == file);
    let Some((name, bytes)) = found.filter(|_| build == page::BUILD) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = match name.rsplit('.').next() {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("png") => "image/png",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    };
    // Nothing in these files is about a request, and another build has another address.
    let keep = "private, max-age=31536000, immutable";
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, keep)], *bytes).into_response()
}

async fn live(Path(build): Path<String>, State(hub): State<Arc<Hub>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(LONGEST_MESSAGE)
        .max_frame_size(LONGEST_MESSAGE)
        .on_upgrade(async move |mut socket| {
            if build == page::BUILD {
                talk(socket, &hub).await;
            } else {
                let reason = "another build".into();
                let close = CloseFrame {
                    code: OTHER_BUILD,
                    reason,
                };
                // If it is gone already, that is fine too.
                socket.send(Message::Close(Some(close))).await.ok();
            }
        })
}

async fn tell(socket: &mut WebSocket, news: &News) -> Result<(), axum::Error> {
    let text = serde_json::to_string(news).map_err(axum::Error::new)?;
    socket.send(Message::Text(text.into())).await
}

/// With one page, until it closes.
async fn talk(mut socket: WebSocket, hub: &Arc<Hub>) {
    let mut sent = Sent::default();
    let mut seat: Option<hub::Seat> = None;
    loop {
        let news = async {
            match &mut seat {
                Some(seat) => seat.news().await,
                // It says first which project it wants.
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            snapshot = news => {
                if tell(&mut socket, &sent.news(&snapshot)).await.is_err() {
                    return;
                }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                    Ok(Asked::Open(project)) => seat = Some(hub.sit(project.as_deref())),
                    Ok(Asked::Pin { wanted, seen }) => match (&seat, sent.may_pin(wanted.as_deref())) {
                        (Some(seat), Some(project)) => seat.pin(project, wanted.as_deref(), seen.as_deref()),
                        _ => if tell(&mut socket, &sent.refusal(NOT_HERE)).await.is_err() {
                            return;
                        },
                    },
                    Err(_) => return,
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return,
            },
        }
    }
}

#[cfg(test)]
mod tests;
