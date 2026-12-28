//! The trace: its rows, their bars under the heartbeat, and the way through them.

use std::sync::Arc;

use flatline_core::{Analysis, Finding, Framework, Kind, Site, Trace, texts};
use rune::Key;
use serde_json::{Value, json};

use super::{ACCENT, DIM, LARGE, NOW, SECOND, SMALL, Window, data, near, recorder, same_page};

/// So high that all rows of the made-up requests are on screen.
const HIGH: (f32, f32) = (1440.0, 3000.0);
const SELECTED: u32 = 0x4d0e17;
const RED: u32 = 0xc30f23;

impl Window {
    /// The keys of the rows on screen, from top to bottom.
    pub(super) fn rows(&self) -> Vec<String> {
        let [_, top, _, height] = self.rect("trace");
        let elements = self.app.elements().into_iter();
        let rows = elements.filter(|element| {
            let is_row = element.key.as_ref().is_some_and(|key| key.starts_with("row-"));
            is_row && element.rect[1] >= top - 1.0 && element.rect[1] < top + height
        });
        let mut rows: Vec<_> = rows.map(|row| (row.rect[1], row.key.unwrap())).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, key)| key).collect()
    }

    /// The words in the selected row.
    pub(super) fn row(&self) -> String {
        let keys = self.rows();
        let on = |key: &&String| !self.boxes_in(key, SELECTED).is_empty();
        let selected = keys.iter().find(on).expect("a row is selected and in sight");
        self.words(selected)
    }

    fn words(&self, key: &str) -> String {
        let mut elements: Vec<_> = self.inside(key).filter(|element| element.text.is_some()).collect();
        elements.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        let words: Vec<String> = elements.into_iter().filter_map(|element| element.text).collect();
        words.join(" ")
    }

    pub(super) fn row_with(&self, words: &str) -> String {
        let keys = self.rows();
        let found = keys.iter().find(|key| self.words(key).contains(words));
        found
            .unwrap_or_else(|| panic!("{words} in {:?}", self.all_rows()))
            .clone()
    }

    pub(super) fn all_rows(&self) -> Vec<String> {
        self.rows().iter().map(|key| self.words(key)).collect()
    }

    pub(super) fn is_marked(&self, key: &str) -> bool {
        self.boxes_in(key, ACCENT).iter().any(|area| area[2] == 3.0)
    }

    /// Shows a finding in the trace.
    pub(super) fn show(&mut self, id: &str) {
        self.click("Findings");
        self.click(id);
        self.press(Key::Enter);
    }

    /// Where a bar of this row starts and ends, in points of the chart.
    pub(super) fn bars(&mut self, key: &str, ink: u32) -> Option<[f32; 2]> {
        let pixels = self.app.capture_subtree_pixels(key).expect("it can be painted");
        let (width, rgba) = (pixels.size().0 as usize, pixels.rgba());
        let line = &rgba[26 * width * 4..][..width * 4];
        let chart = width - self.rect("beat")[2] as usize * 2;
        let inked = |p: &[u8]| near(u32::from_be_bytes([0, p[0], p[1], p[2]]), ink);
        let inked: Vec<usize> = (chart..width).filter(|x| inked(&line[x * 4..][..4])).collect();
        let place = |x: usize| (x - chart) as f32 / 2.0;
        Some([place(*inked.first()?), place(*inked.last()?) + 0.5])
    }

    fn hover(&mut self, x: f32, y: f32) {
        self.app.pointer_move(x, y);
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    pub(super) fn analysis(&self) -> Arc<Analysis> {
        self.app.state.analysis().expect("a request is open").clone()
    }

    fn with(analysis: Analysis, size: (f32, f32)) -> Self {
        let mut window = Self::open(size);
        window.arrives(analysis);
        window.wait(1.2);
        window
    }
}

/// `1.30 s` in milliseconds, and how much it can be beside the truth.
fn read(time: &str) -> (f64, f64) {
    if time == "<0.1 ms" {
        return (0.025, 0.025);
    }
    let (value, unit) = time.split_once(' ').expect("a time");
    let value: f64 = value.parse().expect("a number");
    match unit {
        "s" => (value * 1000.0, 5.0),
        _ if time.contains('.') => (value, 0.05),
        _ => (value, 0.5),
    }
}

fn is_grouped(analysis: &Analysis, finding: &Finding) -> bool {
    let mut grouped = analysis.groups.iter().flat_map(|group| &group.findings);
    grouped.any(|i| analysis.findings[*i].id == finding.id)
}

#[test]
fn the_rows_of_a_finding_are_marked_and_add_up_to_its_figures() {
    let mut window = Window::open(HIGH);
    for request in 0..7 {
        window.click(&window.trace_id(request));
        for finding in &window.analysis().findings {
            window.show(&finding.id);
            adds_up(&window, finding);
        }
    }
}

/// The finding is shown in the trace: its rows have to be marked, with its count and its time in them.
fn adds_up(window: &Window, finding: &Finding) {
    let analysis = window.analysis();
    let marked: Vec<String> = window.rows().into_iter().filter(|key| window.is_marked(key)).collect();
    let about = format!("{:?} of {}", finding.kind, analysis.request.path);
    assert!(!marked.is_empty(), "{about}");
    assert!(marked.iter().any(|key| window.words(key) == window.row()), "{about}");

    let is_files = finding.kind == Kind::ManyFileLookups;
    let (count, cost) = if is_files && is_grouped(&analysis, finding) {
        (finding.count_in_place, finding.cost_in_place_ms)
    } else {
        (finding.count, finding.cost_ms)
    };
    let head = window.words_in("trace-head").join(" ");
    assert!(head.contains(finding.kind.label()), "{about}: {head}");
    assert_eq!(
        head.contains(&format!(", {}×", texts::count(count))),
        count > 1,
        "{about}: {head}"
    );
    if finding.kind == Kind::Error {
        return;
    }
    assert!(head.contains(&texts::time(cost)), "{about}: {head}");

    let is_template = matches!(finding.kind, Kind::SlowTemplate | Kind::TemplateRenderedOften);
    let (mut counts, mut sum, mut slack) = (0, 0.0, 0.0);
    for key in &marked {
        let words = window.words(key);
        let words: Vec<&str> = words.split(' ').collect();
        let figure = if is_files {
            words
                .iter()
                .find(|word| word.bytes().all(|b| b.is_ascii_digit() || b == b','))
        } else {
            words.iter().find(|word| word.ends_with('×'))
        };
        let figure = figure.map_or("1".into(), |figure| figure.replace(['×', ','], ""));
        counts += figure.parse::<usize>().unwrap();
        let [.., all, all_unit, own, own_unit] = words.as_slice() else {
            panic!("{words:?}")
        };
        let (value, unit) = if is_template { (own, own_unit) } else { (all, all_unit) };
        let (ms, beside) = read(&format!("{value} {unit}"));
        sum += ms;
        slack += beside;
    }
    assert_eq!(counts, count, "{about}");
    assert!((sum - cost).abs() <= slack + 0.01, "{about}: {sum} for {cost}");
}

