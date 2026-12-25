//! New requests of one project, found by asking Jaeger again and again for a short period.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::jaeger::{Jaeger, JaegerError, Summary};
use crate::trace::Trace;

/// Call [`Feed::poll`] every second or so.
#[derive(Default)]
pub struct Feed {
    known: HashMap<String, Known>,
    /// The start of the newest request, and when it was found.
    newest: Option<(u64, Instant)>,
}

struct Known {
    start: u64,
    spans: usize,
    changed: Instant,
    complete: bool,
}

/// A trace that is new, or that has more spans than before.
pub struct Arrival {
    pub trace: Trace,
    /// As Jaeger sent it, to pin it.
    pub json: Vec<u8>,
}

/// How far back the first question goes, and for how many traces.
const FIRST_PERIOD: Duration = Duration::from_secs(3600);
const FIRST_LIMIT: usize = 20;
/// Later questions start this long before the newest known request, because slow requests arrive after quick ones.
/// When nothing came in for as long, they start after it: Jaeger then has nothing to read.
const OVERLAP: Duration = Duration::from_secs(30);
const LIMIT: usize = 50;
/// Requests of about the overlap and longer are asked for apart. A little shorter, because they arrive late.
const LONG: Duration = Duration::from_secs(25);
/// A trace that isn't complete and doesn't change for this long never will be: the request broke off.
const GIVE_UP: Duration = Duration::from_secs(5);

impl Feed {
    pub fn new() -> Self {
        Self::default()
    }

    /// What is new since the last time, oldest first.
    pub fn poll(&mut self, jaeger: &Jaeger) -> Result<Vec<Arrival>, JaegerError> {
        let now = SystemTime::now();
        let until = now + Duration::from_secs(60);
        let is_first = self.newest.is_none();
        let mut summaries = match self.period_start() {
            None => jaeger.summaries(now - FIRST_PERIOD, until, FIRST_LIMIT, None)?,
            Some(from) => {
                let mut found = jaeger.summaries(from, until, LIMIT, None)?;
                // A request that ran longer than the overlap started before this period.
                found.extend(jaeger.summaries(now - FIRST_PERIOD, until, LIMIT, Some(LONG))?);
                found
            }
        };
        summaries.sort_by(|a, b| (a.start, &a.trace_id).cmp(&(b.start, &b.trace_id)));
        summaries.dedup_by(|a, b| a.trace_id == b.trace_id);

        let mut arrivals = Vec::new();
        for summary in &summaries {
            if !self.is_news(summary) {
                continue;
            }
            // One that can't be read now is still news the next time. The first time there may be no next time, and
            // then an older request would pass for the newest.
            let json = if is_first {
                jaeger.trace(&summary.trace_id)
            } else {
                jaeger.trace_now(&summary.trace_id)
            };
            let Ok(Some(json)) = json else {
                continue;
            };
            // One that can't be read doesn't take the others along.
            let Ok(Ok(trace)) = std::panic::catch_unwind(|| Trace::from_json(&json)) else {
                continue;
            };
            self.remember(summary, trace.is_complete());
            arrivals.push(Arrival { trace, json });
        }
        self.forget_old();
        Ok(arrivals)
    }

    fn is_news(&self, summary: &Summary) -> bool {
        self.known
            .get(&summary.trace_id)
            .is_none_or(|known| known.spans != summary.spans)
    }

    fn remember(&mut self, summary: &Summary, complete: bool) {
        let now = Instant::now();
        if self.newest.is_none_or(|(start, _)| start < summary.start) {
            self.newest = Some((summary.start, now));
        }
        let known = Known {
            start: summary.start,
            spans: summary.spans,
            changed: now,
            complete,
        };
        self.known.insert(summary.trace_id.clone(), known);
    }

    /// By the clock of the traces, which can differ from the one of this Mac.
    fn period_start(&self) -> Option<SystemTime> {
        let (newest, found) = self.newest?;
        let newest = Duration::from_nanos(newest);
        let after = if found.elapsed() < OVERLAP {
            newest.saturating_sub(OVERLAP)
        } else {
            newest + Duration::from_secs(1) // Jaeger is asked in whole seconds
        };
        let coming_in = self
            .known
            .values()
            .filter(|known| !known.complete && known.changed.elapsed() < GIVE_UP);
        let coming_in = coming_in.map(|known| Duration::from_nanos(known.start).saturating_sub(OVERLAP));
        Some(UNIX_EPOCH + coming_in.chain([after]).min()?)
    }

