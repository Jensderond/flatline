//! New requests of one project, found by asking Jaeger again and again for a short period.
//!
//! Jaeger copies every span of a trace for each question about it, also when only a summary is wanted. So there are two
//! ways to look. Mostly the summaries of a short period are asked, which also has what is still coming in. When that
//! would make Jaeger read more than [`limits::LARGEST`] spans, such as while a queue runs over the web, only the own
//! spans of the requests are asked, and those cost the same whatever else is in the traces.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::analysis::{Outline, SpanCount};
use crate::jaeger::{AHEAD, FAR_BACK, Jaeger, JaegerError, Summary};
use crate::limits;
use crate::trace::Trace;

/// Call [`Feed::poll`] every second or so.
#[derive(Default)]
pub struct Feed {
    known: HashMap<String, Known>,
    /// The start of the newest request, and when it was found.
    newest: Option<(u64, Instant)>,
    /// Found, but not read yet, newest first.
    unread: Vec<Found>,
    /// When Jaeger last needed too long for summaries.
    too_slow: Option<Instant>,
    /// Requests of which Jaeger needed too long for the summary, once.
    slow: HashSet<String>,
    /// When long requests were last asked for, and how long the answer took.
    long: Option<(Instant, Duration)>,
}

/// A trace that Jaeger has, in one of the two ways to look.
enum Found {
    Summary(Summary),
    /// Only the request's own span.
    Request(Trace),
}

impl Found {
    fn trace_id(&self) -> &str {
        match self {
            Self::Summary(summary) => &summary.trace_id,
            Self::Request(request) => request.id(),
        }
    }

    fn start(&self) -> u64 {
        match self {
            Self::Summary(summary) => summary.start,
            Self::Request(request) => request.period().0,
        }
    }
}

struct Known {
    start: u64,
    /// `None` while it isn't complete.
    end: Option<u64>,
    /// As many as it had when it was read, or listed as too large.
    spans: usize,
    too_large: bool,
    /// As many as it had last, and since when.
    seen: usize,
    changed: Instant,
}

/// What is new, or has more spans than before.
pub enum Arrival {
    Read(Trace),
    /// Not read, because it has too many spans.
    TooLarge(Outline),
}

impl Arrival {
    pub fn trace_id(&self) -> &str {
        match self {
            Self::Read(trace) => trace.id(),
            Self::TooLarge(outline) => &outline.trace_id,
        }
    }
}

impl Known {
    /// How many spans Jaeger reads for a summary of it. One that is too large for another reason, because it can't be
    /// counted or has very long texts, is too much as well.
    fn weight(&self) -> usize {
        if self.too_large {
            self.spans.max(limits::LARGEST + 1)
        } else {
            self.spans
        }
    }
}

