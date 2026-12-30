//! What the window does with new data, keys and the pointer, on made-up data and without a window.

#[path = "../examples/demo/data.rs"]
mod data;
#[path = "../examples/demo/recorder.rs"]
mod recorder;
#[path = "../examples/demo/sql.rs"]
mod sql;
#[path = "../examples/demo/states.rs"]
mod states;

#[path = "window/address.rs"]
mod address;
#[path = "window/command.rs"]
mod command;
#[path = "window/controls.rs"]
mod controls;
#[path = "window/following.rs"]
mod following;
#[path = "window/held.rs"]
mod held;
#[path = "window/in_the_way.rs"]
mod in_the_way;
#[path = "window/media.rs"]
mod media;
#[path = "window/part.rs"]
mod part;
#[path = "window/too_large.rs"]
mod too_large;
#[path = "window/trace.rs"]
mod trace;
#[path = "window/update.rs"]
mod update;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use flatline_core::{Analysis, Framework, Kind, Site, texts};
use flatline_ui::{Leave, Snapshot, Source, State, Update, Waker};
use rune::{Color, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

/// When the made-up requests were made, in milliseconds since 1970.
const NOW: u64 = 1_790_000_000_000;

#[derive(Default)]
struct Wire {
    news: Option<Snapshot>,
    opened: Vec<String>,
    /// The trace IDs that had to be pinned, and `None` for none.
    pins: Vec<Option<String>>,
    update: Update,
    /// How often the newer version was asked for.
    installs: usize,
    leave: Option<Leave>,
    /// How long ago a key was pressed that the window didn't get.
    last_key: Option<std::time::Duration>,
}

struct Hand(Rc<RefCell<Wire>>);

impl Source for Hand {
    fn start(&mut self, _: Waker) {}

    fn latest(&mut self) -> Option<Snapshot> {
        self.0.borrow_mut().news.take()
    }

    fn open(&mut self, project: &str) {
        self.0.borrow_mut().opened.push(project.to_owned());
    }

    fn pin(&mut self, _: &str, trace_id: Option<&str>, _: Option<&str>) {
        self.0.borrow_mut().pins.push(trace_id.map(str::to_owned));
    }

    fn update(&mut self) -> Update {
        self.0.borrow().update.clone()
    }

    fn install(&mut self) {
        self.0.borrow_mut().installs += 1;
    }

    fn last_key(&mut self) -> Option<std::time::Duration> {
        self.0.borrow().last_key
    }

    fn leave(&mut self) -> Option<Leave> {
        self.0.borrow_mut().leave.take()
    }
}

struct Window {
    app: Runtime<State>,
    wire: Rc<RefCell<Wire>>,
    snapshot: Snapshot,
}

impl Window {
    /// With the line of the first request drawn.
    fn open(size: (f32, f32)) -> Self {
        let mut window = Self::just_opened(size);
        window.wait(1.2);
        window
    }

    fn just_opened(size: (f32, f32)) -> Self {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let app = flatline_ui::app(Hand(wire.clone())).headless_runtime(size, Env::new(true, 2.0));
        let mut window = Self {
            app,
            wire,
            snapshot: data::snapshot(NOW),
        };
        window.send();
        window
    }

    fn send(&mut self) {
        self.wire.borrow_mut().news = Some(self.snapshot.clone());
        self.app.frame(0.0);
        self.app.frame(0.0);
    }

    fn arrives(&mut self, analysis: Analysis) {
        self.snapshot.requests.insert(0, Arc::new(analysis));
        self.send();
    }

    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 30.0) as usize {
            self.app.frame(1.0 / 30.0);
        }
    }

    fn press(&mut self, key: Key) {
        self.app.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn types(&mut self, text: &str) {
        for letter in text.chars() {
            self.press(Key::Text(letter.to_string()));
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.app.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        self.app.pointer_move(x, y);
        self.app.pointer_down(x, y);
        self.app.pointer_up(x, y);
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    /// On the clock on the wall, which messages go by.
    fn seconds_pass(&mut self, seconds: u64) {
        self.app.advance_wall_time(std::time::Duration::from_secs(seconds));
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    /// What was copied, once the window heard that it worked.
    fn copied(&mut self) -> Option<String> {
        let copy = self.app.take_copy_request()?;
        self.app.complete_copy(copy.id()?, Ok(()));
        self.app.frame(0.02);
        self.app.frame(0.02);
        Some(copy.content().text().to_owned())
    }

    fn path(&self) -> &str {
        &self.app.state.analysis().expect("a request is open").request.path
    }

    /// The trace ID of the request that is shown.
    fn on_screen(&self) -> String {
        self.app
            .state
            .analysis()
            .expect("a request is open")
            .request
            .trace_id
            .clone()
    }

    fn kind(&self) -> Kind {
        self.app.state.finding().expect("a finding is selected").kind
    }

    fn id_of(&self, kind: Kind) -> String {
        let analysis = self.app.state.analysis().expect("a request is open");
        let finding = analysis.findings.iter().find(|finding| finding.kind == kind);
        finding.expect("there is one").id.clone()
    }

    fn trace_id(&self, i: usize) -> String {
        self.snapshot.requests[i].request.trace_id.clone()
    }

    fn shows(&self, words: &str) -> bool {
        let mut elements = self.app.elements().into_iter();
        elements.any(|element| {
            element
                .text
                .is_some_and(|text| text.replace('\u{a0}', " ").contains(words))
        })
    }

    /// The words that stand completely inside this element, from top to bottom.
    fn words_in(&self, key: &str) -> Vec<String> {
        let mut inside: Vec<ElementInfo> = self.inside(key).filter(|element| element.text.is_some()).collect();
        inside.sort_by(|a, b| (a.rect[1], a.rect[0]).partial_cmp(&(b.rect[1], b.rect[0])).unwrap());
        let words = inside.into_iter().filter_map(|element| element.text);
        words.map(|text| text.replace('\u{a0}', " ")).collect()
    }

    /// The boxes of this colour inside this element.
    fn boxes_in(&self, key: &str, colour: u32) -> Vec<[f32; 4]> {
        let filled = self.inside(key).filter(|element| element.fill == Color::srgb(colour));
        filled.map(|element| element.rect).collect()
    }

    fn inside(&self, key: &str) -> impl Iterator<Item = ElementInfo> {
        let [x, y, width, height] = self.rect(key);
        self.app.elements().into_iter().filter(move |element| {
            let [left, top, w, h] = element.rect;
            left >= x - 0.5 && top >= y - 3.5 && left + w <= x + width + 0.5 && top + h <= y + height + 0.5
        })
    }

    /// The colours along a horizontal line through the heartbeat, one per point.
    fn beat_at(&mut self, y: f32) -> Vec<u32> {
        let pixels = self.app.capture_subtree_pixels("beat").expect("it can be painted");
        let (width, rgba) = (pixels.size().0 as usize, pixels.rgba());
        let row = &rgba[(y * 2.0) as usize * width * 4..][..width * 4];
        let colour = |p: &[u8]| u32::from_be_bytes([0, p[0], p[1], p[2]]);
        row.chunks(8).map(colour).collect()
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        let mut elements = self.app.elements().into_iter();
        let element = elements.find(|element| element.key.as_deref() == Some(key));
        element.unwrap_or_else(|| panic!("{key} is on screen")).rect
    }
}

const LARGE: (f32, f32) = (1440.0, 900.0);
const SMALL: (f32, f32) = (900.0, 600.0);

/// For what depends on how long ago something was.
fn now_ms() -> u64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64
}

fn same_page(seconds_later: u64) -> Analysis {
    data::exhibitions(99, NOW + seconds_later * 1000)
}

#[test]
fn opens_the_newest_page_and_draws_its_line_once() {
    let mut window = Window::just_opened(LARGE);
    assert_eq!((window.path(), window.kind()), ("/exhibitions", Kind::NPlusOne));
    // The words above and in the line come when it is complete.
    assert!(!window.shows("waiting"));
    window.wait(1.2);
    assert!(window.shows("waiting"));
    window.send();
    assert!(window.shows("waiting"), "old news doesn't draw it again");
    window.arrives(same_page(5));
    assert!(!window.shows("waiting"), "a new request does");
}

#[test]
fn follows_new_pages_until_an_older_one_is_selected() {
    let mut window = Window::open(LARGE);
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.path(), "/about");
    assert!(window.shows("No findings"));

    window.click(&window.trace_id(2));
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");
    window.arrives(same_page(2));
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");

    window.click(&window.trace_id(0));
    window.arrives(data::about(4, NOW + 3000));
    assert_eq!(window.path(), "/about");
}

#[test]
fn pages_that_differ_in_their_query_can_be_told_apart() {
    let mut window = Window::open(LARGE);
    for (second, query) in [(5, "page=2"), (9, "page=3&token=***")] {
        let mut page = same_page(second);
        page.request.query = Some(query.into());
        window.arrives(page);
    }
    assert!(
        window
            .words_in("toolbar")
            .contains(&"/exhibitions?page=3&token=***".to_owned())
    );
    let row = window.trace_id(1);
    assert!(window.words_in(&row).contains(&"/exhibitions?page=2".to_owned()));
    window.press(Key::Text("t".into()));
    assert!(window.shows("GET /exhibitions?page=3"));

    window.press(Key::Text("/".into()));
    window.types("page=2");
    assert!(window.app.find(&row).is_some() && window.app.find(&window.trace_id(0)).is_none());
}

#[test]
fn work_in_the_background_is_only_listed() {
    let mut window = Window::open(LARGE);
    let mut queue = data::about(3, NOW + 1000);
    queue.request.path = "/actions/queue/run".into();
    queue.request.page_load = false;
    window.arrives(queue);
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.app.find(&window.trace_id(0)).is_some());
    // The page on screen isn't the first in the list, but it still is the newest page.
    window.click(&window.trace_id(1));
    window.arrives(data::about(4, NOW + 2000));
    assert_eq!(window.path(), "/about");
}

