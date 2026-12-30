//! `cargo bench -p flatline-ui --bench arrows`: the time of every frame while ↓ and ↑ are held in the list of requests,
//! with very large traces between the small ones and new requests that come in. Without a window.
//!
//! After that switching tabs, on the trace of every request in turn, and switching projects.
//!
//! What counts is the end of the list: a held key stutters when a few frames of many are late. A screen of 120 Hz
//! leaves 8.3 ms for a frame, one of 60 Hz 16.7 ms.

#[path = "../examples/demo/data.rs"]
#[expect(dead_code, reason = "this uses a part of it")]
mod data;
#[path = "../examples/demo/many.rs"]
mod many;
#[path = "../examples/demo/recorder.rs"]
#[expect(dead_code, reason = "this uses a part of it")]
mod recorder;
#[path = "../examples/demo/sql.rs"]
mod sql;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use flatline_core::Analysis;
use flatline_ui::{Snapshot, Source, State, Waker};
use many::LISTED;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

const NOW: u64 = 1_790_000_000_000;
const FRAME: f64 = 1.0 / 120.0;
/// The quickest key repeat that macOS has in its settings is 30 ms: about four frames of 120 Hz.
const FRAMES_PER_KEY: usize = 4;
/// A new request comes in this often.
const FRAMES_PER_NEWS: usize = 60;

/// Hands over what the thread that asks Jaeger would have made.
struct Hand(Rc<RefCell<Option<Snapshot>>>);

impl Source for Hand {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.borrow_mut().take()
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, _: &str, _: Option<&str>, _: Option<&str>) {}
}

/// The times of frames in milliseconds, by what happened in them.
#[derive(Default)]
struct Times {
    step: Vec<f64>,
    news: Vec<f64>,
    rest: Vec<f64>,
}

impl Times {
    fn print(&self) {
        let all: Vec<f64> = [&self.step, &self.news, &self.rest]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for (what, times) in [
            ("a step", &self.step),
            ("news", &self.news),
            ("neither", &self.rest),
            ("all frames", &all),
        ] {
            print(what, times);
        }
    }
}

fn print(what: &str, times: &[f64]) {
    let mut times = times.to_vec();
    times.sort_by(f64::total_cmp);
    let at = |part: f64| times[((times.len() - 1) as f64 * part).round() as usize];
    let over = |ms: f64| times.iter().filter(|time| **time > ms).count();
    println!(
        "  {what:12} {:5} frames   p50 {:5.2}   p95 {:5.2}   p99 {:5.2}   longest {:6.2} ms   over 8.3: {:3}   over 16.7: {:3}",
        times.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0),
        over(1000.0 / 120.0),
        over(1000.0 / 60.0),
    );
}

fn main() {
    let rounds: usize = std::env::var("ROUNDS").map_or(5, |rounds| rounds.parse().expect("a number"));
    // The last ones are in the list at first, and the others come in one by one.
    let all = many::requests(LISTED + 2 * LISTED * FRAMES_PER_KEY / FRAMES_PER_NEWS + 2, NOW);
    let spans: Vec<usize> = all.iter().map(|one| one.totals.spans).collect();
    println!(
        "{LISTED} requests of {} to {} spans, {} of them with 3,000 or more",
        spans.iter().min().expect("there are some"),
        spans.iter().max().expect("there are some"),
        spans.iter().rev().take(LISTED).filter(|spans| **spans >= 3000).count(),
    );
    for size in [(1440.0, 900.0), (2560.0, 1600.0)] {
        let mut times = Times::default();
        for _ in 0..rounds {
            // Each round has data of its own, so that letting go of it is measured as well.
            let mut own: Vec<Arc<Analysis>> = all.iter().map(|one| Arc::new(Analysis::clone(one))).collect();
            hold(size, &mut own, &mut times);
        }
        println!("{} × {}, {rounds} times down and up", size.0, size.1);
        times.print();
        switch(size, &all[all.len() - LISTED..]);
    }
}