#[test]
fn every_bar_stands_under_the_time_of_the_heartbeat() {
    for size in [LARGE, (1200.0, 780.0), SMALL] {
        let mut window = Window::open(size);
        window.click(&window.id_of(Kind::SlowQuery));
        window.click("to-trace");
        window.hover(-5.0, -5.0);
        let analysis = window.analysis();
        let query = analysis
            .findings
            .iter()
            .find(|finding| finding.kind == Kind::SlowQuery)
            .unwrap();
        let [x, _, width, _] = window.rect("beat");
        let [from, to] = [query.ranges[0].start_ms, query.ranges[0].end_ms]
            .map(|ms| (ms / analysis.totals.duration_ms) as f32 * width);
        let row = window.row_with("elements, elements_sites, entries");
        let [start, end] = window.bars(&row, ACCENT).expect("a bar");
        assert!(
            (start - from).abs() <= 1.0 && (end - to).abs() <= 1.0,
            "{size:?}: {start} {from}, {end} {to}"
        );
        let [left, _, wide, _] = window.rect(&row);
        assert!(
            (left + wide - x - width).abs() < 0.5,
            "the row is as wide as the window"
        );
        // The others stand back.
        let base = window.row_with("base.twig");
        assert!(window.bars(&base, DIM).is_some() && window.bars(&base, ACCENT).is_none());
    }
}

#[test]
fn a_repeat_unfolds_into_its_runs() {
    let mut window = Window::open(HIGH);
    window.press(Key::Enter);
    let before = window.rows().len();
    assert!(window.row().contains("22× elements, relations"), "{}", window.row());
    window.press(Key::Right);
    assert_eq!(window.rows().len(), before + 22);
    window.press(Key::Right);
    assert!(window.row().contains("1. elements, relations"), "{}", window.row());
    window.press(Key::Left);
    window.press(Key::Left);
    assert_eq!(window.rows().len(), before);
    // From there to the template that it is in, and that one folds as well.
    window.press(Key::Left);
    assert!(window.row().contains("22× exhibition-card.twig"));
    window.press(Key::Enter);
    assert_eq!(window.rows().len(), before - 6, "{:?}", window.all_rows());
    window.press(Key::Enter);
    let renders = window.row_with("22 renders, one by one");
    window.click(&renders);
    window.click("fold");
    assert_eq!(window.rows().len(), before + 22);
}

#[test]
fn up_and_down_keep_the_selected_row_in_sight() {
    let mut window = Window::open(SMALL);
    window.press(Key::Enter);
    let [_, top, _, height] = window.rect("trace");
    let in_sight = |window: &Window| {
        let keys = window.rows();
        let on = keys.iter().find(|key| !window.boxes_in(key, SELECTED).is_empty());
        let [_, y, _, high] = window.rect(on.expect("a row is selected"));
        assert!(y >= top - 0.5 && y + high <= top + height + 0.5, "{y}");
    };
    in_sight(&window);
    for key in [Key::Down, Key::Up] {
        for _ in 0..40 {
            window.press(key.clone());
            in_sight(&window);
        }
    }
    assert!(window.row().contains("GET /exhibitions"));
    window.press(Key::Left);
    window.press(Key::Down);
    assert!(
        window.app.find("side").is_some(),
        "left of the first row are the requests"
    );
}

#[test]
fn escape_goes_back_to_the_finding() {
    let mut window = Window::open(SMALL);
    for _ in 0..4 {
        window.press(Key::Down);
    }
    let kind = window.kind();
    window.press(Key::Enter);
    assert!(window.app.find("trace").is_some() && window.app.find("back").is_some());
    window.press(Key::Down);
    window.press(Key::Escape);
    assert!(window.app.find("trace").is_none());
    assert_eq!(window.kind(), kind);
    let id = window.id_of(kind);
    let [_, y, _, height] = window.rect(&id);
    assert!(y + height <= SMALL.1, "it is in sight");
    window.press(Key::Enter);
    window.click("back");
    assert_eq!(window.kind(), kind);

    // Also when a new load has another finding on top.
    let mut window = Window::open(LARGE);
    let first = window.kind();
    window.press(Key::Enter);
    let mut slower = same_page(5);
    let query = slower
        .findings
        .iter_mut()
        .find(|finding| finding.kind == Kind::SlowQuery);
    query.unwrap().cost_ms = 1500.0;
    window.arrives(slower);
    window.press(Key::Escape);
    assert_eq!(window.kind(), first);
}

#[test]
fn a_new_load_of_the_page_keeps_the_finding_the_row_and_what_is_unfolded() {
    let mut window = Window::open(HIGH);
    window.press(Key::Enter);
    window.press(Key::Right);
    for _ in 0..3 {
        window.press(Key::Down);
    }
    assert!(window.row().contains("3. elements, relations"));
    window.arrives(same_page(5));
    window.wait(1.2);
    assert!(window.row().contains("3. elements, relations"), "{}", window.row());
    assert!(window.words_in("trace-head").join(" ").contains("N+1 query"));

    // Another request has nothing to do with it, selected or new.
    let starts_anew = |window: &Window| {
        assert!(window.words_in("trace-head").contains(&"What ran".to_owned()));
        assert!(!window.shows("Back to the finding"));
    };
    window.click(&window.trace_id(3));
    starts_anew(&window);
    window.click("Findings");
    window.click(&window.trace_id(0));
    window.press(Key::Right);
    window.press(Key::Enter);
    assert!(window.shows("Back to the finding"));
    let mut other = same_page(9);
    other.request.path = "/other".into();
    window.arrives(other);
    assert!(window.shows("Back to the finding"), "someone reads this trace");
    window.types("n");
    window.wait(1.2);
    starts_anew(&window);
}