#[test]
fn stays_on_the_picked_finding_when_the_same_page_comes_again() {
    let mut window = Window::open(LARGE);
    window.click(&window.id_of(Kind::SlowQuery));
    window.arrives(same_page(5));
    assert_eq!(window.kind(), Kind::SlowQuery);
    window.arrives(data::about(3, NOW + 9000));
    window.click("newest");
    window.arrives(same_page(12));
    assert_eq!(window.kind(), Kind::NPlusOne);
}

#[test]
fn a_trace_that_grows_keeps_its_place() {
    let mut window = Window::open(LARGE);
    let whole = data::exhibitions(99, now_ms());
    let mut half = whole.clone();
    half.request.partial = true;
    window.arrives(half);
    assert!(window.shows("Still coming in"));
    window.wait(1.2);
    window.snapshot.requests[0] = Arc::new(whole);
    window.send();
    assert!(
        window.shows("Live") && window.shows("waiting"),
        "complete, and not drawn again"
    );
}

#[test]
fn arrow_keys_move_through_findings_and_requests() {
    let mut window = Window::open(LARGE);
    window.press(Key::Down);
    assert_eq!(window.kind(), Kind::TemplateRenderedOften);
    window.press(Key::Up);
    window.press(Key::Up);
    assert_eq!(window.kind(), Kind::NPlusOne);

    window.press(Key::Left);
    window.press(Key::Down);
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");
    window.press(Key::Right);
    window.press(Key::Down);
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");
}

