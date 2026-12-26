//! New requests of one project, found by asking Jaeger again and again for a short period.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::jaeger::{AHEAD, Jaeger, JaegerError, Summary};
use crate::limits;
use crate::trace::Trace;

/// Call [`Feed::poll`] every second or so.
#[derive(Default)]
pub struct Feed {
    known: HashMap<String, Known>,
    /// The start of the newest request, and when it was found.
    newest: Option<(u64, Instant)>,
    /// Found, but not read yet, newest first.
    unread: Vec<Summary>,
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

/// Later questions start this long before the newest known request, because slow requests arrive after quick ones.
/// When nothing came in for as long, they start after it: Jaeger then has nothing to read.
const OVERLAP: Duration = Duration::from_secs(30);
const LIMIT: usize = 50;
/// Requests of about the overlap and longer are asked for apart. A little shorter, because they arrive late.
const LONG: Duration = Duration::from_secs(25);
/// For which they are looked up this far back.
const LONGEST: Duration = Duration::from_secs(3600);
/// A trace that isn't complete and doesn't change for this long never will be: the request broke off.
const GIVE_UP: Duration = Duration::from_secs(5);
/// Reading stops after this long, and goes on the next time. Twenty large traces can take seconds, and a page that is
/// loaded in the meantime would have to wait for all of them.
const READING: Duration = Duration::from_millis(300);

impl Feed {
    pub fn new() -> Self {
        Self::default()
    }

    /// What is new since the last time, oldest first. When there is much, the newest come now and the others the next
    /// times.
    pub fn poll(&mut self, jaeger: &Jaeger) -> Result<Vec<Arrival>, JaegerError> {
        self.poll_for(READING, jaeger)
    }

    fn poll_for(&mut self, time: Duration, jaeger: &Jaeger) -> Result<Vec<Arrival>, JaegerError> {
        let now = SystemTime::now();
        let is_first = self.newest.is_none();
        let summaries = match self.period_start(now) {
            None => jaeger.latest(limits::AT_START)?,
            Some(from) => {
                let until = now + AHEAD;
                let mut found = jaeger.summaries(from, until, LIMIT, None)?;
                // A request that ran longer than the overlap started before this period.
                found.extend(jaeger.summaries(now - LONGEST, until, LIMIT, Some(LONG))?);
                found
            }
        };
        let asked_again: HashSet<String> = summaries.iter().map(|summary| summary.trace_id.clone()).collect();
        self.unread.retain(|summary| !asked_again.contains(&summary.trace_id));
        let news = summaries.into_iter().filter(|summary| self.is_news(summary));
        self.unread.extend(news.collect::<Vec<_>>());
        self.unread
            .sort_by(|a, b| (b.start, &a.trace_id).cmp(&(a.start, &b.trace_id)));
        self.unread.dedup_by(|a, b| a.trace_id == b.trace_id);

        let started = Instant::now();
        let mut arrivals = Vec::new();
        // The first time a page is looked for, because what is newest can be work in the background.
        let mut has_page = !is_first;
        while !self.unread.is_empty() && (arrivals.is_empty() || !has_page || started.elapsed() < time) {
            let summary = self.unread.remove(0);
            // One that can't be read now is still news the next time. For one that isn't asked for again there is no
            // next time, and the first time an older request would then pass for the newest.
            let json = if is_first || !asked_again.contains(&summary.trace_id) {
                jaeger.trace(&summary.trace_id)
            } else {
                jaeger.trace_now(&summary.trace_id)
            };
            let json = match json {
                Ok(Some(json)) => json,
                // Jaeger went away: the others wait until it is back.
                Err(JaegerError::Unreachable(_)) if !is_first => break,
                _ => continue,
            };
            // One that can't be read doesn't take the others along.
            let Ok(Ok(trace)) = std::panic::catch_unwind(|| Trace::from_json(&json)) else {
                continue;
            };
            self.remember(&summary, trace.is_complete());
            has_page |= trace.request().page_load;
            arrivals.push(Arrival { trace, json });
        }
        arrivals.reverse();
        self.forget_old(now);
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

    /// By the clock of the traces, which can differ from the one of this Mac. One that was ahead for a while doesn't hide
    /// what comes after it.
    fn period_start(&self, now: SystemTime) -> Option<SystemTime> {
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
        let start = UNIX_EPOCH + coming_in.chain([after]).min()?;
        Some(start.min(now - OVERLAP))
    }

    /// Longer than any question goes back, so nothing is news twice.
    fn forget_old(&mut self, now: SystemTime) {
        let Some((newest, _)) = self.newest else { return };
        let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let from = now.min(newest.into()).saturating_sub(2 * LONGEST.as_nanos());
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
            is_web: true,
        }
    }

    #[test]
    fn notices_new_and_growing_traces_only() {
        let mut feed = Feed::new();
        assert!(feed.period_start(SystemTime::now()).is_none());
        assert!(feed.is_news(&summary("a", 1000, 5)));
        feed.remember(&summary("a", 1000, 5), true);
        assert!(!feed.is_news(&summary("a", 1000, 5)));
        assert!(feed.is_news(&summary("a", 1000, 9)));
    }

