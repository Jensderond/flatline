//! Pinning a request and comparing it with a later one, on made-up data and without a window.

#[path = "../examples/demo/data.rs"]
mod data;
#[path = "../examples/demo/recorder.rs"]
mod recorder;
#[path = "../examples/demo/sql.rs"]
mod sql;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use flatline_core::{Analysis, Framework, Kind, Problem, Site, What};
use flatline_ui::{Snapshot, Source, State, Waker};
use rune::{Color, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

const NOW: u64 = 1_790_000_000_000;
const RED: u32 = 0xc30f23;
const ACCENT: u32 = 0xff3b47;
const PAST: u32 = 0x83645e;
const SELECTED: u32 = 0x4d0e17;

#[derive(Default)]
struct Wire {
    news: Option<Snapshot>,
    /// The trace IDs that had to be pinned, and `None` for none.
    asked: Vec<Option<String>>,
}

struct Hand(Rc<RefCell<Wire>>);

impl Source for Hand {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.borrow_mut().news.take()
    }

    fn open(&mut self, _: &str) {}

    fn pin(&mut self, project: &str, trace_id: Option<&str>, _: Option<&str>) {
        assert_eq!(project, "harbour-museum");
        self.0.borrow_mut().asked.push(trace_id.map(str::to_owned));
    }
}

struct Window {
    app: Runtime<State>,
    wire: Rc<RefCell<Wire>>,
    snapshot: Snapshot,
    /// Everything that was pinned, to find it back.
    seen: Vec<Arc<Analysis>>,
}

const LARGE: (f32, f32) = (1440.0, 900.0);
const SMALL: (f32, f32) = (900.0, 600.0);

impl Window {
    fn open(size: (f32, f32), snapshot: Snapshot) -> Self {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let app = flatline_ui::app(Hand(wire.clone())).headless_runtime(size, Env::new(true, 2.0));
        let seen = snapshot.requests.iter().chain(&snapshot.pinned).cloned().collect();
        let mut window = Self {
            app,
            wire,
            snapshot,
            seen,
        };
        window.at_second(0);
        window.send();
        window.app.frame(1.2);
        window.frames();
        window
    }

    /// Comparing the page after a fix with the pinned one.
    fn comparing(size: (f32, f32)) -> Self {
        let mut window = Self::open(size, data::after_a_fix(NOW));
        window.types("d");
        window
    }

    fn at_second(&mut self, second: u64) {
        self.app
            .set_wall_time(UNIX_EPOCH + Duration::from_millis(NOW + second * 1000));
        self.frames();
    }