#[test]
fn the_list_scrolls_along_with_the_arrow_keys() {
    let mut window = Window::open(SMALL);
    let last = window.id_of(Kind::FailedHttpCall);
    let below = |window: &Window| window.rect(&last)[1] + window.rect(&last)[3] > SMALL.1;
    assert!(below(&window));
    for _ in 0..12 {
        window.press(Key::Down);
    }
    assert_eq!(window.kind(), Kind::FailedHttpCall);
    assert!(!below(&window));
}

#[test]
fn the_pointer_tells_what_ran_and_a_click_selects_it() {
    let mut window = Window::open(LARGE);
    let [x, y, width, _] = window.rect("beat");
    let over_cards = x + width * 0.7;
    window.app.pointer_move(over_cards, y + 100.0);
    window.app.frame(0.02);
    window.app.frame(0.02);
    assert!(window.app.find("beat-tip").is_some());
    assert!(window.shows("in exhibitions/_index.twig") || window.shows("in _components/exhibition-card.twig"));

    // The next finding at the same moment.
    let click = |window: &mut Window, x: f32| {
        window.app.pointer_move(x, y + 100.0);
        window.app.pointer_down(x, y + 100.0);
        window.app.pointer_up(x, y + 100.0);
        window.app.frame(0.02);
        window.app.frame(0.02);
    };
    click(&mut window, over_cards);
    assert_eq!(window.kind(), Kind::TemplateRenderedOften);
    click(&mut window, x + width * 0.17);
    assert_eq!(window.kind(), Kind::SlowQuery);

    window.app.pointer_move(x - 200.0, y + 400.0);
    window.app.frame(0.02);
    window.app.frame(0.02);
    assert!(window.app.find("beat-tip").is_none());
}