#[test]
fn a_row_and_its_part_of_the_heartbeat_belong_together() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    let width = window.rect("beat")[2];
    let timeline = window.row_with("timeline.twig");
    let [x, y, _, _] = window.rect(&timeline);
    window.hover(x + 60.0, y + 13.0);
    let line = window.beat_at(39.25);
    let over: Vec<usize> = (0..line.len()).filter(|x| line[*x] == SECOND).collect();
    let [from, to] = window.bars(&timeline, DIM).unwrap();
    // Brackets of other causes stand there too, but have only their ends at this height.
    assert!(
        over.len() as f32 > to - from - 6.0 && over.contains(&(from as usize + 20)),
        "{over:?}"
    );

    // The other way around: from a moment to its row, which gets the colour of a row under the pointer.
    let [beat_x, beat_y, _, _] = window.rect("beat");
    let at = beat_x + from + 20.0;
    window.hover(at, beat_y + 100.0);
    assert_eq!(window.boxes_in(&timeline, 0x1a080b).len(), 1);
    let hair = window.rect("beat-hair");
    assert!(
        hair[1] + hair[3] >= window.rect("inspector")[1] - 1.0,
        "through all rows"
    );
    window.app.pointer_down(at, beat_y + 100.0);
    window.app.pointer_up(at, beat_y + 100.0);
    window.app.frame(0.02);
    window.app.frame(0.02);
    assert!(window.row().contains("timeline.twig"), "{}", window.row());
    let named = window.words_in("beat");
    assert!(named.iter().any(|words| words.contains("timeline.twig")), "{named:?}");

    // Over the rows the hair is there without the words.
    window.hover(beat_x + width / 2.0, y + 13.0);
    assert!(window.app.find("beat-hair").is_some() && window.app.find("beat-tip").is_none());
}

#[test]
fn nothing_measured_is_a_row_of_dots() {
    let mut window = Window::open(LARGE);
    window.click(&window.trace_id(3));
    let gap = window.id_of(Kind::UnexplainedPhpTime);
    window.show(&gap);
    assert!(window.row().contains("nothing measured 164 ms"), "{}", window.row());
    assert!(window.shows("Nothing was measured here"));
    let row = window.row_with("nothing measured");
    let analysis = window.analysis();
    let width = window.rect("beat")[2];
    let place = |ms: f64| (ms / analysis.totals.duration_ms) as f32 * width;
    let gap = analysis.heartbeat.gaps[0];
    let [from, to] = window.bars(&row, SECOND).expect("dots");
    assert!((from - place(gap.start_ms)).abs() < 3.0 && (to - place(gap.end_ms)).abs() < 6.0);
    // What is right before it isn't marked in the heartbeat.
    let line = window.beat_at(239.0 - 24.0 - (239.0 - 24.0 - 44.0_f32) * 0.13);
    let before = &line[place(gap.start_ms) as usize - 100..place(gap.start_ms) as usize - 4];
    assert!(before.iter().any(|colour| near(*colour, DIM)) && !before.contains(&ACCENT));
}

#[test]
fn tells_all_about_the_selected_row() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    let about = |window: &Window| window.words_in("inspector").join(" ");
    assert!(
        about(&window).contains("SELECT … (9 columns) FROM"),
        "{}",
        about(&window)
    );
    assert!(about(&window).contains("starts at 706 ms") && about(&window).contains("5.8 ms each"));
    window.types("e");
    assert!(about(&window).contains("`elements`.`canonicalId`") && window.row().contains("22×"));
    window.click("whole-text");
    assert!(!about(&window).contains("canonicalId"));
    window.click("copy-sql");
    assert!(
        window
            .copied()
            .unwrap()
            .starts_with("SELECT `elements`.`id`, `elements`.`canonicalId`")
    );
    assert!(window.shows("Copied the SQL"));

    let failed = window.row_with("Failed GET localhost");
    window.click(&failed);
    assert!(about(&window).contains("Connection refused: GET http://localhost:5173/@vite/client"));
    assert!(window.boxes_in(&failed, RED).is_empty(), "only in development");
    window.click(&window.trace_id(4));
    window.show(&window.id_of(Kind::Error));
    assert!(about(&window).contains("Impossible to access an attribute"));
    let row = window.row_with("Error");
    assert_eq!(window.boxes_in(&row, RED).len(), 1);
}

#[test]
fn the_same_trace_opens_in_jaeger() {
    let mut window = Window::open(LARGE);
    window.click("jaeger");
    let address = format!("https://harbour-museum.ddev.site:16687/trace/{}", window.trace_id(0));
    assert_eq!(window.app.take_url_requests(), [address]);
    window.snapshot.projects[0].project.jaeger = None;
    window.send();
    window.click("jaeger");
    assert!(window.app.take_url_requests().is_empty());
}

#[test]
fn a_double_click_unfolds_a_row_where_it_is() {
    let mut window = Window::open(SMALL);
    window.press(Key::Enter);
    // At the edge of the rows, where the arrow keys would scroll.
    let last = window
        .rows()
        .into_iter()
        .rev()
        .find(|key| window.rect(key)[1] + 26.0 < 538.0)
        .unwrap();
    let before = window.rect(&last);
    window.hover(before[0] + before[2] / 2.0, before[1] + 13.0);
    for _ in 0..2 {
        window.click(&last);
    }
    assert_eq!(window.rect(&last)[1], before[1]);
    window.press(Key::Down);
    assert!(window.row().contains("1. "), "its runs are there: {}", window.row());
}

// ------------------------------------------------------------ large and odd traces

/// A page that puts this many jobs in the queue, one by one.
fn crowded(queries: usize) -> Analysis {
    let mut r = recorder::Recorder::new(7, NOW + 5000);
    r.php(20.0);
    r.template("shop/index.twig", |r| {
        for _ in 0..queries {
            r.query("INSERT INTO `queue` (`channel`, `job`) VALUES (:qp0, :qp1)", 0.3);
        }
    });
    r.php(5.0);
    analyze(&r.finish("GET", "/crowded", 200))
}

fn analyze(trace: &Trace) -> Analysis {
    let site = Site {
        name: "harbour-museum".into(),
        framework: Framework::Craft,
    };
    Analysis::new(trace, &site)
}