    /// Longer than any question goes back, so nothing is news twice.
    fn forget_old(&mut self) {
        let Some((newest, _)) = self.newest else { return };
        let from = u128::from(newest).saturating_sub(2 * FIRST_PERIOD.as_nanos());
        self.known.retain(|_, known| u128::from(known.start) >= from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1_000_000_000;

    fn summary(trace_id: &str, second: u64, spans: usize) -> Summary {
        Summary {
            trace_id: trace_id.into(),
            start: second * SECOND,
            spans,
        }
    }

    #[test]
    fn notices_new_and_growing_traces_only() {
        let mut feed = Feed::new();
        assert!(feed.period_start().is_none());
        assert!(feed.is_news(&summary("a", 1000, 5)));
        feed.remember(&summary("a", 1000, 5), true);
        assert!(!feed.is_news(&summary("a", 1000, 5)));
        assert!(feed.is_news(&summary("a", 1000, 9)));
    }

    #[test]
    fn keeps_the_period_short_but_waits_for_what_is_coming_in() {
        let start = |feed: &Feed| {
            feed.period_start()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let mut feed = Feed::new();
        feed.remember(&summary("slow", 1000, 5), false);
        feed.remember(&summary("quick", 1100, 5), true);
        assert_eq!(start(&feed), 970);
        feed.remember(&summary("slow", 1000, 9), true);
        assert_eq!(start(&feed), 1070);
        // Nothing came in for a while.
        feed.newest = feed
            .newest
            .map(|(start, found)| (start, found.checked_sub(OVERLAP).unwrap()));
        assert_eq!(start(&feed), 1101);
        feed.remember(&summary("later", 1200, 5), true);
        feed.forget_old();
        assert_eq!(feed.known.len(), 3);
        feed.remember(&summary("much later", 9000, 5), true);
        feed.forget_old();
        assert_eq!(feed.known.len(), 1);
    }

    #[test]
    fn a_trace_that_cannot_be_read_now_does_not_hold_up_the_others() {
        let summaries = "HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[{\"traceId\":\"a1\",\"spanCount\":1},{\"traceId\":\"b2\",\"spanCount\":1}]}";
        let trace = "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"resourceSpans\":[{\"scopeSpans\":[{\"spans\":[{\"traceId\":\"b2\"}]}]}]}}";
        let none = "HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[]}";
        let failed = "HTTP/1.1 500 Oops\r\n\r\n";
        let (jaeger, asked) = crate::jaeger::tests::server(vec![summaries, none, failed, trace]);
        let mut feed = Feed::new();
        feed.remember(&summary("0", 1, 1), true);
        let found = feed.poll(&jaeger).unwrap();
        assert_eq!(
            found.iter().map(|arrival| arrival.trace.id()).collect::<Vec<_>>(),
            ["b2"]
        );
        let asked = asked.join().unwrap();
        assert!(
            asked[2].contains("/a1 ") && asked[3].contains("/b2 "),
            "each is asked for once: {asked:?}"
        );
        assert!(feed.is_news(&summary("a1", 0, 1)), "and again the next time");
    }

    #[test]
    fn the_first_time_the_newest_request_is_asked_for_again() {
        let summaries = "HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[{\"traceId\":\"a1\",\"spanCount\":1}]}";
        let trace = "HTTP/1.1 200 OK\r\n\r\n{\"result\":{\"resourceSpans\":[{\"scopeSpans\":[{\"spans\":[{\"traceId\":\"a1\"}]}]}]}}";
        let (jaeger, asked) = crate::jaeger::tests::server(vec![summaries, "HTTP/1.1 500 Oops\r\n\r\n", trace]);
        assert_eq!(Feed::new().poll(&jaeger).unwrap().len(), 1);
        asked.join().unwrap();
    }
}