#[test]
fn the_filter_narrows_the_list_and_escape_ends_it() {
    let mut window = Window::open(LARGE);
    window.types("/WHATS");
    assert!(window.app.find(&window.trace_id(3)).is_some());
    assert!(window.app.find(&window.trace_id(0)).is_none());
    assert_eq!(window.path(), "/exhibitions", "filtering selects nothing");
    window.press(Key::Escape);
    assert!(window.app.find(&window.trace_id(0)).is_some());
    let mut capitals = data::about(8, NOW + 1000);
    capitals.request.path = "/News/Opening-Night".into();
    window.arrives(capitals);
    window.types("news/open");
    assert!(window.app.find(&window.trace_id(0)).is_some());
    window.press(Key::Escape);

    assert!(window.app.has_focus());
    window.types("collection");
    window.press(Key::Enter);
    assert_eq!(window.path(), "/collection");
    assert!(!window.app.has_focus());
}

#[test]
fn the_menu_asks_for_another_project() {
    let mut window = Window::open(LARGE);
    window.press(Key::Text("s".into()));
    assert!(window.shows("tracing is off") && window.shows("no add-on"));
    window.press(Key::Down);
    window.press(Key::Enter);
    assert!(window.app.find("menu").is_none());
    window.click("project");
    window.click("project-tide-tables");
    assert_eq!(window.wire.borrow().opened, ["loom-and-thread", "tide-tables"]);
}

#[test]
fn a_small_window_has_its_requests_in_a_drawer() {
    let mut window = Window::open(SMALL);
    assert!(window.app.find("side").is_none());
    window.click("side-button");
    assert!(window.app.find("side").is_some());
    window.click(&window.trace_id(1));
    assert_eq!(window.path(), "/exhibitions/salt-and-steam");
    assert!(window.app.find("side").is_none());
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
        let mut window = Window::open(size);
        let long = "/a-very-long-path/that-goes-on/".repeat(6);
        let mut analysis = same_page(5);
        analysis.request.path.clone_from(&long);
        window.arrives(analysis);
        window.wait(1.2);
        let right = |key: &str| window.rect(key)[0] + window.rect(key)[2];
        assert!(right("keys") <= size.0 && right("beat") <= size.0 + 0.5, "{size:?}");
        assert!(right("figure") <= window.rect("counts")[0], "{size:?}");
        let layers = ["Database", "Templates", "Files", "HTTP"];
        let left = layers.map(|key| (right(key), key));
        let next = ["Templates", "Files", "HTTP"].map(|key| window.rect(key)[0]);
        for ((right, key), next) in left.iter().zip(next) {
            assert!(*right <= next, "{key} at {size:?}: {right} {next}");
        }
        let detail = format!("detail-{}", window.id_of(Kind::NPlusOne));
        assert_eq!(right("findings") + 1.0, window.rect(&detail)[0], "{size:?}");
        assert!((right(&detail) - size.0).abs() < 0.5, "{size:?}");
    }
}

#[test]
fn shows_the_whole_statement_when_asked() {
    let mut window = Window::open(LARGE);
    assert!(window.shows("SELECT … (9 columns)"));
    window.click("whole");
    assert!(!window.shows("(9 columns)") && window.shows("`elements`.`canonicalId`"));
}