/// From spans of: number, number of the parent, name, start, length, attributes.
fn odd(spans: &[(u32, u32, &str, f64, f64, Value)]) -> Analysis {
    odd_failing(spans, &[])
}

/// The same, with the numbers of the spans that failed: PHP code with an exception.
fn odd_failing(spans: &[(u32, u32, &str, f64, f64, Value)], failed: &[u32]) -> Analysis {
    let nanoseconds = |ms: f64| ((NOW + 5000) * 1_000_000 + (ms * 1e6) as u64).to_string();
    let exception = json!({ "name": "exception", "timeUnixNano": nanoseconds(0.0), "attributes": [
        { "key": "exception.type", "value": { "stringValue": "RuntimeError" } },
        { "key": "exception.message", "value": { "stringValue": "No price" } },
    ] });
    let spans: Vec<Value> = spans
        .iter()
        .map(|(id, parent, name, start, ms, attributes)| {
            let pairs = attributes.as_object().unwrap().iter();
            let attributes: Vec<Value> = pairs
                .map(|(key, value)| match value.as_str() {
                    Some(text) => json!({ "key": key, "value": { "stringValue": text } }),
                    None => json!({ "key": key, "value": { "doubleValue": value } }),
                })
                .collect();
            json!({
                "traceId": "0dd", "spanId": format!("{id:016x}"),
                "parentSpanId": if *parent == 0 { String::new() } else { format!("{parent:016x}") },
                "flags": 0x100, "name": name, "kind": if *parent == 0 { 2 } else { 3 },
                "startTimeUnixNano": nanoseconds(*start), "endTimeUnixNano": nanoseconds(start + ms),
                "attributes": attributes,
                "status": if failed.contains(id) { json!({ "code": 2 }) } else { json!({}) },
                "events": if failed.contains(id) && attributes.is_empty() { vec![exception.clone()] } else { Vec::new() },
            })
        })
        .collect();
    let answer = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": spans }] }] } });
    analyze(&Trace::from_json(answer.to_string().as_bytes()).unwrap())
}

fn page() -> Value {
    json!({ "http.request.method": "GET", "url.path": "/odd", "http.response.status_code": 200.0 })
}

fn call(path: &str) -> Value {
    json!({ "http.request.method": "GET", "url.full": format!("https://prices.example/{path}") })
}

fn query(sql: &str) -> Value {
    json!({ "db.system.name": "mysql", "db.query.text": sql })
}

#[test]
fn five_thousand_runs_unfold_without_making_them_all() {
    let mut window = Window::with(crowded(5000), LARGE);
    window.press(Key::Enter);
    assert!(window.row().contains("5,000× insert queue"), "{}", window.row());
    window.press(Key::Right);
    let made = |window: &Window| {
        let elements = window.app.elements().into_iter();
        elements
            .filter(|e| e.key.as_ref().is_some_and(|key| key.starts_with("row-")))
            .count()
    };
    assert!(made(&window) < 150, "{}", made(&window));
    let [x, y, _, _] = window.rect("trace");
    for _ in 0..400 {
        window.app.wheel(x + 50.0, y + 50.0, -400.0);
        window.app.frame(0.02);
    }
    window.wait(0.5);
    let last = window.row_with("5,000. insert queue");
    window.click(&last);
    window.press(Key::Down);
    assert!(
        window.row().contains("5,000."),
        "there is nothing below it: {}",
        window.row()
    );
    assert!(made(&window) < 150);
}

#[test]
fn a_statement_that_is_only_sometimes_slow_has_two_rows() {
    let sql = "SELECT `total` FROM `orders` WHERE `id` = ?";
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 400.0, page())];
    for (i, ms) in [2.0, 80.0, 2.0, 60.0, 2.0].into_iter().enumerate() {
        spans.push((i as u32 + 2, 1, "PDO::query", 10.0 + 75.0 * i as f64, ms, query(sql)));
    }
    let mut window = Window::with(odd(&spans), LARGE);
    assert_eq!(window.kind(), Kind::SlowQuery);
    window.press(Key::Enter);
    assert!(window.row().contains("2× orders 140 ms"), "{}", window.row());
    let other = window.row_with("3× orders 6.0 ms");
    assert!(!window.is_marked(&other));
}

/// 10 menus and 40 icons in 1 s. The last 16 icons are recorded together: they took 8 ms of the 640 ms between them.
fn shared_renders() -> Analysis {
    let template = |name: &str, own: f64| json!({ "template.name": name, "template.engine": "twig", "template.kind": "render", "template.self_ms": own });
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 1000.0, page())];
    for i in 0..24 {
        spans.push((
            i + 2,
            1,
            "twig icon.twig",
            100.0 + f64::from(i) * 10.0,
            0.5,
            template("icon.twig", 0.5),
        ));
    }
    let mut together = template("icon.twig", 8.0);
    together["template.calls"] = json!(16);
    spans.push((90, 1, "twig icon.twig", 340.0, 640.0, together));
    odd(&spans)
}

#[test]
fn renders_that_were_recorded_together_have_a_frame_and_their_real_time() {
    for size in [(1440.0, 1400.0), (900.0, 1400.0)] {
        let mut window = Window::with(shared_renders(), size);
        window.click("Trace");
        let icons = window.row_with("40× icon.twig");
        let row = window.words(&icons);
        assert!(row.contains("20 ms") && !row.contains("652"), "{row}");
        window.click(&icons);
        let about = window.words_in("inspector").join(" ");
        assert!(
            about.contains("between 100 ms") && about.contains("and 980 ms"),
            "{about}"
        );
        assert!(about.contains("took 20 ms") && about.contains("0.5 ms each"), "{about}");
        window.press(Key::Enter);
        let together = window.row_with("25–40.");
        assert!(window.words(&together).contains("8.0 ms"));

        // How high the red is, in device pixels: a thin line with ends, where a bar is 12 high.
        let width = window.rect("beat")[2];
        let pixels = window.app.capture_subtree_pixels(&together).expect("it can be painted");
        let (wide, rgba) = (pixels.size().0 as usize, pixels.rgba());
        let red = |x: f32| {
            let column = wide - ((width - x) * 2.0) as usize;
            let colours = (0..52).map(|y| &rgba[(y * wide + column) * 4..][..4]);
            let colours = colours.filter(|p| p[3] > 128);
            let colours = colours.map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]));
            colours
                .filter(|colour| near(*colour, ACCENT) || near(*colour, DIM))
                .count()
        };
        let middle = width * 0.613;
        assert!((1..=3).contains(&red(middle)), "{}", red(middle));
        assert!(
            red(width * 0.34 + 0.6) >= 14 && red(width * 0.98 - 1.0) >= 14,
            "both ends"
        );

        // Nobody knows whether one ran just now.
        let [x, y, ..] = window.rect("beat");
        window.hover(x + middle, y + 60.0);
        assert!(!window.words_in("beat-tip").join(" ").contains("icon.twig"));
    }
}