    #[test]
    fn keeps_the_period_short_but_waits_for_what_is_coming_in() {
        let start = |feed: &Feed| {
            feed.period_start(SystemTime::now())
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
        feed.forget_old(SystemTime::now());
        assert_eq!(feed.known.len(), 3);
        feed.remember(&summary("much later", 9000, 5), true);
        feed.forget_old(SystemTime::now());
        assert_eq!(feed.known.len(), 1);
    }

    #[test]
    fn a_clock_that_was_ahead_hides_nothing_that_comes_after_it() {
        let now = SystemTime::now();
        let second = now.duration_since(UNIX_EPOCH).unwrap().as_secs();
        for idle in [Duration::ZERO, OVERLAP] {
            let mut feed = Feed::new();
            feed.remember(&summary("ahead", second + 7200, 5), true);
            feed.remember(&summary("recent", second - 60, 5), true);
            feed.newest = feed
                .newest
                .map(|(start, found)| (start, found.checked_sub(idle).unwrap()));
            assert_eq!(feed.period_start(now), Some(now - OVERLAP));
            feed.forget_old(now);
            assert_eq!(feed.known.len(), 2, "or it would be news again");
        }
    }

    #[test]
    fn the_first_question_goes_far_back_and_asks_for_few() {
        let (jaeger, asked) = crate::jaeger::tests::server(vec!["HTTP/1.1 200 OK\r\n\r\n{\"summaries\":[]}"]);
        assert!(Feed::new().poll(&jaeger).unwrap().is_empty());
        let asked = asked.join().unwrap().remove(0);
        let year = |name: &str| asked.split_once(name).unwrap().1.get(1..11).unwrap().to_owned();
        assert!(asked.contains("&query.searchDepth=20 "), "{asked}");
        let (from, to) = (year("startTimeMin"), year("startTimeMax"));
        assert!(from < to && from[..7] != to[..7], "a month or so: {asked}");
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

    /// Jaeger's answer with these traces: the ID, which is also the second it started, and the path.
    fn answers(traces: &[(&str, &str)]) -> (&'static str, HashMap<String, &'static str>) {
        let found = traces.iter().map(|(id, _)| {
            format!("{{\"traceId\":\"{id}\",\"spanCount\":1,\"minStartTimeUnixNano\":\"{id}000000000\"}}")
        });
        let found = found.collect::<Vec<_>>().join(",");
        let ok = |body: String| -> &'static str { format!("HTTP/1.1 200 OK\r\n\r\n{body}").leak() };
        let trace = |(id, path): &(&str, &str)| {
            let attribute =
                |key: &str, value: &str| format!("{{\"key\":\"{key}\",\"value\":{{\"stringValue\":\"{value}\"}}}}");
            let attributes = [
                attribute("http.request.method", "GET"),
                attribute("url.path", path),
                attribute("http.response.status_code", "200"),
            ];
            let span = format!(
                "{{\"traceId\":\"{id}\",\"spanId\":\"1\",\"startTimeUnixNano\":\"{id}000000000\",\"attributes\":[{}]}}",
                attributes.join(",")
            );
            let body = format!("{{\"result\":{{\"resourceSpans\":[{{\"scopeSpans\":[{{\"spans\":[{span}]}}]}}]}}}}");
            ((*id).to_owned(), ok(body))
        };
        (
            ok(format!("{{\"summaries\":[{found}]}}")),
            traces.iter().map(trace).collect(),
        )
    }

    fn ids(arrivals: &[Arrival]) -> Vec<&str> {
        arrivals.iter().map(|arrival| arrival.trace.id()).collect()
    }

    #[test]
    fn a_new_request_does_not_wait_until_many_others_are_read() {
        let (many, traces) = answers(&[("40", "/api/prices"), ("30", "/cart"), ("20", "/"), ("10", "/")]);
        let (new, page) = answers(&[("50", "/new")]);
        let (none, _) = answers(&[]);
        let (jaeger, asked) = crate::jaeger::tests::server(vec![
            many,
            traces["40"],
            traces["30"], // up to the newest page
            new,
            none,
            page["50"], // the new one first
            none,
            none,
            traces["20"],
            none,
            none,
            traces["10"],
            none,
            none,
        ]);
        let mut feed = Feed::new();
        let mut poll = || {
            let arrivals = feed.poll_for(Duration::ZERO, &jaeger).unwrap();
            ids(&arrivals).join(" ")
        };
        assert_eq!(
            [poll(), poll(), poll(), poll(), poll()],
            ["30 40", "50", "20", "10", ""]
        );
        asked.join().unwrap();
    }

    #[test]
    fn what_was_not_read_yet_waits_until_jaeger_is_back() {
        let (many, traces) = answers(&[("30", "/"), ("20", "/"), ("10", "/")]);
        let (none, _) = answers(&[]);
        let gone = "HTTP/1.1 404 No\r\n\r\n404 page not found";
        let (jaeger, asked) =
            crate::jaeger::tests::server(vec![many, traces["30"], none, none, gone, none, none, traces["10"]]);
        let mut feed = Feed::new();
        assert_eq!(ids(&feed.poll_for(Duration::ZERO, &jaeger).unwrap()), ["30"]);
        assert!(feed.poll(&jaeger).unwrap().is_empty());
        assert_eq!(ids(&feed.poll(&jaeger).unwrap()), ["10"]);
        asked.join().unwrap();
    }
}