const RED: u32 = 0xc30f23;
const ACCENT: u32 = 0xff3b47;
const SECOND: u32 = 0xd9b3a8;
const DIM: u32 = 0x8c2430;

#[test]
fn the_figures_are_those_of_the_request() {
    let window = Window::open(LARGE);
    assert_eq!(window.words_in("figure"), ["1.73", "s"]);
    let mut counts = window.words_in("counts");
    counts.sort();
    let expected = [
        "155",
        "185",
        "28",
        "432",
        "84",
        "file lookups",
        "kB",
        "queries",
        "spans",
        "templates",
    ];
    assert_eq!(counts, expected);
    let layers = ["Database", "Templates", "Files", "HTTP", "PHP/other"];
    let shown = layers.map(|layer| window.words_in(layer)[1..].join(" "));
    assert_eq!(
        shown,
        ["41% 709 ms", "38% 670 ms", "11% 184 ms", "<1% 2.0 ms", "10% 169 ms"]
    );
    // Two that only happen in development aren't counted.
    assert_eq!(window.words_in("Findings"), ["Findings", "7"]);
    let toolbar = window.words_in("toolbar");
    assert!(
        ["GET", "/exhibitions", "200"]
            .iter()
            .all(|words| toolbar.iter().any(|shown| shown == words))
    );

    // The bar of a request is as long as its part of the slowest one.
    let bar = |i: usize, colour: u32| window.boxes_in(&window.trace_id(i), colour)[0][2];
    let whole = bar(5, DIM);
    assert!((bar(0, ACCENT) / whole - 1.73 / 4.61).abs() < 0.01 && (bar(2, DIM) / whole - 0.154 / 4.61).abs() < 0.01);
    let row = window.words_in(&window.trace_id(5));
    for words in ["/collection", "4.61 s", "GET", "200", "1,246 queries", "6 findings"] {
        assert!(row.iter().any(|shown| shown == words), "{words} in {row:?}");
    }
}

#[test]
fn a_drip_is_as_long_as_the_share_of_its_layer() {
    let window = Window::open(LARGE);
    let analysis = window.app.state.analysis().unwrap();
    let times: Vec<f32> = analysis
        .layers
        .iter()
        .map(|layer| layer.time.unwrap().ms as f32)
        .collect();
    let red = window
        .app
        .elements()
        .into_iter()
        .filter(|element| element.fill == Color::srgb(ACCENT));
    let mut drips: Vec<[f32; 4]> = red.map(|element| element.rect).collect();
    drips.retain(|drip| drip[2] == 6.0);
    drips.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let long: Vec<f32> = drips.iter().map(|drip| drip[3] - 3.0).collect();
    assert_eq!(long.len(), 5);
    // The first layer took most time here.
    for (time, drip) in times.iter().zip(&long).filter(|(_, drip)| **drip > 3.0) {
        assert!(
            (drip / long[0] - time / times[0]).abs() < 0.02,
            "{time} ms is {drip} long"
        );
    }
}

#[test]
fn red_is_for_what_needs_attention_only() {
    let mut window = Window::open(LARGE);
    let mut missing = same_page(5);
    missing.request.status = Some(404);
    window.arrives(missing);
    window.wait(1.2);
    let analysis = window.app.state.analysis().unwrap().clone();
    assert!(analysis.findings.iter().any(|finding| finding.alarm));
    for finding in &analysis.findings {
        let red = window.boxes_in(&finding.id, RED).len();
        assert_eq!(red, usize::from(finding.alarm), "{:?}", finding.kind);
    }
    let red_requests = (0..8).filter(|i| !window.boxes_in(&window.trace_id(*i), RED).is_empty());
    assert_eq!(red_requests.collect::<Vec<_>>(), [0, 5], "404 and 500");
    assert_eq!(window.boxes_in("toolbar", RED).len(), 1);
}