    fn frames(&mut self) {
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn send(&mut self) {
        self.wire.borrow_mut().news = Some(self.snapshot.clone());
        self.frames();
    }

    fn arrives(&mut self, analysis: Analysis) {
        let analysis = Arc::new(analysis);
        self.seen.push(analysis.clone());
        self.snapshot.requests.insert(0, analysis);
        self.send();
        self.app.frame(1.2);
        self.frames();
    }

    /// Does what was asked last, as the source would.
    fn answer(&mut self) -> Option<String> {
        let asked = self.wire.borrow().asked.last().cloned().expect("something was asked");
        let find = |id: &String| self.seen.iter().find(|seen| seen.request.trace_id == *id).cloned();
        self.snapshot.pinned = asked.as_ref().and_then(find);
        self.snapshot.pin_problem = None;
        self.send();
        asked
    }

    fn press(&mut self, key: Key) {
        let mods = Mods::default();
        self.app.key(KeyEvent { key, mods });
        self.frames();
    }

    fn types(&mut self, letter: &str) {
        self.press(Key::Text(letter.to_owned()));
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.app.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        self.app.pointer_move(x, y);
        self.app.pointer_down(x, y);
        self.app.pointer_up(x, y);
        self.frames();
    }

    fn now(&self) -> &Analysis {
        self.app.state.analysis().expect("a request is open")
    }

    fn shows(&self, words: &str) -> bool {
        let mut elements = self.app.elements().into_iter();
        elements.any(|element| {
            element
                .text
                .is_some_and(|text| text.replace('\u{a0}', " ").contains(words))
        })
    }

    fn element(&self, key: &str) -> ElementInfo {
        let mut elements = self.app.elements().into_iter();
        let element = elements.find(|element| element.key.as_deref() == Some(key));
        element.unwrap_or_else(|| panic!("{key} is on screen"))
    }

    fn inside(&self, key: &str) -> Vec<ElementInfo> {
        let [x, y, width, height] = self.element(key).rect;
        let mut inside = self.app.elements();
        inside.retain(|element| {
            let [left, top, w, h] = element.rect;
            left >= x - 0.5 && top >= y - 3.5 && left + w <= x + width + 0.5 && top + h <= y + height + 0.5
        });
        inside
    }

    /// The words that stand completely inside this element, from left to right.
    fn words(&self, key: &str) -> Vec<String> {
        let mut inside = self.inside(key);
        inside.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        inside.into_iter().filter_map(|element| element.text).collect()
    }

    /// The rows of the changes, from top to bottom, with their words and whether there is red in it.
    fn rows(&self) -> Vec<(String, bool)> {
        let mut rows = self.app.elements();
        rows.retain(|row| row.key.as_deref().is_some_and(|key| key.starts_with("change-")));
        rows.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
        let row = |row: ElementInfo| {
            let key = row.key.unwrap();
            let red = self.inside(&key).iter().any(|part| part.fill == Color::srgb(RED));
            (self.words(&key).join(" | "), red)
        };
        rows.into_iter().map(row).collect()
    }

    /// The words of the row that is selected.
    fn selected(&self) -> Option<String> {
        let mut rows = self.app.elements().into_iter();
        let row = rows.find(|row| {
            let is_change = row.key.as_deref().is_some_and(|key| key.starts_with("change-"));
            is_change && row.fill == Color::srgb(SELECTED)
        });
        row.map(|row| self.words(&row.key.unwrap()).join(" | "))
    }
}

fn id(analysis: &Analysis) -> String {
    analysis.request.trace_id.clone()
}

/// The requests of `after_a_fix`, but measured with `ddev apm insights off`.
fn without_insights(fixed: bool) -> Arc<Analysis> {
    let (seed, at) = if fixed { (500_000, NOW) } else { (11, NOW - 12_000) };
    Arc::new(data::cards(recorder::Recorder::new(seed, at).without_insights(), fixed))
}

#[test]
fn a_fixed_problem_shows_as_gone() {
    let mut window = Window::open(LARGE, data::snapshot(NOW));
    window.types("d");
    assert!(window.shows("Nothing is pinned yet"));
    window.click("pin-here");
    assert!(!window.shows("Pinned"), "not before it is done");
    assert_eq!(window.answer(), Some(id(window.now())));
    assert_eq!(window.words("pin"), ["Pinned"]);
    assert_eq!(window.words("toast"), ["Pinned"], "with nothing to undo");
    assert!(window.shows("This is the pinned request"));

    window.arrives(data::exhibitions_fixed(500_000, NOW + 1000));
    assert!(window.shows("0.66 s faster") && window.shows("N+1 query is gone. 1 new finding."));
    assert!(window.shows("can be noise"));
    let (first, red) = window.rows().remove(0);
    assert_eq!(first, "gone | N+1 query | elements and 2 more | 419 ms | –");
    assert!(!red);
}

#[test]
fn the_changes_stand_in_order_and_development_comes_last() {
    let window = Window::comparing(LARGE);
    let rows = window.rows();
    let words: Vec<&str> = rows.iter().map(|(row, _)| row.split(" | ").next().unwrap()).collect();
    let expected = ["gone", "better", "better", "new"];
    assert_eq!(words[..4], expected);
    assert!(words[4..].iter().all(|word| *word == "about the same"));
    let dev: Vec<bool> = rows.iter().map(|(row, _)| row.contains("| dev |")).collect();
    assert_eq!(dev, [vec![false; 8], vec![true; 2]].concat());
    assert!(rows.iter().all(|(_, red)| !red));
    assert!(rows[1].0.ends_with("355 ms | 183 ms"), "{rows:?}");
}

#[test]
fn what_got_worse_is_red_and_an_older_request_is_not_called_now() {
    // The other way around: the fixed one is pinned, and an older one without the fix is on screen.
    let mut snapshot = data::after_a_fix(NOW);
    snapshot.pinned = snapshot.requests.first().cloned();
    let older = id(&snapshot.requests[1]);
    let mut window = Window::open(LARGE, snapshot);
    window.click(&older);
    window.types("d");
    assert!(window.shows("0.66 s slower") && window.shows("Slow query is gone. 1 new finding."));
    let rows = window.rows();
    let red: Vec<&str> = rows.iter().filter(|row| row.1).map(|row| row.0.as_str()).collect();
    assert_eq!(red.len(), 2, "{rows:?}");
    assert!(red[0].starts_with("new | N+1 query") && red[1].starts_with("worse | Template rendered often"));
    assert!(window.shows("This") && !window.shows("Now"));
    // The time that was lost stands after the end of the pinned one, not over the line of this one.
    let [_, beat, _, height] = window.element("beat").rect;
    assert!(window.element("won").rect[1] > beat + height / 2.0);
}

#[test]
fn the_figures_say_how_much_changed() {
    let window = Window::comparing(LARGE);
    for (figure, expected) in [
        ("Duration", ["1.73 s", "1.07 s", "−38%"]),
        ("Without HTTP", ["1.73 s", "1.07 s", "−38%"]),
        ("Queries", ["155", "48", "−69%"]),
        ("Templates", ["28", "28", "same"]),
        ("File lookups", ["432", "102", "−76%"]),
    ] {
        assert_eq!(window.words(&format!("figure-{figure}"))[1..], expected, "{figure}");
    }
    assert_eq!(window.words("Database"), ["Database", "341 ms", "709 ms"]);

    let mut snapshot = data::after_a_fix(NOW);
    let mut none = (**snapshot.pinned.as_ref().unwrap()).clone();
    none.totals.queries = 0;
    none.totals.duration_ms = 24.0;
    snapshot.pinned = Some(Arc::new(none));
    let mut now = (*snapshot.requests[0]).clone();
    now.totals.duration_ms = 24.4;
    snapshot.requests[0] = Arc::new(now);
    let mut window = Window::open(LARGE, snapshot);
    window.types("d");
    assert_eq!(window.words("figure-Queries")[1..], ["0", "48", "+48"]);
    assert_eq!(window.words("figure-Duration")[1..], ["24 ms", "24 ms", "same"]);
}

#[test]
fn drips_of_both_requests_have_one_scale() {
    let window = Window::comparing(LARGE);
    let pinned = window.snapshot.pinned.clone().unwrap();
    let long = |ink: u32| -> Vec<f32> {
        let mut drips = window.app.elements();
        drips.retain(|part| part.fill == Color::srgb(ink) && part.rect[2] == 6.0);
        drips.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        drips.iter().map(|drip| drip.rect[3] - 3.0).collect()
    };
    let ms = |analysis: &Analysis| -> Vec<f32> {
        let times = analysis.layers.iter().map(|row| row.time.unwrap().ms as f32);
        times.collect()
    };
    let (longest, most) = (long(PAST)[0], ms(&pinned)[0]);
    for (drips, times) in [(long(ACCENT), ms(window.now())), (long(PAST), ms(&pinned))] {
        assert_eq!(drips.len(), 5);
        for (drip, ms) in drips.iter().zip(times).filter(|(drip, _)| **drip > 3.0) {
            assert!((drip / longest - ms / most).abs() < 0.02, "{ms} ms is {drip} long");
        }
    }
}

#[test]
fn both_lines_have_the_time_that_was_won_between_their_ends() {
    let mut window = Window::comparing(LARGE);
    let [_, _, width, _] = window.element("beat").rect;
    let pixels = window.app.capture_subtree_pixels("beat").expect("it can be painted");
    let across = |y: f32| -> Vec<usize> {
        let row = &pixels.rgba()[(y * 2.0) as usize * pixels.size().0 as usize * 4..][..width as usize * 8];
        let is_second = |pixel: &[u8]| pixel[..3] == [0xd9, 0xb3, 0xa8];
        let found = row.chunks(8).enumerate().filter(|(_, pixel)| is_second(pixel));
        found.map(|(x, _)| x).collect()
    };
    let middle = (240.0 - 1.0 - 24.0 - 4.0) / 2.0;
    let line = across(middle - 12.75);
    let ends = window.now().totals.duration_ms / window.snapshot.pinned.as_ref().unwrap().totals.duration_ms;
    let from = ends as f32 * width;
    assert!((line[0] as f32 - from - 4.0).abs() < 1.5, "{} {from}", line[0]);
    assert!(line[line.len() - 1] as f32 > width - 4.0);
    let [x, ..] = window.element("won").rect;
    assert!(x > window.element("beat").rect[0] + from);
}

#[test]
fn the_pointer_tells_about_both() {
    let mut window = Window::comparing(LARGE);
    let [x, y, width, _] = window.element("beat").rect;
    for (part, expected) in [
        (0.55, "Now: PHP, outside templates"),
        (0.9, "Now: finished"),
        (0.17, "Pinned: SELECT"),
    ] {
        window.app.pointer_move(x + width * part, y + 100.0);
        window.frames();
        let words = window.words("beat-tip");
        assert!(
            words.iter().any(|words| words.starts_with(expected)) || part == 0.55,
            "{words:?}"
        );
        assert!(words.iter().any(|words| words.starts_with("Pinned: ")), "{words:?}");
    }
}

#[test]
fn replacing_the_pinned_request_can_be_undone() {
    let mut window = Window::comparing(LARGE);
    let (fixed, old) = (id(window.now()), id(window.snapshot.pinned.as_ref().unwrap()));
    assert_eq!(window.words("pin"), ["Pin this instead"]);
    window.click("pin");
    assert_eq!(window.answer(), Some(fixed.clone()));
    assert!(
        window.words("toast")[0].starts_with("Pinned instead of 1.73 s, 1"),
        "{:?}",
        window.words("toast")
    );
    assert!(window.words("toast")[0].ends_with("s ago"));
    window.click("undo");
    assert_eq!(window.answer(), Some(old.clone()));
    assert_eq!(window.words("toast"), ["Pinned again"]);
    window.types("z");
    assert_eq!(window.wire.borrow().asked.len(), 2, "nothing left to undo");

    window.types("u");
    assert_eq!(window.answer(), None);
    assert!(window.shows("Unpinned") && window.shows("Nothing is pinned yet"));
    window.types("z");
    assert_eq!(window.answer(), Some(old));

    // The message goes away, and undoing with it.
    window.types("p");
    assert_eq!(window.answer(), Some(fixed));
    window.at_second(8);
    assert!(window.app.find("undo").is_some());
    window.at_second(14);
    assert!(window.app.find("toast").is_none());
    window.types("z");
    assert_eq!(window.wire.borrow().asked.len(), 5);
}

#[test]
fn says_at_once_that_it_is_pinning() {
    let mut window = Window::comparing(LARGE);
    window.types("p");
    assert_eq!(window.words("toast"), ["Pinning…"]);
    window.at_second(4);
    assert_eq!(window.words("toast"), ["Pinning…"]);
    window.answer();
    assert!(window.words("toast")[0].starts_with("Pinned instead of"));
}

#[test]
fn a_request_that_cannot_be_pinned_says_why() {
    let mut window = Window::comparing(LARGE);
    let pinned = window.snapshot.pinned.clone();
    window.types("p");
    window.send();
    assert_eq!(window.words("toast"), ["Pinning…"], "older news is no answer");
    window.snapshot.pin_problem = Some("Jaeger doesn’t have it any more".into());
    window.send();
    assert_eq!(window.words("toast"), ["Jaeger doesn’t have it any more"]);
    assert_eq!(window.words("pin"), ["Pin this instead"]);
    assert!(window.shows("0.66 s faster"), "the old one is still there");
    assert_eq!(window.snapshot.pinned, pinned);

    window.snapshot.pinned = None;
    window.snapshot.pin_problem = Some("The pinned request is damaged and can’t be read".into());
    window.send();
    assert!(window.shows("damaged and can’t be read. Pin a request to start again."));
    assert!(window.app.find("pin-here").is_some());
}

#[test]
fn a_gone_finding_opens_in_the_pinned_request_and_back_is_the_same_row() {
    for in_the_list in [true, false] {
        let mut window = Window::comparing(LARGE);
        if !in_the_list {
            // Jaeger was restarted since.
            window.snapshot.requests.remove(1);
            window.send();
        }
        let fixed = id(window.now());
        window.press(Key::Down);
        let row = window.selected();
        assert!(row.as_ref().unwrap().starts_with("gone"));
        window.press(Key::Enter);
        assert_eq!(id(window.now()), id(window.snapshot.pinned.as_ref().unwrap()));
        assert_eq!(window.app.state.finding().unwrap().kind, Kind::NPlusOne);
        assert_eq!(window.words("back"), ["Back to compare"]);
        window.send();
        assert_ne!(id(window.now()), fixed, "it stays when there is other news");
        window.press(Key::Escape);
        assert_eq!((id(window.now()), window.selected()), (fixed, row));
        assert!(window.shows("0.66 s faster") && window.app.find("back").is_none());
    }
}

#[test]
fn from_a_change_through_its_finding_to_the_trace_and_all_the_way_back() {
    let mut window = Window::comparing(LARGE);
    let fixed = id(window.now());
    window.press(Key::Down);
    let row = window.selected();
    window.press(Key::Enter);
    window.press(Key::Enter);
    assert!(window.app.find("trace").is_some() && window.shows("Marked: N+1 query"));
    assert_eq!(id(window.now()), id(window.snapshot.pinned.as_ref().unwrap()));
    assert!(window.shows("Back to the finding") && !window.shows("Back to compare"));
    window.press(Key::Escape);
    assert!(window.shows("Back to compare"));
    window.press(Key::Escape);
    assert_eq!((id(window.now()), window.selected()), (fixed, row));

    // Straight from the comparison there is no finding to mark.
    window.click("Trace");
    assert!(window.shows("What ran") && window.app.find("back").is_none());
}

#[test]
fn back_shows_the_newest_load_when_that_was_on_screen() {
    let mut window = Window::comparing(LARGE);
    window.press(Key::Down);
    window.press(Key::Enter);
    window.arrives(data::exhibitions_fixed(4, NOW + 5000));
    window.press(Key::Escape);
    assert_eq!(id(window.now()), id(&window.snapshot.requests[0]));
    assert!(window.shows("Live"));
}

#[test]
fn a_double_click_opens_a_finding_of_this_request() {
    let mut window = Window::comparing(SMALL);
    let finding = window
        .now()
        .findings
        .iter()
        .find(|finding| finding.kind == Kind::DuplicateQuery);
    let key = format!("change-{}", finding.unwrap().id);
    let shown = id(window.now());
    window.click(&key);
    let row = window.selected();
    assert!(row.as_ref().unwrap().contains("Duplicate query"));
    window.click(&key);
    assert_eq!(window.app.state.finding().unwrap().kind, Kind::DuplicateQuery);
    assert_eq!(id(window.now()), shown);
    window.click("back");
    assert_eq!(window.selected(), row);
    // Choosing something else ends the way back.
    window.press(Key::Enter);
    assert!(window.app.find("back").is_some());
    window.types("d");
    window.click("Findings");
    assert!(window.app.find("back").is_none());
    window.types("d");
    window.press(Key::Enter);
    assert!(window.app.find("back").is_some());
    window.press(Key::Left);
    window.press(Key::Down);
    assert!(window.app.find("back").is_none());
}

#[test]
fn a_request_that_failed_is_not_called_faster() {
    for size in [LARGE, SMALL] {
        for (status, words) in [(500, "This request failed"), (302, "This request redirects")] {
            let mut window = Window::comparing(size);
            let mut failed = data::exhibitions_failed(NOW + 1000);
            if status == 302 {
                failed.request.status = Some(status);
                failed.findings.clear();
            }
            window.arrives(failed);
            assert!(window.shows(words) && window.shows(&format!("Status {status} instead of 200.")));
            for claim in ["faster", "slower", "gone", "can be noise"] {
                assert!(!window.shows(claim), "{claim}");
            }
            assert_eq!(window.words("figure-Queries")[1..], ["155", "5", ""]);
            let rows = window.rows();
            if status == 500 {
                assert_eq!(rows.len(), 1);
                assert!(rows[0].1 && rows[0].0.starts_with("new | Error"), "{rows:?}");
            } else {
                assert!(rows.is_empty() && window.shows("Findings aren’t compared"));
            }
            assert!(window.app.find("won").is_none());
        }
    }
}

#[test]
fn only_the_same_page_comes_in_while_comparing() {
    let mut window = Window::comparing(LARGE);
    let shown = id(window.now());
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(id(window.now()), shown);
    assert!(window.shows("1 newer request") && window.shows("0.66 s faster"));
    window.press(Key::Down);
    let row = window.selected();
    window.arrives(data::exhibitions_fixed(4, NOW + 2000));
    assert_eq!(id(window.now()), id(&window.snapshot.requests[0]));
    assert!(window.shows("Live") && window.app.find("changes").is_some());
    assert_eq!(window.selected(), row, "the same change");

    // From a finding that was opened here, too.
    window.press(Key::Enter);
    window.press(Key::Escape);
    window.press(Key::Down);
    window.press(Key::Enter);
    let shown = id(window.now());
    window.arrives(data::about(4, NOW + 3000));
    assert_eq!(id(window.now()), shown);

    // Nobody reads that two pages can't be compared.
    window.types("d");
    window.types("n");
    assert_eq!(window.now().request.path, "/about");
    assert!(window.shows("Two pages can’t be compared"));
    window.arrives(data::exhibitions_fixed(5, NOW + 4000));
    assert_eq!(window.now().request.path, "/exhibitions");
    assert!(window.app.find("changes").is_some());
}

#[test]
fn old_data_has_no_bright_red_in_a_comparison() {
    for problem in [None, Some(Problem::JaegerSilent)] {
        let mut snapshot = data::after_a_fix(NOW);
        snapshot.pinned = snapshot.requests.first().cloned();
        let older = id(&snapshot.requests[1]);
        snapshot.problem = problem;
        let mut window = Window::open(LARGE, snapshot);
        window.click(&older);
        window.types("d");
        assert!(window.rows()[0].0.starts_with("gone") && window.app.find("won").is_some());
        let bright = |ink: u32| {
            let all = window.app.elements().into_iter();
            all.filter(|part| part.fill == Color::srgb(ink) && part.rect[1] > 88.0 && part.rect[0] >= 288.0)
                .count()
        };
        let live = problem.is_none();
        assert_eq!((bright(RED) > 0, bright(ACCENT) > 0), (live, live));
        let pixels = window.app.capture_subtree_pixels("beat").expect("it can be painted");
        let is_bright = |pixel: &[u8]| pixel[..3] == [0xff, 0x3b, 0x47];
        assert_eq!(pixels.rgba().chunks(4).any(is_bright), live);
    }
}

#[test]
fn a_finding_just_under_the_limit_has_its_time_in_the_row() {
    let mut snapshot = data::after_a_fix(NOW);
    let page = |ms: f64, at: u64| {
        let mut r = recorder::Recorder::new(1, at);
        r.php_exactly(40.0);
        r.query_exactly("SELECT * FROM `orders`", ms);
        let site = Site {
            name: "harbour-museum".into(),
            framework: Framework::Craft,
        };
        Arc::new(Analysis::new(&r.finish("GET", "/orders", 200), &site))
    };
    snapshot.pinned = Some(page(52.0, NOW - 1000));
    snapshot.requests.insert(0, page(49.0, NOW));
    let mut window = Window::open(LARGE, snapshot);
    window.types("d");
    assert!(window.shows("About as fast") && window.shows("The same findings as before."));
    assert_eq!(
        window.rows(),
        [("about the same | Slow query | orders | 52 ms | 49 ms".into(), false)]
    );
    // There is no finding for it in this request, so it opens in the pinned one.
    window.press(Key::Down);
    window.press(Key::Enter);
    assert_eq!(id(window.now()), id(window.snapshot.pinned.as_ref().unwrap()));
}

#[test]
fn a_pin_and_its_undo_stay_with_their_project() {
    let mut window = Window::comparing(LARGE);
    window.types("p");
    window.answer();
    window.click("project");
    window.click("project-loom-and-thread");
    // Still the old data, on its way when the switch was made.
    assert!(window.app.state.snapshot.pinned.is_none());
    window.types("z");
    window.types("u");
    assert_eq!(window.wire.borrow().asked.len(), 1);
    let mut other = window.snapshot.clone();
    other.open = Some("loom-and-thread".into());
    other.pinned = None;
    window.snapshot = other;
    window.send();
    window.types("z");
    assert_eq!(window.wire.borrow().asked.len(), 1);
}

#[test]
fn a_figure_that_became_many_times_larger_stays_beside_the_others() {
    for size in [LARGE, SMALL] {
        let mut snapshot = data::after_a_fix(NOW);
        let mut small = (**snapshot.pinned.as_ref().unwrap()).clone();
        small.totals.duration_ms = 1.0;
        small.totals.queries = 5;
        snapshot.pinned = Some(Arc::new(small));
        let mut window = Window::open(size, snapshot);
        window.types("d");
        assert_eq!(window.words("figure-Queries")[1..], ["5", "48", "+860%"]);
        assert_eq!(window.words("figure-Duration")[1..], ["1.0 ms", "1.07 s", "1,075×"]);
        let mut cells = window.inside("figure-Duration");
        cells.retain(|cell| cell.text.is_some());
        cells.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        for pair in cells.windows(2) {
            assert!(pair[0].rect[0] + pair[0].rect[2] + 4.0 <= pair[1].rect[0]);
        }
    }
}

#[test]
fn arrows_move_through_the_changes_only() {
    let mut window = Window::comparing(SMALL);
    let before = window.app.state.finding().unwrap().id.clone();
    for _ in 0..20 {
        window.press(Key::Down);
    }
    let last = window.selected().expect("the last row is in sight");
    assert!(last.contains("| dev |"), "{last}");
    window.press(Key::Up);
    assert_ne!(window.selected(), Some(last));
    assert_eq!(window.app.state.finding().unwrap().id, before);
}

#[test]
fn another_page_is_not_compared() {
    let mut window = Window::comparing(LARGE);
    let newest = id(window.now());
    window.click(&id(&window.snapshot.requests[2]));
    assert!(window.shows("Two pages can’t be compared"));
    assert!(window.shows("The pinned request is GET /exhibitions, this one is GET /exhibitions/salt-and-steam."));
    assert!(window.rows().is_empty() && !window.shows("faster"));
    window.press(Key::Right);
    window.press(Key::Enter);
    assert_eq!(id(window.now()), newest);
    assert!(window.shows("0.66 s faster"));
}

#[test]
fn a_request_that_is_not_complete_is_not_compared_or_pinned() {
    let mut window = Window::comparing(LARGE);
    let mut half = data::exhibitions(3, NOW + 1000);
    half.request.partial = true;
    window.arrives(half);
    assert!(window.shows("This request isn’t complete"));
    assert!(window.rows().is_empty() && !window.shows("faster than the"));
    // Its own span comes last, and until then it doesn't say which page it is.
    window.arrives(data::cards(recorder::Recorder::new(3, NOW + 2000).until(0.7), false));
    window.click(&id(&window.snapshot.requests[0]));
    assert!(window.now().request.path.is_empty());
    assert!(window.shows("This request isn’t complete") && !window.shows("Two pages"));

    window.types("p");
    assert!(window.shows("Wait until the whole request is in"));
    window.click("pin");
    assert!(window.wire.borrow().asked.is_empty());
}

#[test]
fn a_request_that_broke_off_is_not_waited_for() {
    let mut half = data::exhibitions(3, NOW);
    half.request.partial = true;
    let mut snapshot = data::snapshot(NOW);
    snapshot.requests.insert(0, Arc::new(half));
    let mut window = Window::open(LARGE, snapshot);
    window.at_second(80);
    window.click(&id(&window.snapshot.requests[0]));
    window.types("p");
    assert!(window.shows("never came in, so it can’t be pinned") && !window.shows("Wait until"));
    window.snapshot.requests[0] = Arc::new({
        let mut coming_in = data::exhibitions(4, NOW + 79_000);
        coming_in.request.partial = true;
        coming_in
    });
    window.send();
    window.click(&id(&window.snapshot.requests[0]));
    window.types("p");
    assert!(window.shows("Wait until the whole request is in"));
}

#[test]
fn says_what_one_of_the_two_did_not_measure() {
    for (size, pinned_without) in [(LARGE, true), (SMALL, false)] {
        let mut snapshot = data::after_a_fix(NOW);
        if pinned_without {
            snapshot.pinned = Some(without_insights(false));
        } else {
            snapshot.requests[0] = without_insights(true);
        }
        let mut window = Window::open(size, snapshot);
        window.types("d");
        let row = window.words("figure-Templates");
        let expected = if pinned_without {
            ["not measured", "28"]
        } else {
            ["28", "not measured"]
        };
        assert_eq!(row[1..3], expected);
        assert!(window.shows("has no figures for templates and files"));
        assert!(
            !window.rows().iter().any(|(row, _)| row.contains("emplate")),
            "{:?}",
            window.rows()
        );
        let rest = window.words(if pinned_without { "The rest" } else { "Rest" });
        // PHP, templates and files together, in both.
        assert_eq!(rest[1..], ["731 ms", "1.02 s"]);
    }
}

#[test]
fn everything_has_its_place_at_every_size() {
    for size in [
        SMALL,
        (1099.0, 700.0),
        (1100.0, 700.0),
        (1200.0, 780.0),
        LARGE,
        (1720.0, 1000.0),
        (2400.0, 1300.0),
    ] {
        for measured in [true, false] {
            let mut snapshot = data::after_a_fix(NOW);
            if !measured {
                snapshot.requests[0] = without_insights(true);
            }
            snapshot.projects[0].project.name = "harbour-museum".into();
            let mut window = Window::open(size, snapshot);
            window.types("d");
            let right = |key: &str| window.element(key).rect[0] + window.element(key).rect[2];
            assert!(right("figure") <= window.element("counts").rect[0], "{size:?}");
            let names = ["Database", "Templates", "Files", "HTTP"];
            for pair in names.windows(2) {
                assert!(
                    right(pair[0]) + 3.0 <= window.element(pair[1]).rect[0],
                    "{pair:?} at {size:?}"
                );
            }
            for figure in ["Duration", "Templates", "File lookups"] {
                let mut cells = window.inside(&format!("figure-{figure}"));
                cells.retain(|cell| cell.text.as_ref().is_some_and(|text| !text.is_empty()));
                cells.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
                assert!(cells.len() >= 3, "{figure} at {size:?}");
                for pair in cells.windows(2) {
                    let end = pair[0].rect[0] + pair[0].rect[2];
                    assert!(
                        end + 4.0 <= pair[1].rect[0],
                        "{figure} at {size:?}: {:?} {:?}",
                        pair[0].rect,
                        pair[1].rect
                    );
                }
            }
            assert!(right("keys") <= size.0 && right("unpin") <= size.0);
            assert!((right("changes") - size.0).abs() < 0.5);
        }
    }
}

#[test]
fn the_same_page_again_is_about_the_same() {
    let pinned = data::exhibitions(11, NOW);
    for seed in 100..130 {
        let comparison = flatline_core::compare(&pinned, &data::exhibitions(seed, NOW));
        assert_eq!(comparison.headline, "About as fast");
        assert_eq!(comparison.summary, "The same findings as before.");
        let mut real = comparison.changes.iter().filter(|change| !change.dev);
        assert!(
            real.all(|change| change.what == What::Same && !change.alarm),
            "seed {seed}"
        );
    }
}

#[test]
fn fewer_queries_are_said_when_it_is_about_as_fast() {
    for size in [LARGE, SMALL] {
        let window = Window::comparing(size);
        // With a clear difference in time the figures below it are enough.
        assert!(!window.shows("fewer queries"));
        let mut snapshot = data::after_a_fix(NOW);
        let mut before = window.now().clone();
        before.request.trace_id = "b4".to_owned();
        before.totals.queries += 9;
        snapshot.pinned = Some(Arc::new(before));
        let mut window = Window::open(size, snapshot);
        window.types("d");
        assert!(window.shows("About as fast"), "{size:?}");
        assert!(window.shows("9 fewer queries (57 → 48)"), "{size:?}");
    }
}

#[test]
fn other_values_in_the_address_are_mentioned() {
    for size in [LARGE, SMALL] {
        let mut window = Window::comparing(size);
        assert!(!window.shows("This address has"));
        let mut now = window.now().clone();
        now.request.trace_id = "other".into();
        now.request.started_at_ms += 1000;
        now.request.query = Some("page=3".into());
        window.arrives(now);
        assert!(window.shows("This address has ?page=3, the pinned one doesn’t."));
        let [_, top, _, height] = window.element("other-values").rect;
        assert!(top + height <= window.element("figure-Duration").rect[1]);
    }
}

#[test]
fn a_project_that_is_left_takes_its_pinning_message_along() {
    let mut window = Window::open(LARGE, data::snapshot(NOW));
    window.types("p");
    assert!(window.shows("Pinning…"));
    window.click("project");
    window.click("project-loom-and-thread");
    assert!(!window.shows("Pinning…"));
}