#[test]
fn work_at_the_same_time_is_not_divided() {
    let calls: Vec<_> = (0..3)
        .map(|i| (i + 2, 1, "GET", 100.0 + 50.0 * f64::from(i), 300.0, call("a")))
        .collect();
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 1000.0, page())];
    spans.extend(calls);
    spans.push((9, 1, "late", 1100.0, 100.0, json!({})));
    let mut window = Window::with(odd(&spans), LARGE);
    window.show(&window.id_of(Kind::SlowHttpCall));
    let about = |window: &Window| window.words_in("inspector").join(" ");
    let words = about(&window);
    assert!(
        words.contains("took 400 ms") && words.contains("300 ms each, partly at the same time"),
        "{words}"
    );
    assert!(!words.contains("own time"), "{words}");
    assert!(window.row().ends_with("400 ms 400 ms"), "{}", window.row());
    window.click(&window.row_with("late"));
    assert!(about(&window).contains("took 0.0 ms") && !about(&window).contains("own time"));
}

#[test]
fn other_values_in_a_new_load_keep_the_row() {
    let load = |later: u64, first: u32| {
        let mut r = recorder::Recorder::new(3, NOW + later);
        for i in 0..12 {
            r.query(&format!("SELECT * FROM `prices` WHERE `id` = {}", first + i), 1.0);
        }
        analyze(&r.finish("GET", "/prices", 200))
    };
    let mut window = Window::with(load(5000, 100), LARGE);
    window.press(Key::Enter);
    window.press(Key::Right);
    window.press(Key::Down);
    window.press(Key::Down);
    assert!(window.row().contains("2. prices"));
    window.arrives(load(9000, 700));
    window.wait(1.2);
    assert!(window.row().contains("2. prices"), "{}", window.row());
    assert!(window.words_in("inspector").join(" ").contains("`id` = 701"));
}

#[test]
fn a_trace_that_gets_its_last_spans_keeps_the_row_and_what_is_unfolded() {
    let template = |name: &str| json!({ "template.name": name, "template.engine": "twig", "template.kind": "render", "template.self_ms": 1.0 });
    let mut spans = Vec::new();
    for i in 0..12 {
        let start = 20.0 + 10.0 * f64::from(i);
        spans.push((
            30 + i,
            10 + i,
            "PDO::query",
            start,
            5.0,
            query("SELECT * FROM `prices` WHERE `id` = ?"),
        ));
    }
    let half = odd(&spans);
    for i in 0..12 {
        spans.push((
            10 + i,
            2,
            "twig card.twig",
            19.0 + 10.0 * f64::from(i),
            8.0,
            template("card.twig"),
        ));
    }
    spans.push((2, 1, "twig list.twig", 15.0, 150.0, template("list.twig")));
    spans.push((1, 0, "GET /odd", 0.0, 200.0, page()));
    let whole = odd(&spans);
    assert!(half.request.partial && !whole.request.partial);

    let mut window = Window::open(HIGH);
    window.arrives(half);
    window.click(&window.trace_id(0));
    window.click("Trace");
    let queries = window.row_with("12× prices");
    window.click(&queries);
    window.press(Key::Right);
    for _ in 0..5 {
        window.press(Key::Down);
    }
    assert!(window.row().contains("5. prices"), "{}", window.row());
    window.snapshot.requests[0] = Arc::new(whole);
    window.send();
    window.wait(0.2);
    assert!(window.row().contains("5. prices"), "{:?}", window.all_rows());
    window.row_with("12× card.twig");
}

#[test]
fn the_name_above_the_line_is_that_of_the_selected_row() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    assert!(window.words_in("beat").contains(&"exhibition-card.twig".to_owned()));
    window.click(&window.row_with("timeline.twig"));
    let words = window.words_in("beat");
    assert!(words.iter().any(|words| words.contains(" ms to ")), "{words:?}");
}

#[test]
fn a_trace_from_a_jaeger_that_is_silent_is_darker_and_does_not_open_there() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    let row = window.row_with("imagetransformindex");
    assert!(window.bars(&row, ACCENT).is_some());
    window.snapshot.problem = Some(flatline_core::Problem::JaegerSilent);
    window.send();
    window.wait(0.2);
    assert!(
        window.bars(&row, ACCENT).is_none() && !window.is_marked(&row),
        "no bright red"
    );
    window.click("jaeger");
    assert!(window.app.take_url_requests().is_empty());
    let [_, y, ..] = window.rect("beat");
    let [x, _, width, _] = window.rect("beat");
    window.hover(x + width / 2.0, y + 60.0);
    let hair = window.rect("beat-hair");
    assert_eq!(hair[1], y);
    assert!(
        (hair[1] + hair[3] - window.rect("inspector")[1]).abs() < 1.5,
        "also under a banner"
    );
}

#[test]
fn the_rows_of_a_request_that_is_coming_in_stand_under_its_shorter_line() {
    let mut window = Window::open(HIGH);
    let mut half = same_page(5);
    half.request.partial = true;
    window.arrives(half);
    window.wait(1.2);
    window.click("Trace");
    let request = window.row_with("GET /exhibitions");
    let width = window.rect("beat")[2];
    let [from, to] = window.bars(&request, DIM).expect("a bar");
    assert!(from < 1.0 && (to - width * 0.8).abs() < 1.0, "{to} of {width}");
    // After what is there, no row lights up.
    let [x, y, ..] = window.rect("beat");
    window.hover(x + width * 0.9, y + 60.0);
    assert!(window.boxes_in(&request, 0x1a080b).is_empty());
}

#[test]
fn a_statement_that_is_not_recorded_cannot_be_copied() {
    let unknown = json!({ "db.system.name": "mysql" });
    let spans = [
        (1, 0, "GET /odd", 0.0, 100.0, page()),
        (2, 1, "PDO::query", 10.0, 5.0, unknown),
    ];
    let mut window = Window::with(odd(&spans), LARGE);
    window.click("Trace");
    window.click(&window.row_with("query not recorded"));
    assert!(window.app.find("copy-sql").is_none());
}