#[test]
fn the_list_and_the_detail_say_the_same_as_the_finding() {
    let window = Window::open(LARGE);
    let analysis = window.app.state.analysis().unwrap().clone();
    for finding in &analysis.findings {
        let grouped = analysis.groups.iter().any(|group| {
            let mut members = group.findings.iter().map(|i| &analysis.findings[*i].id);
            members.any(|id| *id == finding.id)
        });
        let (count, cost) = if grouped {
            (finding.count_in_place, finding.cost_in_place_ms)
        } else {
            (finding.count, finding.cost_ms)
        };
        let row = window.words_in(&finding.id);
        assert!(
            row.contains(&finding.kind.label().to_owned()) && row.contains(&texts::time(cost)),
            "{row:?}"
        );
        assert_eq!(row.contains(&format!("{}×", texts::count(count))), count > 1, "{row:?}");
    }
    let detail = window.words_in(&format!("detail-{}", window.id_of(Kind::NPlusOne)));
    for words in [
        "N+1 query",
        "419 ms",
        "24% of the request",
        "110 times",
        "3.8 ms each",
        "5.8 ms each, 128 ms together",
    ] {
        assert!(detail.iter().any(|shown| shown == words), "{words} in {detail:?}");
    }
}

#[test]
fn rows_of_a_group_add_up_to_its_total() {
    let mut window = Window::open(LARGE);
    let group = window.app.state.analysis().unwrap().groups[0].clone();
    let head = format!("group-{}", group.template);
    assert!(window.words_in(&head).contains(&texts::percent(group.share)));
    let [track, bar] = [0x47171b, ACCENT].map(|colour| window.boxes_in(&head, colour)[0][2]);
    assert!((bar / track - group.share as f32).abs() < 0.02, "{bar} of {track}");
    let lookups = window.id_of(Kind::ManyFileLookups);
    assert!(window.words_in(&lookups).contains(&"418×".to_owned()));
    window.click(&lookups);
    let detail = window.words_in(&format!("detail-{lookups}"));
    assert!(
        detail.contains(&"418 in this template, 183 ms".to_owned()),
        "{detail:?}"
    );
}

#[test]
fn the_line_marks_what_is_selected_and_what_is_under_the_pointer() {
    let mut window = Window::open(LARGE);
    let marks = |colours: &[u32], ink: u32| -> Vec<usize> {
        let marked = colours.iter().enumerate().filter(|(_, colour)| **colour == ink);
        marked.map(|(x, _)| x).collect()
    };
    let range = |window: &Window, kind: Kind| {
        let analysis = window.app.state.analysis().unwrap();
        let finding = analysis.findings.iter().find(|finding| finding.kind == kind).unwrap();
        let width = window.rect("beat")[2];
        let x = |ms: f64| (ms / analysis.totals.duration_ms) as f32 * width;
        [x(finding.ranges[0].start_ms), x(finding.ranges.last().unwrap().end_ms)]
    };
    let close = |marks: &[usize], [from, to]: [f32; 2]| {
        assert!(
            (marks[0] as f32 - from).abs() < 4.0 && (marks[marks.len() - 1] as f32 - to).abs() < 5.0,
            "{from} {to}"
        );
    };
    // The second line of the mark, under which the brackets have only their ends.
    let y = 39.25;
    let loop_at = range(&window, Kind::NPlusOne);
    close(&marks(&window.beat_at(y), ACCENT), loop_at);

    let query = window.id_of(Kind::SlowQuery);
    let (x, top) = window.app.find(&query).unwrap();
    window.app.pointer_move(x, top);
    window.app.frame(0.02);
    window.app.frame(0.02);
    let colours = window.beat_at(y);
    close(&marks(&colours, ACCENT), loop_at);
    let [from, to] = range(&window, Kind::SlowQuery);
    let hovered = colours[from as usize + 2..to as usize - 3].iter();
    assert!(hovered.copied().all(|colour| colour == SECOND));

    window.click(&query);
    close(&marks(&window.beat_at(y), ACCENT), [from, to]);
}