/// Later questions start this long before the newest known request, because slow requests arrive after quick ones.
/// When nothing came in for as long, they start after it: Jaeger then has nothing to read.
const OVERLAP: Duration = Duration::from_secs(30);
const LIMIT: usize = 50;
/// Requests of about the overlap and longer are asked for apart. A little shorter, because they arrive late.
const LONG: Duration = Duration::from_secs(25);
/// For which they are looked up this far back.
const LONGEST: Duration = Duration::from_secs(3600);
/// Looking for them takes Jaeger more than this when it has very many spans. Then it is done less often: once in so many
/// times what it takes, but at least once in the time after it.
const QUICK: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 30 });
const LONG_REST: u32 = 20;
const LONG_AT_LEAST: Duration = Duration::from_secs(2);
/// A trace that isn't complete and doesn't change for this long never will be: the request broke off.
const GIVE_UP: Duration = Duration::from_secs(5);
/// One that is coming in is read again when it is complete, has twice as many spans, or doesn't change for this long.
const SETTLED: Duration = Duration::from_secs(1);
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
        let found = self.find(jaeger, now)?;
        let asked_again: HashSet<String> = found.iter().map(|found| found.trace_id().to_owned()).collect();
        self.unread.retain(|found| !asked_again.contains(found.trace_id()));
        for found in found {
            if self.is_news(&found) {
                self.unread.push(found);
            }
        }
        self.unread
            .sort_by(|a, b| (b.start(), a.trace_id()).cmp(&(a.start(), b.trace_id())));
        self.unread.dedup_by(|a, b| a.trace_id() == b.trace_id());

        let started = Instant::now();
        let mut arrivals = Vec::new();
        // The first time a page is looked for, because what is newest can be work in the background.
        let mut has_page = !is_first;
        while !self.unread.is_empty() && (arrivals.is_empty() || !has_page || started.elapsed() < time) {
            let found = self.unread.remove(0);
            // One that can't be read now is still news the next time. For one that isn't asked for again there is no
            // next time, and the first time an older request would then pass for the newest.
            let try_again = is_first || !asked_again.contains(found.trace_id());
            match self.read(jaeger, found, try_again) {
                Ok(Some(arrival)) => {
                    has_page |= match &arrival {
                        Arrival::Read(trace) => trace.request().page_load,
                        Arrival::TooLarge(outline) => {
                            let request = outline.request.as_ref();
                            request.is_some_and(|request| request.request().page_load)
                        }
                    };
                    arrivals.push(arrival);
                }
                // Jaeger went away: the others wait until it is back.
                Err(JaegerError::Unreachable(_)) if !is_first => break,
                // One that can't be read doesn't take the others along.
                _ => {}
            }
        }
        arrivals.reverse();
        self.forget_old(now);
        Ok(arrivals)
    }

    fn find(&mut self, jaeger: &Jaeger, now: SystemTime) -> Result<Vec<Found>, JaegerError> {
        let until = now + AHEAD;
        let period = self.period_start(now);
        let (from, limit) = period.map_or((now - FAR_BACK, limits::AT_START), |from| (from, LIMIT));
        let summaries = if self.is_too_much(from) {
            None
        } else {
            let summaries = match period {
                None => jaeger.latest(limit),
                Some(from) => jaeger.summaries(from, until, limit),
            };
            match summaries {
                Err(JaegerError::TooSlow) => {
                    self.too_slow = Some(Instant::now());
                    None
                }
                summaries => Some(summaries?),
            }
        };
        let mut found: Vec<Found> = match summaries {
            Some(summaries) => summaries.into_iter().map(Found::Summary).collect(),
            None => {
                let requests = jaeger.requests(from, until, limit, None)?;
                requests.into_iter().map(Found::Request).collect()
            }
        };
        // A request that ran longer than the overlap started before this period.
        let is_due = self
            .long
            .is_none_or(|(asked, took)| took < QUICK || asked.elapsed() >= (took * LONG_REST).min(LONG_AT_LEAST));
        if period.is_some() && is_due {
            let asked = Instant::now();
            let long = jaeger.requests(now - LONGEST, until, LIMIT, Some(LONG))?;
            self.long = Some((asked, asked.elapsed()));
            for request in long {
                if !found.iter().any(|found| found.trace_id() == request.id()) {
                    found.push(Found::Request(request));
                }
            }
        }
        Ok(found)
    }

    /// Whether summaries from this moment on make Jaeger read too much, as far as is known. After a while they are asked
    /// once more: a trace that is too large and still grows is then listed with its new size.
    fn is_too_much(&self, from: SystemTime) -> bool {
        let from = from.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let is_growing =
            |known: &Known| known.end.is_none() && known.too_large && known.changed.elapsed() < limits::COUNTED;
        let in_period = self
            .known
            .values()
            .filter(|known| known.end.is_some_and(|end| u128::from(end) >= from));
        self.too_slow.is_some_and(|slow| slow.elapsed() < limits::COUNTED)
            || self.known.values().any(is_growing)
            || in_period.map(Known::weight).sum::<usize>() > limits::LARGEST
    }

    fn is_news(&mut self, found: &Found) -> bool {
        match found {
            Found::Summary(summary) => self.has_grown(summary),
            // With its own span a request is complete. An earlier one is a better one: a page that asks its own site for
            // something has the span of that request first.
            Found::Request(request) => {
                let known = self.known.get(request.id());
                known.is_none_or(|known| known.end.is_none() || request.period().0 < known.start)
            }
        }
    }

    /// Whether it is time to read it, for the first time or again.
    fn has_grown(&mut self, summary: &Summary) -> bool {
        let Some(known) = self.known.get_mut(&summary.trace_id) else {
            return true;
        };
        if known.seen != summary.spans {
            (known.seen, known.changed) = (summary.spans, Instant::now());
        }
        known.spans != summary.spans
            && (summary.is_whole
                || summary.spans >= 2 * known.spans
                || summary.spans > limits::LARGEST
                || known.changed.elapsed() >= SETTLED)
    }

    /// `None` when Jaeger lost it.
    fn read(&mut self, jaeger: &Jaeger, found: Found, try_again: bool) -> Result<Option<Arrival>, JaegerError> {
        let (summary, request) = match found {
            Found::Summary(summary) => (summary, None),
            Found::Request(request) => {
                let (start, end) = request.period();
                let is_listed = self.known.get(request.id()).is_some_and(|known| known.too_large);
                let summary = match jaeger.summary(request.id(), start) {
                    Ok(Some(summary)) if is_listed || self.has_grown(&summary) => summary,
                    Ok(Some(_)) => return Ok(None),
                    Ok(None) => return Ok(None),
                    Err(JaegerError::TooSlow) => {
                        let known = self.known.get(request.id()).filter(|known| known.too_large);
                        let known = known.map(|known| known.spans).filter(|spans| *spans > 0);
                        // Jaeger can be busy with something else for once.
                        if !is_listed && self.slow.insert(request.id().to_owned()) {
                            return Err(JaegerError::TooSlow);
                        }
                        let outline = Outline {
                            trace_id: request.id().to_owned(),
                            start,
                            end,
                            spans: known.unwrap_or(0),
                            count: known.map_or(SpanCount::Unknown, |_| SpanCount::AtLeast),
                            request: Some(request),
                        };
                        return Ok(Some(self.list(outline)));
                    }
                    Err(error) => return Err(error),
                };
                (summary, Some(request))
            }
        };
        if summary.spans <= limits::LARGEST {
            let json = if try_again {
                jaeger.trace(&summary.trace_id)
            } else {
                jaeger.trace_now(&summary.trace_id)
            };
            match json {
                Ok(None) => return Ok(None),
                Ok(Some(json)) => {
                    let Ok(Ok(trace)) = std::panic::catch_unwind(|| Trace::from_json(&json)) else {
                        return Ok(None);
                    };
                    let end = trace.is_complete().then(|| trace.period().1);
                    self.remember(&summary.trace_id, summary.start, end, summary.spans, false);
                    return Ok(Some(Arrival::Read(trace)));
                }
                Err(JaegerError::TooLarge) => {}
                Err(error) => return Err(error),
            }
        }
        let request = match request {
            None if summary.is_whole => jaeger.request(&summary.trace_id, summary.start)?,
            request => request,
        };
        Ok(Some(self.list(Outline {
            trace_id: summary.trace_id,
            start: summary.start,
            end: summary.end,
            spans: summary.spans,
            count: match request {
                Some(_) => SpanCount::Exact,
                None => SpanCount::AtLeast,
            },
            request,
        })))
    }

    fn list(&mut self, outline: Outline) -> Arrival {
        let end = outline.request.is_some().then_some(outline.end);
        self.remember(&outline.trace_id, outline.start, end, outline.spans, true);
        Arrival::TooLarge(outline)
    }

    fn remember(&mut self, trace_id: &str, start: u64, end: Option<u64>, spans: usize, too_large: bool) {
        let now = Instant::now();
        if self.newest.is_none_or(|(newest, _)| newest < start) {
            self.newest = Some((start, now));
        }
        self.slow.remove(trace_id);
        let known = Known {
            start,
            end,
            spans,
            too_large,
            seen: spans,
            changed: now,
        };
        self.known.insert(trace_id.to_owned(), known);
    }

    /// By the clock of the traces, which can differ from the one of this Mac. One that was ahead for a while doesn't hide
    /// what comes after it.
    fn period_start(&self, now: SystemTime) -> Option<SystemTime> {
        let (newest, found) = self.newest?;
        let newest = Duration::from_nanos(newest);
        let after = if found.elapsed() < OVERLAP {
            newest.saturating_sub(OVERLAP)
        } else {
            // After the end of what is known, because a trace is read when any of its spans started in the period.
            let settled = self.known.values().filter(|known| known.changed.elapsed() >= OVERLAP);
            let ends = settled.filter_map(|known| Some(Duration::from_nanos(known.end? + 1)));
            ends.chain([newest + Duration::from_secs(1)]).max()?
        };
        // One that is too large isn't waited for with summaries.
        let coming_in = self
            .known
            .values()
            .filter(|known| known.end.is_none() && !known.too_large && known.changed.elapsed() < GIVE_UP);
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
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;

    const SECOND: u64 = 1_000_000_000;

    fn summary(trace_id: &str, second: u64, spans: usize) -> Summary {
        Summary {
            trace_id: trace_id.into(),
            start: second * SECOND,
            end: second * SECOND,
            spans,
            is_whole: false,
        }
    }

    fn remember(feed: &mut Feed, summary: &Summary, complete: bool) {
        let end = complete.then_some(summary.end);
        feed.remember(&summary.trace_id, summary.start, end, summary.spans, false);
    }

    #[test]
    fn notices_new_and_growing_traces_only() {
        let mut feed = Feed::new();
        assert!(feed.period_start(SystemTime::now()).is_none());
        assert!(feed.has_grown(&summary("a", 1000, 50)));
        remember(&mut feed, &summary("a", 1000, 50), false);
        assert!(!feed.has_grown(&summary("a", 1000, 50)));
        // A trace that comes in bit by bit isn't read for every bit.
        assert!(!feed.has_grown(&summary("a", 1000, 90)));
        assert!(feed.has_grown(&summary("a", 1000, 100)), "twice as many");
        let whole = Summary {
            is_whole: true,
            ..summary("a", 1000, 51)
        };
        assert!(feed.has_grown(&whole), "all of it is there");
        assert!(!feed.has_grown(&summary("a", 1000, 60)));
        let known = feed.known.get_mut("a").unwrap();
        known.changed = known.changed.checked_sub(SETTLED).unwrap();
        assert!(feed.has_grown(&summary("a", 1000, 60)), "nothing more comes in");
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
        remember(&mut feed, &summary("slow", 1000, 5), false);
        remember(&mut feed, &summary("quick", 1100, 5), true);
        assert_eq!(start(&feed), 970);
        remember(&mut feed, &summary("slow", 1000, 9), true);
        assert_eq!(start(&feed), 1070);
        // Nothing came in for a while.
        feed.newest = feed
            .newest
            .map(|(start, found)| (start, found.checked_sub(OVERLAP).unwrap()));
        assert_eq!(start(&feed), 1101);
        remember(&mut feed, &summary("later", 1200, 5), true);
        feed.forget_old(SystemTime::now());
        assert_eq!(feed.known.len(), 3);
        remember(&mut feed, &summary("much later", 9000, 5), true);
        feed.forget_old(SystemTime::now());
        assert_eq!(feed.known.len(), 1);
    }

    #[test]
    fn a_clock_that_was_ahead_hides_nothing_that_comes_after_it() {
        let now = SystemTime::now();
        let second = now.duration_since(UNIX_EPOCH).unwrap().as_secs();
        for idle in [Duration::ZERO, OVERLAP] {
            let mut feed = Feed::new();
            remember(&mut feed, &summary("ahead", second + 7200, 5), true);
            remember(&mut feed, &summary("recent", second - 60, 5), true);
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
        remember(&mut feed, &summary("0", 1, 1), true);
        let found = feed.poll(&jaeger).unwrap();
        assert_eq!(ids(&found), ["b2"]);
        let asked = asked.join().unwrap();
        assert!(
            asked[2].contains("/a1 ") && asked[3].contains("/b2 "),
            "each is asked for once: {asked:?}"
        );
        assert!(feed.has_grown(&summary("a1", 0, 1)), "and again the next time");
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
        arrivals.iter().map(Arrival::trace_id).collect()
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

    /// A trace that a made-up Jaeger has. Its spans start one after another, evenly from its start to its end.
    #[derive(Clone)]
    struct Made {
        id: &'static str,
        start: u64,
        end: u64,
        spans: usize,
        /// The path of the request, once its own span is there.
        path: Option<&'static str>,
    }

    #[derive(Default)]
    struct Store {
        traces: Vec<Made>,
        /// How many spans it had to copy for the answers.
        copied: usize,
        /// The traces that it sent in full.
        sent: Vec<String>,
        /// With more spans than this to copy for one answer, it takes too long.
        most: Option<usize>,
    }

    /// A Jaeger with the rules of 2.23: what matches is matched by one span, and what matches is copied in full.
    fn made_up() -> (Jaeger, Arc<Mutex<Store>>) {
        let store = Arc::new(Mutex::new(Store::default()));
        let behind = store.clone();
        let jaeger = crate::jaeger::tests::answering(move |path| behind.lock().unwrap().answer(path));
        (jaeger, store)
    }

    impl Store {
        fn answer(&mut self, path: &str) -> (u16, String) {
            if let Some(id) = path.strip_prefix("/api/v3/traces/") {
                let trace = self.traces.iter().find(|made| made.id == id).unwrap().clone();
                self.copied += trace.spans;
                self.sent.push(id.to_owned());
                let spans: Vec<Value> = (0..trace.spans).map(|i| trace.span(i)).collect();
                return (200, json!({ "result": spans_of(&spans) }).to_string());
            }
            let value = |name: &str| {
                let value = path
                    .split(['?', '&'])
                    .find_map(|part| part.strip_prefix(name)?.strip_prefix('='));
                value.map(str::to_owned)
            };
            let [from, to] =
                ["query.startTimeMin", "query.startTimeMax"].map(|name| nanoseconds(&value(name).unwrap()));
            if from >= to {
                return (
                    400,
                    "{\"error\":\"min start time must be before max start time\"}".to_owned(),
                );
            }
            let period = from..=to;
            if path.starts_with("/api/v3/spans?") {
                let long = if path.contains("duration") { 25 * SECOND } else { 0 };
                let is_wanted =
                    |made: &&Made| made.path.is_some() && period.contains(&made.start) && made.end - made.start >= long;
                let spans: Vec<Value> = self.traces.iter().filter(is_wanted).map(|made| made.span(0)).collect();
                self.copied += spans.len();
                return (200, json!({ "result": { "spans": spans_of(&spans) } }).to_string());
            }
            let own_only = path.contains("span.kind");
            let is_wanted = |made: &&Made| match own_only {
                true => made.path.is_some() && period.contains(&made.start),
                false => made.start <= to && made.end >= from,
            };
            let found: Vec<&Made> = self.traces.iter().filter(is_wanted).collect();
            let copied: usize = found.iter().map(|made| made.spans).sum();
            let found: Vec<Value> = found.iter().map(|made| made.summary()).collect();
            self.copied += copied;
            if self.most.is_some_and(|most| copied > most) {
                return (0, String::new());
            }
            (200, json!({ "summaries": found }).to_string())
        }
    }

    impl Made {
        fn span(&self, i: usize) -> Value {
            let start = self.start + (self.end - self.start) / self.spans as u64 * i as u64;
            let text = |key: &str, value: &str| json!({ "key": key, "value": { "stringValue": value } });
            match self.path {
                Some(path) if i == 0 => json!({
                    "traceId": self.id, "spanId": "0", "kind": 2, "name": format!("GET {path}"),
                    "startTimeUnixNano": start.to_string(), "endTimeUnixNano": self.end.to_string(),
                    "attributes": [text("http.request.method", "GET"), text("url.path", path), text("http.response.status_code", "200")],
                }),
                _ => json!({
                    "traceId": self.id, "spanId": i.to_string(), "parentSpanId": "0", "kind": 3, "name": "PDO::query",
                    "startTimeUnixNano": start.to_string(), "endTimeUnixNano": start.to_string(),
                    "attributes": [text("db.system.name", "mysql"), text("db.query.text", "select 1")],
                }),
            }
        }

        fn summary(&self) -> Value {
            let name = self.path.map(|path| format!("GET {path}"));
            json!({
                "traceId": self.id, "spanCount": self.spans, "rootOperationName": name.unwrap_or_default(),
                "minStartTimeUnixNano": self.start.to_string(), "maxEndTimeUnixNano": self.end.to_string(),
                "orphanSpanCount": if self.path.is_none() { self.spans } else { 0 },
            })
        }
    }

    fn spans_of(spans: &[Value]) -> Value {
        json!({ "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] })
    }

    /// Of `2026-12-28T10:25:43.998283000Z`, as it is in an address.
    fn nanoseconds(time: &str) -> u64 {
        let time = time.replace("%3A", ":");
        let numbers: Vec<u64> = time
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect();
        let [year, month, day, hour, minute, second] = numbers[..6] else {
            panic!("{time}")
        };
        let (y, m) = if month > 2 {
            (year, month - 3)
        } else {
            (year - 1, month + 9)
        };
        let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
        ((days * 24 + hour) * 60 + minute) * 60 * SECOND + second * SECOND + numbers.get(6).copied().unwrap_or(0)
    }

    fn seconds_ago(seconds: u64) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64 - seconds * SECOND
    }

    fn page(id: &'static str, start: u64) -> Made {
        Made {
            id,
            start,
            end: start + SECOND / 5,
            spans: 300,
            path: Some("/yarn"),
        }
    }

    fn outline<'a>(arrivals: &'a [Arrival], id: &str) -> Option<&'a Outline> {
        arrivals.iter().find_map(|arrival| match arrival {
            Arrival::TooLarge(outline) if outline.trace_id == id => Some(outline),
            _ => None,
        })
    }

    #[test]
    fn a_queue_run_of_650_000_spans_costs_jaeger_little_and_holds_up_no_page() {
        const PAGES: [&str; 7] = ["a1", "a2", "a3", "a4", "a5", "a6", "a7"];
        let (jaeger, store) = made_up();
        let start = seconds_ago(400);
        let mut feed = Feed::new();
        let mut listed = Vec::new();
        for (i, spans) in [512, 9_000, 30_000, 70_000, 250_000, 450_000, 650_001]
            .into_iter()
            .enumerate()
        {
            let end = start + (i as u64 + 1) * 40 * SECOND;
            let mut now = store.lock().unwrap();
            now.traces.retain(|made| made.id != "ff");
            now.traces.push(page(PAGES[i], end - SECOND));
            let path = (spans == 650_001).then_some("/actions/queue/run");
            now.traces.push(Made {
                id: "ff",
                start,
                end,
                spans,
                path,
            });
            drop(now);
            let arrivals = feed.poll_for(Duration::from_secs(60), &jaeger).unwrap();
            assert!(
                ids(&arrivals).contains(&PAGES[i]),
                "with {spans} spans: {:?}",
                ids(&arrivals)
            );
            listed.extend(outline(&arrivals, "ff").map(|outline| (outline.spans, outline.count)));
            if let Some(request) = outline(&arrivals, "ff").and_then(|outline| outline.request.as_ref()) {
                assert_eq!(request.request().path, "/actions/queue/run");
            }
        }
        assert_eq!(listed, [(70_000, SpanCount::AtLeast), (650_001, SpanCount::Exact)]);

        let mut now = store.lock().unwrap();
        // Three times while it was small, and not again after that.
        assert_eq!(now.sent.iter().filter(|id| *id == "ff").count(), 3, "{:?}", now.sent);
        // It was counted once, at its end.
        assert!(now.copied < 650_001 + 250_000, "{}", now.copied);
        now.copied = 0;
        drop(now);
        for _ in 0..20 {
            assert!(feed.poll(&jaeger).unwrap().is_empty());
        }
        // Later its period is over, and then summaries show again what is coming in.
        for known in feed.known.values_mut() {
            known.changed = known.changed.checked_sub(OVERLAP).unwrap();
        }
        feed.newest = feed
            .newest
            .map(|(start, found)| (start, found.checked_sub(OVERLAP).unwrap()));
        let half = Made {
            path: None,
            ..page("b1", seconds_ago(2))
        };
        store.lock().unwrap().traces.push(half);
        assert_eq!(ids(&feed.poll(&jaeger).unwrap()), ["b1"]);
        let copied = store.lock().unwrap().copied;
        assert!(copied < 2_000, "{copied}");
    }

    #[test]
    fn a_trace_that_is_too_large_already_is_counted_and_not_read() {
        let (jaeger, store) = made_up();
        let start = seconds_ago(600);
        let queue = Made {
            id: "ff",
            start,
            end: start + 200 * SECOND,
            spans: 650_001,
            path: Some("/actions/queue/run"),
        };
        store.lock().unwrap().traces = vec![queue, page("a1", start - SECOND)];
        let mut feed = Feed::new();
        let arrivals = feed.poll_for(Duration::from_secs(60), &jaeger).unwrap();
        assert_eq!(ids(&arrivals), ["a1", "ff"]);
        let queue = outline(&arrivals, "ff").unwrap();
        assert_eq!((queue.spans, queue.count), (650_001, SpanCount::Exact));
        assert!(queue.request.is_some());
        store.lock().unwrap().copied = 0;
        for _ in 0..5 {
            assert!(feed.poll(&jaeger).unwrap().is_empty());
        }
        let store = store.lock().unwrap();
        assert!(store.copied < 100, "{}", store.copied);
        assert_eq!(store.sent, ["a1"]);
    }

    #[test]
    fn a_trace_that_jaeger_cannot_even_count_hides_no_page() {
        let (jaeger, store) = made_up();
        let start = seconds_ago(600);
        let queue = Made {
            id: "ff",
            start,
            end: start + 200 * SECOND,
            spans: 9_000_000,
            path: Some("/actions/queue/run"),
        };
        {
            let mut store = store.lock().unwrap();
            store.traces = vec![queue, page("a1", start - SECOND)];
            store.most = Some(1_000_000);
        }
        let mut feed = Feed::new();
        assert_eq!(ids(&feed.poll_for(Duration::from_secs(60), &jaeger).unwrap()), ["a1"]);
        // It could have been something else that kept Jaeger busy.
        let arrivals = feed.poll(&jaeger).unwrap();
        assert_eq!(outline(&arrivals, "ff").unwrap().count, SpanCount::Unknown);
        store.lock().unwrap().copied = 0;
        assert!(feed.poll(&jaeger).unwrap().is_empty());
        assert!(store.lock().unwrap().copied < 100);
    }

    #[test]
    fn pages_with_many_spans_together_are_not_read_again_and_again() {
        let (jaeger, store) = made_up();
        let start = seconds_ago(20);
        let large = |id, i| Made {
            spans: 20_000,
            ..page(id, start + i * SECOND)
        };
        store.lock().unwrap().traces = vec![large("a1", 1), large("a2", 2), large("a3", 3)];
        let mut feed = Feed::new();
        let arrivals = feed.poll_for(Duration::from_secs(60), &jaeger).unwrap();
        assert_eq!(ids(&arrivals), ["a1", "a2", "a3"]);
        store.lock().unwrap().copied = 0;
        store.lock().unwrap().traces.push(page("a4", start + 4 * SECOND));
        assert_eq!(ids(&feed.poll(&jaeger).unwrap()), ["a4"]);
        assert!(store.lock().unwrap().copied < 1_000);
    }
}
