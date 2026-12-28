//! `cargo bench -p flatline-ui`: how long one frame of the trace takes with 5,000 spans, all unfolded, without a
//! window. A screen of 120 Hz leaves 8.3 ms for a frame.

#[path = "../examples/demo/recorder.rs"]
#[expect(dead_code, reason = "this uses a part of it")]
mod recorder;

use std::sync::Arc;
use std::time::Instant;

use flatline_core::{Analysis, Framework, Site};
use flatline_ui::{Snapshot, Source, State, Waker};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

struct Once(Option<Snapshot>);

impl Source for Once {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.take()
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, _: &str, _: Option<&str>, _: Option<&str>) {}
}

/// 5,000 queries, one by one, with a long pause now and then.
fn page() -> Analysis {
    let mut r = recorder::Recorder::new(7, 1_790_000_000_000);
    r.template("shop/index.twig", |r| {
        for i in 0..5000 {
            r.query("INSERT INTO `queue` (`channel`, `job`) VALUES (:qp0, :qp1)", 0.6);
            r.php(if i % 50 == 0 { 5.0 } else { 0.1 });
        }
    });
    let site = Site {
        name: "harbour-museum".into(),
        framework: Framework::Craft,
    };
    Analysis::new(&r.finish("GET", "/crowded", 200), &site)
}

fn press(app: &mut Runtime<State>, key: Key) {
    app.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
}

fn main() {
    let snapshot = Snapshot {
        requests: vec![Arc::new(page())],
        ..Default::default()
    };
    let app = flatline_ui::app(Once(Some(snapshot)));
    let mut app = app.headless_runtime((1440.0, 900.0), Env::new(true, 2.0));
    for _ in 0..90 {
        app.frame(1.0 / 60.0);
    }
    // The finding in the trace, and all its runs.
    press(&mut app, Key::Enter);
    app.frame(1.0 / 60.0);
    measure("unfold and fold", &mut app, |app, i| {
        press(app, if i % 2 == 0 { Key::Right } else { Key::Left });
    });
    press(&mut app, Key::Right);
    app.frame(1.0 / 60.0);
    let rows = app.scroll_max_f64("trace").expect("the trace is open").1 / 26.0;
    assert!(rows > 4900.0, "all are unfolded: {rows}");
    measure("arrow down", &mut app, |app, _| press(app, Key::Down));
    measure("scroll 6,000 pt/s", &mut app, |app, _| app.wheel(900.0, 700.0, -100.0));
    measure("scroll 30,000 pt/s", &mut app, |app, i| {
        app.wheel(900.0, 700.0, if i / 200 % 2 == 0 { 500.0 } else { -500.0 });
    });
    measure("pointer over rows", &mut app, |app, i| {
        app.pointer_move(750.0 + (i % 600) as f32, 400.0 + (i * 7 % 400) as f32);
    });
    measure("pointer over the line", &mut app, |app, i| {
        app.pointer_move(750.0 + (i % 600) as f32, 150.0);
    });
    app.pointer_move(750.0, 150.0);
    app.pointer_down(750.0, 150.0);
    measure("drag over the line", &mut app, |app, i| {
        app.pointer_move(770.0 + (i % 600) as f32, 150.0);
    });
    assert!(app.find("beat-drag").is_some(), "it is a drag");
    app.pointer_up(1100.0, 150.0);
    app.frame(1.0 / 60.0);
    assert!(app.find("part").is_some(), "a part is shown");
    press(&mut app, Key::Escape);
    app.frame(1.0 / 60.0);
    assert!(app.find("part").is_none(), "the whole request is shown");
    // Every frame shows a part, or the whole request again.
    measure("let go, and back", &mut app, |app, i| {
        if i % 2 == 0 {
            app.pointer_move(750.0, 150.0);
            app.pointer_down(750.0, 150.0);
            app.pointer_move(1100.0, 150.0);
            app.pointer_up(1100.0, 150.0);
        } else {
            press(app, Key::Escape);
        }
    });
}

/// 600 frames, each after `act`.
fn measure(what: &str, app: &mut Runtime<State>, act: impl Fn(&mut Runtime<State>, usize)) {
    let mut times: Vec<f64> = (0..600)
        .map(|i| {
            let start = Instant::now();
            act(app, i);
            app.frame(1.0 / 60.0);
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{what:22} p50 {:5.2}   p99 {:5.2}   slowest {:5.2} ms",
        times[300], times[594], times[599]
    );
}