#[test]
fn the_line_beats_waits_and_has_gaps_where_they_are() {
    let mut window = Window::open(LARGE);
    let id = window.trace_id(3);
    window.click(&id);
    assert_eq!(window.path(), "/whats-on");
    let (ends, width) = {
        let analysis = window.app.state.analysis().unwrap();
        let beat = &analysis.heartbeat;
        let (wait, gap) = (beat.waits[0], beat.gaps[0]);
        let part = |ms: f64| ms / analysis.totals.duration_ms;
        let ends = [wait.start_ms, wait.end_ms, gap.start_ms, gap.end_ms].map(part);
        (ends, window.rect("beat")[2])
    };
    let [wait_from, wait_to, gap_from, gap_to] = ends.map(|part| (part as f32 * width) as usize);
    let base = 239.0 - 24.0;
    let rest = base - (base - 44.0_f32) * 0.13;
    let colours = window.beat_at(rest);
    // How long the pieces of line are, in points.
    let pieces = |from: usize, to: usize, ink: u32| -> Vec<usize> {
        let inked = |colour: &u32| near(*colour, ink);
        let runs = colours[from..to].chunk_by(|a, b| inked(a) == inked(b));
        runs.filter(|run| inked(&run[0])).map(<[u32]>::len).collect()
    };
    let dashes = pieces(wait_from + 12, wait_to - 12, ACCENT);
    assert!(
        dashes.len() > 10 && dashes.iter().all(|dash| (2..=10).contains(dash)),
        "{dashes:?}"
    );
    assert!(dashes.iter().filter(|dash| **dash >= 8).count() > 10, "{dashes:?}");
    let dots = pieces(gap_from + 6, gap_to - 6, DIM);
    assert!(dots.len() > 10 && dots.iter().all(|dot| *dot <= 3), "{dots:?}");
    // The render of twelve rows, near the end, is a spike.
    let high = window.beat_at(100.0);
    assert!(high[(width * 0.9) as usize..].iter().any(|colour| near(*colour, DIM)));
    assert!(!high[..wait_from].iter().any(|colour| near(*colour, DIM)));
}

/// Almost this colour: the edges of a line are softened.
fn near(colour: u32, wanted: u32) -> bool {
    let parts = |colour: u32| colour.to_be_bytes().map(i32::from);
    parts(colour).iter().zip(parts(wanted)).all(|(a, b)| (a - b).abs() < 40)
}

#[test]
fn selecting_a_request_shows_its_line_at_once() {
    let mut window = Window::open(LARGE);
    window.click(&window.trace_id(6));
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.shows("waiting"));
}

#[test]
fn another_request_starts_at_the_top_of_its_list() {
    let below_tabs = |window: &Window| {
        let selected = window.app.state.finding().unwrap().id.clone();
        assert!(window.rect(&selected)[1] >= window.rect("findings")[1]);
    };
    let to_the_end = |window: &mut Window| {
        for _ in 0..12 {
            window.press(Key::Down);
        }
    };
    let mut window = Window::open(SMALL);
    to_the_end(&mut window);
    let (last, place) = (window.id_of(Kind::FailedHttpCall), |window: &Window, id: &str| {
        window.rect(id)[1]
    });
    let before = place(&window, &last);
    window.arrives(same_page(5));
    window.wait(0.2);
    assert_eq!(
        (window.kind(), place(&window, &last)),
        (Kind::FailedHttpCall, before),
        "the same page stays"
    );

    let mut other = same_page(9);
    other.request.path = "/other".into();
    window.arrives(other);
    window.click("newest");
    window.wait(0.2);
    assert_eq!((window.path(), window.kind()), ("/other", Kind::NPlusOne));
    below_tabs(&window);

    let mut window = Window::open((1200.0, 600.0));
    to_the_end(&mut window);
    window.click(&window.trace_id(5));
    below_tabs(&window);
}

#[test]
fn says_whether_new_requests_are_followed() {
    let mut window = Window::open(LARGE);
    assert!(window.shows("Live"));
    window.click(&window.trace_id(3));
    assert!(window.shows("3 newer requests") && !window.shows("Live"));
    window.click(&window.trace_id(0));
    assert!(window.shows("Live"));
}

