//! The window with made-up data, to look at or to draw to a file without a window:
//!
//! ```sh
//! cargo run -p flatline-ui --example demo -- --size 1440x900 --scale 2 --at 1.3 --snap window.png \
//!     --script crates/ui/examples/demo/still.json
//! ```
//!
//! The script waits until the line is drawn. It can also press keys and click, and `--help` lists what else there is.
//! `STATE=jaeger-silent` in front of it shows another situation; `states.rs` has their names. With `STATE=many` there are
//! 100 requests, many of them very large, and a new one comes in every half second. `ADDRESS=http://127.0.0.1:4170/`
//! shows the window as it is in a browser on that address.

mod data;
mod many;
mod recorder;
mod sql;
mod states;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flatline_ui::{Snapshot, Source, Waker};

/// Has its data at once, and after that only news about pinning.
struct MadeUp {
    snapshot: Snapshot,
    news: bool,
}

impl Source for MadeUp {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        std::mem::take(&mut self.news).then(|| self.snapshot.clone())
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, _: &str, trace_id: Option<&str>, _: Option<&str>) {
        self.snapshot.pinned = trace_id.and_then(|id| self.snapshot.request(id).cloned());
        self.news = true;
    }
}

/// Gives a new request now and then, from a thread of its own.
struct Many {
    first: Snapshot,
    news: Arc<Mutex<Option<Snapshot>>>,
}

impl Many {
    const COMING: usize = 60;

    fn new(now_ms: u64) -> Self {
        let first = Snapshot {
            requests: many::requests(many::LISTED + Self::COMING, now_ms),
            ..data::snapshot(now_ms)
        };
        Self {
            first,
            news: Arc::default(),
        }
    }
}

impl Source for Many {
    fn start(&mut self, waker: Waker) {
        let news = self.news.clone();
        let mut snapshot = std::mem::take(&mut self.first);
        let mut coming: Vec<_> = snapshot.requests.drain(..Self::COMING).collect();
        *news.lock().expect("nothing panics") = Some(snapshot.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            while let Some(request) = coming.pop() {
                std::thread::sleep(Duration::from_millis(500));
                snapshot.requests.insert(0, request);
                snapshot.requests.truncate(many::LISTED);
                *news.lock().expect("nothing panics") = Some(snapshot.clone());
                waker();
            }
        });
    }

    fn latest(&mut self) -> Option<Snapshot> {
        self.news.lock().expect("nothing panics").take()
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, _: &str, _: Option<&str>, _: Option<&str>) {}
}

fn main() {
    let now = std::time::UNIX_EPOCH.elapsed().expect("the clock is right").as_millis();
    let state = std::env::var("STATE");
    if state.as_deref() == Ok("many") {
        return flatline_ui::app(Many::new(now as u64)).run();
    }
    let snapshot = match state {
        Ok(name) => states::snapshot(&name, now as u64)
            .unwrap_or_else(|| panic!("no such state. There are: {}", states::NAMES.join(", "))),
        Err(_) => data::snapshot(now as u64),
    };
    let source = MadeUp { snapshot, news: true };
    match std::env::var("ADDRESS") {
        Ok(address) => flatline_ui::app_at(&address, source).run(),
        Err(_) => flatline_ui::app(source).run(),
    }
}