/// From the newest request to the oldest and back.
fn hold(size: (f32, f32), all: &mut Vec<Arc<Analysis>>, times: &mut Times) {
    let wire = Rc::new(RefCell::new(None));
    let mut coming = all.len() - LISTED;
    let mut listed: Vec<Arc<Analysis>> = all.split_off(coming);
    let of = |listed: &[Arc<Analysis>]| Snapshot {
        requests: listed.to_vec(),
        ..data::snapshot(NOW)
    };
    let projects = of(&listed);
    *wire.borrow_mut() = Some(of(&listed));
    let mut app = flatline_ui::app(Hand(wire.clone())).headless_runtime(size, Env::new(true, 2.0));
    for _ in 0..180 {
        app.frame(FRAME);
    }
    press(&mut app, "r");
    app.frame(FRAME);
    let mut frame = 0;
    for key in [Key::Down, Key::Up] {
        for step in 0..LISTED {
            for part in 0..FRAMES_PER_KEY {
                frame += 1;
                let has_news = frame % FRAMES_PER_NEWS == 2 && coming > 0;
                if has_news {
                    coming -= 1;
                    listed.insert(0, all.pop().expect("there is one more"));
                    // The thread that follows lets go of it first.
                    listed.truncate(LISTED);
                    *wire.borrow_mut() = Some(Snapshot {
                        requests: listed.clone(),
                        ..projects.clone()
                    });
                }
                let start = Instant::now();
                if part == 0 {
                    let event = KeyEvent {
                        key: key.clone(),
                        mods: Mods::default(),
                    };
                    if step == 0 {
                        app.key(event)
                    } else {
                        app.repeat_key(event)
                    }
                }
                app.frame(FRAME);
                let time = start.elapsed().as_secs_f64() * 1000.0;
                match (part, has_news) {
                    (_, true) => times.news.push(time),
                    (0, _) => times.step.push(time),
                    _ => times.rest.push(time),
                }
            }
        }
    }
}

/// Opens the trace of every request, and goes to another project and back.
fn switch(size: (f32, f32), listed: &[Arc<Analysis>]) {
    let wire = Rc::new(RefCell::new(None));
    let of = |project: &str, requests: &[Arc<Analysis>]| Snapshot {
        requests: requests.to_vec(),
        open: Some(project.to_owned()),
        ..data::snapshot(NOW)
    };
    let projects = [of("harbour-museum", listed), of("loom-and-thread", &listed[1..])];
    *wire.borrow_mut() = Some(projects[0].clone());
    let mut app = flatline_ui::app(Hand(wire.clone())).headless_runtime(size, Env::new(true, 2.0));
    for _ in 0..180 {
        app.frame(FRAME);
    }
    let timed = |app: &mut Runtime<State>, act: &dyn Fn(&mut Runtime<State>)| {
        let start = Instant::now();
        act(app);
        app.frame(FRAME);
        let time = start.elapsed().as_secs_f64() * 1000.0;
        app.frame(FRAME);
        time
    };
    let (mut to_trace, mut in_trace, mut back) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..LISTED {
        press(&mut app, "r");
        app.key(KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        });
        app.frame(FRAME);
        to_trace.push(timed(&mut app, &|app| press(app, "t")));
        in_trace.push(timed(&mut app, &|app| {
            app.key(KeyEvent {
                key: Key::Down,
                mods: Mods::default(),
            });
        }));
        back.push(timed(&mut app, &|app| press(app, "f")));
    }
    let mut project = Vec::new();
    for i in 0..LISTED {
        let next = projects[(i + 1) % 2].clone();
        project.push(timed(&mut app, &|_| *wire.borrow_mut() = Some(next.clone())));
    }
    print("to trace", &to_trace);
    print("row down", &in_trace);
    print("to findings", &back);
    print("project", &project);
}

fn press(app: &mut Runtime<State>, letter: &str) {
    app.key(KeyEvent {
        key: Key::Text(letter.into()),
        mods: Mods::default(),
    });
}