#[test]
fn switching_back_before_the_other_project_is_there_works() {
    let mut window = Window::open(LARGE);
    window.types("/about");
    window.press(Key::Enter);
    window.click("project");
    window.click("project-loom-and-thread");
    assert!(window.shows("Opening loom-and-thread"));
    // Still on its way when the switch was made.
    window.send();
    assert!(window.app.state.analysis().is_none());

    window.click("project");
    window.click("project-harbour-museum");
    assert_eq!(window.wire.borrow().opened, ["loom-and-thread", "harbour-museum"]);
    let mut late = window.snapshot.clone();
    late.open = Some("loom-and-thread".into());
    window.wire.borrow_mut().news = Some(late);
    window.app.frame(0.0);
    assert!(window.app.state.analysis().is_none());
    window.send();
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.shows("waiting"), "its line doesn't draw itself again");
    assert!(
        window.app.find(&window.trace_id(0)).is_some(),
        "the filter is empty again"
    );
}

#[test]
fn the_menu_keeps_its_mark_when_a_project_starts() {
    let mut window = Window::open(LARGE);
    window.press(Key::Text("s".into()));
    window.press(Key::Down);
    let mut started = window.snapshot.projects[0].clone();
    started.project.name = "aquarium".into();
    window.snapshot.projects.insert(0, started);
    window.send();
    window.press(Key::Enter);
    assert_eq!(window.wire.borrow().opened, ["loom-and-thread"]);
}

#[test]
fn a_drawer_closes_when_the_window_grows() {
    let mut window = Window::open(SMALL);
    window.click("side-button");
    assert!(window.app.find("shade").is_some());
    for size in [LARGE, SMALL] {
        window.app.set_viewport(size, 2.0);
        window.wait(0.1);
    }
    assert!(window.app.find("side").is_none());
}

#[test]
fn a_failed_page_without_an_exception_says_so_under_its_tabs() {
    let mut window = Window::open(LARGE);
    let mut failed = recorder::Recorder::new(5, NOW + 5000);
    failed.php(28.0);
    failed.query(sql::INFO, 0.7);
    let site = Site {
        name: "harbour-museum".into(),
        framework: Framework::Craft,
    };
    window.arrives(Analysis::new(&failed.finish("GET", "/out-of-order", 500), &site));
    window.wait(1.2);
    assert_eq!(window.kind(), Kind::Error);
    let tabs = window.rect("evidence");
    let message = window.boxes_in(&format!("detail-{}", window.id_of(Kind::Error)), 0x1d090c);
    let below = message.iter().filter(|area| area[1] > tabs[1] + tabs[3] - 1.0);
    assert!(below.map(|area| area[1] - tabs[1] - tabs[3]).all(|space| space >= 9.0));
}

#[test]
fn the_time_axis_has_figures_at_every_length() {
    for (stretch, expected) in [
        (0.0005, ["0", "0.2 ms"]),
        (0.004, ["0", "1 ms"]),
        (1.0, ["0", "200 ms"]),
        (65.0, ["0", "20 s"]),
    ] {
        let mut window = Window::open(LARGE);
        let mut analysis = same_page(5);
        analysis.totals.duration_ms *= stretch;
        window.arrives(analysis);
        for words in expected {
            assert!(
                window.words_in("beat").iter().any(|shown| shown == words),
                "{words}: {:?}",
                window.words_in("beat")
            );
        }
    }
}

#[test]
fn a_path_of_wide_letters_leaves_room_for_the_time() {
    let mut window = Window::open(LARGE);
    let mut analysis = same_page(5);
    analysis.request.path = "/展覧会/塩と蒸気の歴史と港の博物館の案内".into();
    window.arrives(analysis);
    let row = window.trace_id(0);
    assert!(
        window
            .words_in(&row)
            .iter()
            .any(|words| words.starts_with("/展") && words.contains('…'))
    );
    assert!(
        window.words_in(&row).iter().any(|words| words.ends_with(" s")),
        "{:?}",
        window.words_in(&row)
    );
}

#[test]
fn says_so_when_there_is_nothing_to_show() {
    let mut window = Window::just_opened(LARGE);
    window.snapshot = Snapshot {
        problem: Some(flatline_core::Problem::DockerOff),
        ..Default::default()
    };
    window.send();
    assert!(window.shows("Docker isn’t running"));
    window.press(Key::Down);
    window.press(Key::Text("s".into()));
    window.press(Key::Text("b".into()));
    window.snapshot = data::snapshot(NOW);
    window.send();
    assert_eq!(window.path(), "/exhibitions");
}
