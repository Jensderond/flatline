//! The page: the UI with a connection to the server as its source, which comes back by itself.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use flatline_core::Problem;
use flatline_ui::{Snapshot, Source, Waker};
use wasm_bindgen::prelude::*;
use web_sys::{CloseEvent, MessageEvent, WebSocket};

use crate::{Asked, OTHER_BUILD, Received};

/// Between two tries to reach a server that stopped.
const PAUSE_MS: i32 = 1000;

#[wasm_bindgen(start)]
pub fn start() {
    let url = location().and_then(|location| location.href().ok()).unwrap_or_default();
    flatline_ui::app_at(&url, Server::default()).run();
}

#[wasm_bindgen]
extern "C" {
    /// Set by `start.js`: where this build of the page talks to its server.
    #[wasm_bindgen(thread_local_v2, js_name = FLATLINE_LIVE)]
    static LIVE: String;
}

fn location() -> Option<web_sys::Location> {
    Some(web_sys::window()?.location())
}

#[derive(Clone, Default)]
struct Server(Rc<Page>);

#[derive(Default)]
struct Page {
    waker: RefCell<Option<Waker>>,
    /// What the window hasn't seen yet.
    news: RefCell<Option<Snapshot>>,
    /// The last thing the server said.
    last: RefCell<Snapshot>,
    received: RefCell<Received>,
    /// The project that was asked for. Without one the server chooses.
    project: RefCell<Option<String>>,
    connection: RefCell<Option<Connection>>,
    is_open: Cell<bool>,
    /// That it stopped is told once, and not after every try.
    is_stopped: Cell<bool>,
}

/// The socket, and what it calls.
struct Connection {
    socket: WebSocket,
    _open: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

impl Source for Server {
    fn start(&mut self, waker: Waker) {
        *self.0.waker.borrow_mut() = Some(waker);
        connect(&self.0);
    }

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.news.borrow_mut().take()
    }

    fn open(&mut self, project: &str) {
        *self.0.project.borrow_mut() = Some(project.to_owned());
        if self.0.is_open.get() {
            self.0.ask();
        } else if !self.0.last.borrow().projects.is_empty() {
            // It was there before, so it has stopped. At the start it is only on its way.
            self.0.stopped();
        }
    }

    /// Only asked once. What wasn't answered when the connection broke, is asked again by the user or not at all.
    fn pin(&mut self, _: &str, trace_id: Option<&str>, seen: Option<&str>) {
        if self.0.is_open.get() {
            let own = |id: Option<&str>| id.map(str::to_owned);
            self.0.send(&Asked::Pin {
                wanted: own(trace_id),
                seen: own(seen),
            });
        } else {
            self.0.stopped();
        }
    }
}

const NEEDS_SERVER: &str = "Pinning needs the Flatline server";

impl Page {
    fn tell(&self, snapshot: Snapshot) {
        let unseen = self.news.borrow_mut().take();
        *self.news.borrow_mut() = Some(snapshot.instead_of(unseen));
        if let Some(waker) = &*self.waker.borrow() {
            waker();
        }
    }

    fn ask(&self) {
        self.send(&Asked::Open(self.project.borrow().clone()));
    }

    fn send(&self, asked: &Asked) {
        let (asked, connection) = (serde_json::to_string(asked), self.connection.borrow());
        if let (Ok(asked), Some(connection)) = (asked, &*connection) {
            // Refused only when it isn't open. Then the project is asked for again once it is.
            connection.socket.send_with_str(&asked).ok();
        }
    }

    fn hear(&self, message: &str) {
        match serde_json::from_str(message) {
            Ok(news) => {
                let snapshot = self.received.borrow_mut().snapshot(news);
                // After a break the same project continues, also when it was the server that chose it.
                let mut project = self.project.borrow_mut();
                *project = project.take().or(snapshot.open.clone());
                *self.last.borrow_mut() = snapshot.clone();
                self.tell(snapshot);
            }
            Err(error) => wasm_bindgen::throw_str(&format!("Flatline can’t read what its server says: {error}")),
        }
    }

    /// The last data stays. Of another project than that there is none.
    fn stopped(&self) {
        let last = self.last.borrow().clone();
        let project = self.project.borrow().clone().or(last.open.clone());
        let last = if project == last.open {
            last
        } else {
            Snapshot {
                projects: last.projects,
                open: project,
                ..Snapshot::default()
            }
        };
        self.tell(Snapshot {
            problem: Some(Problem::ServerStopped),
            pin_problem: Some(NEEDS_SERVER.to_owned()),
            ..last
        });
    }
}

fn connect(page: &Rc<Page>) {
    let host = location().and_then(|location| location.host().ok()).unwrap_or_default();
    let url = LIVE.with(|live| format!("ws://{host}{live}"));
    // Only refused for what is no address.
    let Ok(socket) = WebSocket::new(&url) else { return };

    let here = page.clone();
    let open = Closure::<dyn FnMut()>::new(move || {
        here.is_open.set(true);
        here.is_stopped.set(false);
        // The server knows nothing of what an earlier connection got.
        *here.received.borrow_mut() = Received::default();
        here.ask();
    });
    let here = page.clone();
    let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if let Some(message) = event.data().as_string() {
            here.hear(&message);
        }
    });
    let here = page.clone();
    let close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
        here.is_open.set(false);
        if event.code() == OTHER_BUILD {
            if let Some(location) = location() {
                location.reload().ok();
            }
            return;
        }
        if !here.is_stopped.replace(true) {
            here.stopped();
        }
        let here = here.clone();
        let again = Closure::once_into_js(move || connect(&here));
        if let Some(window) = web_sys::window() {
            let again = again.unchecked_ref();
            window
                .set_timeout_with_callback_and_timeout_and_arguments_0(again, PAUSE_MS)
                .ok();
        }
    });
    socket.set_onopen(Some(open.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(close.as_ref().unchecked_ref()));
    *page.connection.borrow_mut() = Some(Connection {
        socket,
        _open: open,
        _message: message,
        _close: close,
    });
}
