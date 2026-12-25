//! The window with made-up data, to look at or to draw to a file without a window:
//!
//! ```sh
//! cargo run -p flatline-ui --example demo -- --size 1440x900 --scale 2 --at 1.3 --snap window.png \
//!     --script crates/ui/examples/demo/still.json
//! ```
//!
//! The script waits until the line is drawn. It can also press keys and click, and `--help` lists what else there is.
//! `STATE=jaeger-silent` in front of it shows another situation; `states.rs` has their names.

mod data;
mod recorder;
mod sql;
mod states;

use flatline_ui::{Snapshot, Source, Waker};

/// Has its data at once, and never anything new.
struct MadeUp(Option<Snapshot>);

impl Source for MadeUp {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.take()
    }

    fn open(&mut self, _: &str) {}
}

fn main() {
    let now = std::time::UNIX_EPOCH.elapsed().expect("the clock is right").as_millis();
    let snapshot = match std::env::var("STATE") {
        Ok(name) => states::snapshot(&name, now as u64)
            .unwrap_or_else(|| panic!("no such state. There are: {}", states::NAMES.join(", "))),
        Err(_) => data::snapshot(now as u64),
    };
    flatline_ui::app(MadeUp(Some(snapshot))).run();
}