#[test]
fn a_finding_without_its_sql_shows_no_empty_statement() {
    let unknown = json!({ "db.system.name": "mysql" });
    let spans = [
        (1, 0, "GET /odd", 0.0, 400.0, page()),
        (2, 1, "PDO::query", 10.0, 150.0, unknown),
    ];
    let mut window = Window::with(odd(&spans), LARGE);
    window.click(&window.id_of(Kind::SlowQuery));
    assert!(window.shows("150 ms for one query, of which the trace doesn’t have the SQL"));
    assert!(window.shows("unknown SQL") && !window.shows("not recorded)"));
}

#[test]
fn starts_where_the_finding_takes_most_time() {
    let mut r = recorder::Recorder::new(3, NOW + 5000);
    for (template, runs) in [("menu.twig", 2), ("list.twig", 30), ("foot.twig", 3)] {
        r.template(template, |r| {
            (0..runs).for_each(|_| r.query("SELECT * FROM `prices` WHERE `id` = ?", 1.0))
        });
    }
    let mut window = Window::with(analyze(&r.finish("GET", "/prices", 200)), LARGE);
    window.click(&window.id_of(Kind::NPlusOne));
    window.press(Key::Enter);
    assert!(window.row().contains("30× prices"), "{}", window.row());
    let others = ["2× prices", "3× prices"].map(|words| window.row_with(words));
    assert!(others.iter().all(|key| window.is_marked(key)));
}

#[test]
fn work_at_the_same_time_and_after_the_end_stays_in_its_place() {
    let mut window = Window::with(
        odd(&[
            (1, 0, "GET /odd", 0.0, 1000.0, page()),
            (2, 1, "GET", 100.0, 300.0, call("a")),
            (3, 1, "GET", 200.0, 300.0, call("a")),
            // Runs on after the request, and its child is longer than itself.
            (4, 1, "render", 600.0, 100.0, json!({})),
            (5, 4, "GET", 650.0, 900.0, call("late")),
            (6, 1, "nothing", 550.0, 0.0, json!({})),
        ]),
        LARGE,
    );
    window.press(Key::Enter);
    let width = window.rect("beat")[2];
    let together = window.row_with("2× GET prices.example/a");
    assert!(
        window.words(&together).contains("400 ms"),
        "each moment counts once: {}",
        window.words(&together)
    );
    let late = window.row_with("GET prices.example/late");
    assert!(window.words(&late).contains("350 ms"));
    for ink in [ACCENT, DIM] {
        if let Some([_, end]) = window.bars(&late, ink) {
            assert!((end - width).abs() < 1.0);
        }
    }
    let nothing = window.row_with("nothing 0.0 ms");
    let [from, to] = window
        .bars(&nothing, DIM)
        .or(window.bars(&nothing, ACCENT))
        .expect("still a bar");
    assert!((from - width * 0.55).abs() < 1.5 && to - from < 4.0);
}

#[test]
fn thirty_levels_and_long_names_leave_room_for_the_name_and_the_time() {
    let long = format!("{}/a-very-long-template-name.twig", "deeply/nested/folder".repeat(20));
    let mut names = Vec::new();
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 1000.0, page())];
    for level in 1..=30_u32 {
        let name = format!("{level}-{long}");
        let template = json!({ "template.name": name, "template.engine": "twig", "template.kind": "render", "template.self_ms": 1.0 });
        names.push((level, format!("twig {name}"), template));
    }
    for (level, name, template) in &names {
        let level = *level;
        spans.push((
            level + 1,
            level,
            name,
            f64::from(level),
            1000.0 - 2.0 * f64::from(level),
            template.clone(),
        ));
    }
    for size in [LARGE, SMALL] {
        let mut window = Window::with(odd(&spans), size);
        window.click("Trace");
        for _ in 0..70 {
            window.press(Key::Right);
        }
        assert!(
            window.words_in("inspector").join(" ").contains("30-deeply"),
            "{:?}",
            window.words_in("inspector")
        );
        let [left, _, _, _] = window.rect("beat");
        let mut indents = Vec::new();
        for key in window.rows() {
            let words: Vec<_> = window.inside(&key).filter(|element| element.text.is_some()).collect();
            let name = words
                .iter()
                .find(|element| element.text.as_ref().unwrap().contains("twig"))
                .unwrap();
            assert!(name.rect[2] >= 90.0, "{size:?}: {:?}", name.rect);
            assert!(
                words.iter().all(|element| element.rect[0] + element.rect[2] <= left),
                "{size:?}"
            );
            indents.push(name.rect[0]);
        }
        assert!(
            indents.is_sorted_by(|a, b| a < b),
            "deeper is further to the right: {indents:?}"
        );
    }
}

#[test]
fn a_trace_without_its_request_shows_what_is_there() {
    let mut analysis = odd(&[
        (
            3,
            2,
            "PDO::query",
            10.0,
            5.0,
            query("SELECT * FROM `carts` WHERE `id` = ?"),
        ),
        (
            4,
            2,
            "PDO::query",
            20.0,
            5.0,
            query("SELECT * FROM `carts` WHERE `id` = ?"),
        ),
        (6, 5, "GET", 30.0, 10.0, call("a")),
    ]);
    assert!(analysis.request.partial);
    analysis.request.page_load = true;
    let mut window = Window::with(analysis, LARGE);
    window.click(&window.trace_id(0));
    window.click("Trace");
    let rows = window.all_rows();
    assert!(rows[0].starts_with("the request 30 ms"), "{rows:?}");
    assert!(
        rows[1].contains("2× carts 10 ms") && rows[2].contains("GET prices.example/a"),
        "{rows:?}"
    );
}

#[test]
fn a_request_of_no_time_at_all_can_be_opened() {
    let mut window = Window::with(
        odd(&[(1, 0, "GET /odd", 0.0, 0.0, page()), (2, 1, "x", 0.0, 0.0, json!({}))]),
        LARGE,
    );
    window.click("Trace");
    assert_eq!(window.rows().len(), 2);
    window.press(Key::Down);
    window.press(Key::Enter);
    let [x, y, width, _] = window.rect("beat");
    window.hover(x + width / 2.0, y + 50.0);
    assert!(window.row().contains('x'));
}

