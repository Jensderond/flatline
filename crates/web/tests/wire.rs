//! What the page has after every message is what the server had.

#[expect(dead_code, reason = "other examples use the rest")]
#[path = "../../ui/examples/demo/data.rs"]
mod data;
#[expect(dead_code, reason = "other examples use the rest")]
#[path = "../../ui/examples/demo/recorder.rs"]
mod recorder;
#[path = "../../ui/examples/demo/sql.rs"]
mod sql;

use std::sync::Arc;

use flatline_core::Problem;
use flatline_ui::Snapshot;
use flatline_web::{Received, Sent};
use serde_json::Value;

const NOW: u64 = 1_790_000_000_000;

#[derive(Default)]
struct Line {
    sent: Sent,
    received: Received,
}

impl Line {
    /// Sends it, checks what arrives, and gives the number of bytes.
    fn carries(&mut self, snapshot: &Snapshot) -> usize {
        let message = serde_json::to_string(&self.sent.news(snapshot)).unwrap();
        let there = self.received.snapshot(serde_json::from_str(&message).unwrap());
        assert_eq!(there.projects, snapshot.projects);
        assert_eq!(there.open, snapshot.open);
        assert_eq!(there.problem, snapshot.problem);
        assert_eq!(there.pin_problem, snapshot.pin_problem);
        let pinned = |snapshot: &Snapshot| snapshot.pinned.as_ref().map(|pinned| pinned.request.clone());
        assert_eq!(pinned(&there), pinned(snapshot));
        let requests = |snapshot: &Snapshot| -> Vec<Value> {
            let requests = snapshot.requests.iter();
            requests
                .map(|request| serde_json::to_value(&**request).unwrap())
                .collect()
        };
        let (there, here) = (requests(&there), requests(snapshot));
        assert!(same(&there.into(), &here.into()), "the same requests in the same order");
        message.len()
    }
}

/// Reading a number may change its last bit.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            (a - b).abs() <= a.abs() * 1e-12
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

#[test]
fn a_request_goes_over_the_line_once() {
    let mut line = Line::default();
    let mut snapshot = data::snapshot(NOW);
    let everything = line.carries(&snapshot);
    let nothing_new = line.carries(&snapshot);
    assert!(nothing_new < everything / 50, "{nothing_new} of {everything}");

    snapshot.requests.insert(0, Arc::new(data::about(3, NOW + 1000)));
    let one = line.carries(&snapshot);
    assert!(nothing_new < one && one < everything / 3, "{one} of {everything}");

    // The oldest falls off, and something is the matter.
    snapshot.requests.pop();
    snapshot.problem = Some(Problem::JaegerSilent);
    assert!(line.carries(&snapshot) < nothing_new * 2);
}

#[test]
fn a_pinned_request_goes_over_the_line_once() {
    let mut line = Line::default();
    let mut snapshot = data::after_a_fix(NOW);
    let pinned = snapshot.pinned.take();
    line.carries(&snapshot);
    let nothing_new = line.carries(&snapshot);
    snapshot.pinned = pinned;
    snapshot.pin_problem = Some("not this one".into());
    assert!(line.carries(&snapshot) > nothing_new * 5);
    snapshot.pin_problem = None;
    assert!(line.carries(&snapshot) < nothing_new * 2);
    snapshot.pinned = None;
    line.carries(&snapshot);
}

#[test]
fn a_request_that_grew_replaces_what_the_page_had() {
    let mut line = Line::default();
    let mut snapshot = data::snapshot(NOW);
    let mut part = snapshot.requests[0].as_ref().clone();
    let whole = std::mem::replace(&mut snapshot.requests[0], {
        part.request.partial = true;
        part.findings.clear();
        Arc::new(part)
    });
    line.carries(&snapshot);
    snapshot.requests[0] = whole;
    line.carries(&snapshot);
}

#[test]
fn another_project_leaves_nothing_behind() {
    let mut line = Line::default();
    let snapshot = data::snapshot(NOW);
    line.carries(&snapshot);
    line.carries(&Snapshot::default());
    line.carries(&snapshot);
}
