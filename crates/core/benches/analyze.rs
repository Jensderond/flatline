//! `cargo bench -p flatline-core`: how long reading and analysing a large trace takes.

#[path = "../tests/common/mod.rs"]
mod common;

use std::hint::black_box;
use std::time::Instant;

use flatline_core::{Analysis, Framework, Trace};

fn main() {
    for spans in [500, 5_000, 10_000] {
        let json = common::large(spans).json();
        let trace = Trace::from_json(&json).expect("a trace");
        let site = common::site(Framework::Craft);
        println!(
            "{:>6} spans, {:.1} MB   read {}   analyse {}",
            trace.span_count(),
            json.len() as f64 / 1e6,
            measure(|| _ = black_box(Trace::from_json(&json))),
            measure(|| _ = black_box(Analysis::new(&trace, &site))),
        );
    }
}

/// Median and slowest of 50 runs.
fn measure(mut work: impl FnMut()) -> String {
    let mut times: Vec<f64> = (0..50)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    format!("{:.2} ms (slowest {:.2})", times[25], times[49])
}