// ------------------------------------------------------------ a finding that a new load doesn't have

/// A page with a loop of this many rounds in it.
fn looped(later: u64, rounds: usize, sql: &str) -> Analysis {
    let mut r = recorder::Recorder::new(3, NOW + later);
    r.template("list.twig", |r| (0..rounds).for_each(|_| r.query(sql, 1.0)));
    analyze(&r.finish("GET", "/prices", 200))
}

const PRICE: &str = "SELECT * FROM `prices` WHERE `id` = ?";

fn head(window: &Window) -> String {
    window.words_in("trace-head").join(" ")
}

#[test]
fn a_finding_that_is_gone_after_a_new_load_says_so_and_leads_to_the_findings() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    assert!(head(&window).contains("Marked: N+1 query") && window.shows("Back to the finding"));
    window.arrives(data::exhibitions_fixed(98, NOW + 5000));
    for later in [6000, 7000] {
        assert!(
            head(&window).contains("N+1 query is gone in this request"),
            "{}",
            head(&window)
        );
        assert!(window.shows("Back to the findings"));
        window.arrives(data::exhibitions_fixed(98, NOW + later));
    }
    window.press(Key::Escape);
    assert!(window.app.find("findings").is_some() && window.app.find("back").is_none());
    let first = window.analysis().findings[0].id.clone();
    assert!(window.rect(&first)[1] < 900.0);
    // Nobody picked what is selected now, so the next page comes in.
    window.arrives(data::about(3, NOW + 9000));
    assert_eq!(window.path(), "/about");
}

#[test]
fn a_finding_that_comes_back_is_marked_again() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    window.arrives(data::exhibitions_fixed(98, NOW + 5000));
    window.arrives(same_page(9));
    assert!(head(&window).contains("Marked: N+1 query"), "{}", head(&window));
    window.press(Key::Escape);
    assert_eq!(window.kind(), Kind::NPlusOne);
}

#[test]
fn only_a_finding_that_is_really_gone_is_called_that() {
    let load = |now: Analysis| {
        let mut window = Window::with(looped(1000, 12, PRICE), LARGE);
        window.show(&window.id_of(Kind::NPlusOne));
        window.arrives(now);
        head(&window)
    };
    assert!(load(looped(5000, 0, PRICE)).contains("N+1 query is gone in this request"));
    assert!(load(looped(5000, 8, PRICE)).contains("N+1 query is under its limit in this request"));
    let other = "SELECT `id`, `value` FROM `prices` WHERE `id` = ?";
    assert!(
        load(looped(5000, 12, other)).contains("Marked: N+1 query"),
        "in another form it is still there"
    );
    let mut failed = looped(5000, 0, PRICE);
    failed.request.status = Some(500);
    assert!(load(failed).contains("N+1 query isn’t in this request"));
    let mut part = looped(5000, 0, PRICE);
    part.request.partial = true;
    assert!(load(part).contains("N+1 query isn’t in this part"));
}

#[test]
fn what_is_not_measured_fits_beside_the_way_back_in_a_small_window() {
    let [small, large] = [SMALL, LARGE].map(|size| {
        let mut window = Window::open(size);
        window.snapshot = super::states::snapshot("insights-off", NOW + 60_000).unwrap();
        window.send();
        window.wait(1.2);
        window.press(Key::Enter);
        window
    });
    let note = |window: &Window| {
        let mut elements = window.app.elements().into_iter();
        let is_note = |text: &String| text.starts_with("Templates and files");
        elements
            .find(|element| element.text.as_ref().is_some_and(is_note))
            .unwrap()
            .rect[2]
    };
    assert_eq!(note(&small), note(&large), "it isn't cut off");
    assert_eq!(small.words_in("back"), ["Back"]);
}

// ------------------------------------------------------------ small things that a user sees

#[test]
fn rows_stand_in_the_order_of_their_start() {
    let spans = [
        (1, 0, "GET /odd", 0.0, 1000.0, page()),
        (2, 1, "PDO::query", 900.0, 90.0, query("SELECT * FROM `late`")),
        (3, 1, "first", 5.0, 5.0, json!({})),
        (4, 1, "PDO::query", 20.0, 5.0, query("SELECT * FROM `early`")),
        (5, 1, "middle", 600.0, 20.0, json!({})),
    ];
    let mut window = Window::with(odd(&spans), HIGH);
    window.click("Trace");
    let rows = window.all_rows();
    let order = [
        "first",
        "early",
        "nothing measured",
        "middle",
        "nothing measured",
        "late",
    ];
    let mut at = 0;
    for row in &rows {
        at += usize::from(at < order.len() && row.contains(order[at]));
    }
    assert_eq!(at, order.len(), "{rows:?}");
}

#[test]
fn an_error_starts_at_the_innermost_row() {
    let failing = |id: u32, parent: u32, name: &'static str| (id, parent, name, 10.0, 50.0, json!({}));
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 100.0, page())];
    spans.extend([failing(2, 1, "outer"), failing(3, 2, "inner")]);
    let mut window = Window::with(odd_failing(&spans, &[2, 3]), LARGE);
    window.show(&window.id_of(Kind::Error));
    assert!(window.row().contains("inner"), "{:?}", window.all_rows());
}

#[test]
fn what_was_folded_by_hand_does_not_hide_the_next_finding() {
    let mut window = Window::open(HIGH);
    window.press(Key::Enter);
    let around = window.row_with("exhibitions/_index.twig");
    window.click(&around);
    window.press(Key::Left);
    assert!(!window.all_rows().iter().any(|row| row.contains("exhibition-card")));
    window.press(Key::Escape);
    window.press(Key::Enter);
    let rows = window.rows();
    assert!(rows.iter().any(|key| window.is_marked(key)), "{:?}", window.all_rows());
}

#[test]
fn own_time_stands_below_the_rows_too() {
    let mut window = Window::open((1200.0, 780.0));
    window.click("Trace");
    let template = window.row_with("timeline.twig");
    window.click(&template);
    let about = window.words_in("inspector").join(" ");
    assert!(about.contains("own time"), "{about}");
}

#[test]
fn failed_runs_are_counted_apart() {
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 100.0, page())];
    for i in 0..5 {
        spans.push((i + 2, 1, "GET", 10.0 * f64::from(i) + 5.0, 5.0, call("a")));
    }
    spans.push((9, 1, "PDO::query", 40.0, 150.0, query("SELECT * FROM `slow`")));
    let mut window = Window::with(odd_failing(&spans, &[3, 5]), LARGE);
    // The calls that belong to the finding would have a row of their own.
    window.show(&window.id_of(Kind::SlowQuery));
    let calls = window.row_with("5×");
    assert!(window.words(&calls).contains("2 failed"), "{}", window.words(&calls));
}

/// The part of a row from here to there, as rows of whether something is drawn there.
fn drawn(window: &mut Window, key: &str, [from, to]: [f32; 2], ink: impl Fn(u32) -> bool) -> Vec<Vec<bool>> {
    let pixels = window.app.capture_subtree_pixels(key).expect("it can be painted");
    let (width, rgba) = (pixels.size().0 as usize, pixels.rgba());
    let line = |y: usize| {
        let row = &rgba[y * width * 4..][(from * 2.0) as usize * 4..(to * 2.0) as usize * 4];
        let colour = |p: &[u8]| p[3] > 128 && ink(u32::from_be_bytes([0, p[0], p[1], p[2]]));
        row.chunks(4).map(colour).collect()
    };
    (0..52).map(line).collect()
}

#[test]
fn the_arrow_of_a_row_points_down_when_it_is_open() {
    let mut window = Window::open(HIGH);
    window.press(Key::Enter);
    let row = window.row_with("22× elements, relations");
    let shape = |window: &mut Window| {
        let [x, y, ..] = window.rect(&row);
        let mut elements = window.app.elements().into_iter();
        let arrow = elements.find(|element| {
            let is_here = (y - 0.5..y + 26.0).contains(&element.rect[1]);
            is_here && element.key.as_deref() == Some("fold-arrow")
        });
        let from = arrow.expect("it can be folded").rect[0] - x;
        let soft = |colour: u32| colour >> 16 > 0x70;
        let dots = drawn(window, &row, [from, from + 18.0], soft);
        let high = dots.iter().filter(|line| line.contains(&true)).count();
        let wide = (0..36).filter(|x| dots.iter().any(|line| line[*x])).count();
        (wide, high)
    };
    let (wide, high) = shape(&mut window);
    assert!(high > wide && wide > 0, "to the right: {wide} by {high}");
    window.press(Key::Right);
    let (wide, high) = shape(&mut window);
    assert!(wide > high, "down: {wide} by {high}");
}

#[test]
fn between_runs_that_touch_there_is_a_thin_line() {
    let mut spans = vec![(1, 0, "GET /odd", 0.0, 100.0, page())];
    for i in 0..5 {
        spans.push((
            i + 2,
            1,
            "PDO::query",
            20.0 * f64::from(i),
            20.0,
            query("SELECT * FROM `prices`"),
        ));
    }
    let mut window = Window::with(odd(&spans), LARGE);
    window.click("Trace");
    let runs = window.row_with("5× prices");
    let left = window.rect(&runs)[2] - window.rect("beat")[2];
    let width = window.rect("beat")[2];
    let red = |colour| near(colour, ACCENT);
    let line = drawn(&mut window, &runs, [left, left + width], red).swap_remove(26);
    let starts = (1..line.len()).filter(|x| line[*x] && !line[*x - 1]).count();
    assert!(starts >= 4, "{starts} bars can be told apart");
}

#[test]
fn the_hair_stands_at_the_pointer_and_goes_when_it_leaves_the_rows() {
    let mut window = Window::open(LARGE);
    window.press(Key::Enter);
    let [x, ..] = window.rect("beat");
    let [_, top, ..] = window.rect("trace");
    window.hover(x + 300.0, top + 40.0);
    assert!((window.rect("beat-hair")[0] - (x + 300.0)).abs() <= 1.0);
    window.hover(x - 100.0, top + 40.0);
    assert!(window.app.find("beat-hair").is_none(), "over the names");
    window.hover(x + 300.0, top + 40.0);
    let [_, y, _, height] = window.rect("inspector");
    window.hover(x + 300.0, y + height / 2.0);
    assert!(window.app.find("beat-hair").is_none(), "below the rows");
}

#[test]
fn a_time_that_misses_templates_is_called_at_least_that() {
    let mut whole = shared_renders();
    for (without_span, words) in [(0, "took 20 ms"), (7, "took at least 20 ms")] {
        whole.tree.templates_without_span = without_span;
        let mut window = Window::with(whole.clone(), LARGE);
        window.click("Trace");
        window.click(&window.row_with("40× icon.twig"));
        let about = window.words_in("inspector").join(" ");
        assert!(about.contains(words), "{about}");
    }
}

#[test]
fn the_sql_of_a_failed_query_is_copied_without_its_error() {
    let at = |ms: u64| ((NOW + 5000 + ms) * 1_000_000).to_string();
    let text = |key: &str, value: &str| json!({ "key": key, "value": { "stringValue": value } });
    let (sql, error) = ("select nope from posts", "Column not found: 'nope'");
    let request = json!({ "traceId": "5f", "spanId": "1", "flags": 257, "name": "GET", "kind": 2,
        "startTimeUnixNano": at(0), "endTimeUnixNano": at(90),
        "attributes": [text("http.request.method", "GET"), text("url.path", "/posts"), text("http.response.status_code", "200")] });
    let query = json!({ "traceId": "5f", "spanId": "2", "parentSpanId": "1", "flags": 257, "name": "PDO::query", "kind": 3,
        "startTimeUnixNano": at(5), "endTimeUnixNano": at(20), "status": { "code": 2, "message": error },
        "attributes": [text("db.system.name", "mysql"), text("db.query.text", sql)] });
    let trace = json!({ "result": { "resourceSpans": [{ "scopeSpans": [{ "spans": [request, query] }] }] } });
    let trace = Trace::from_json(trace.to_string().as_bytes()).unwrap();
    let site = Site {
        name: "lab".into(),
        framework: Framework::Laravel,
    };
    let mut window = Window::with(Analysis::new(&trace, &site), LARGE);
    window.press(Key::Enter);
    assert!(window.shows(error), "the window still says why it failed");
    window.press(Key::Text("c".into()));
    assert_eq!(window.copied().as_deref(), Some(sql));
    window.click("copy-sql");
    assert_eq!(window.copied().as_deref(), Some(sql));
}
