//! Only a part of the request, dragged out in the heartbeat.

use flatline_core::{Kind, texts};
use rune::Key;

use super::{ACCENT, DIM, LARGE, NOW, SECOND, SMALL, Window, data, same_page};

impl Window {
    /// From one place in the chart to another, as parts of its width.
    fn drags(&mut self, from: f32, to: f32) {
        self.drags_on(from, to);
        let [x, y, width, _] = self.rect("beat");
        self.app.pointer_up(x + width * to, y + 100.0);
        self.settles();
    }

    fn drags_on(&mut self, from: f32, to: f32) {
        let [x, y, width, _] = self.rect("beat");
        let y = y + 100.0;
        self.app.pointer_move(x + width * from, y);
        self.app.pointer_down(x + width * from, y);
        for step in 1..=4 {
            let at = from + (to - from) * step as f32 / 4.0;
            self.app.pointer_move(x + width * at, y);
            self.app.frame(0.02);
        }
        self.settles();
    }

    fn clicks(&mut self, at: f32, times: usize) {
        let [x, y, width, _] = self.rect("beat");
        for _ in 0..times {
            self.app.pointer_move(x + width * at, y + 100.0);
            self.app.pointer_down(x + width * at, y + 100.0);
            self.app.pointer_up(x + width * at, y + 100.0);
            self.app.frame(0.02);
        }
        self.settles();
    }

    fn settles(&mut self) {
        self.app.frame(0.02);
        self.app.frame(0.02);
    }

    fn is_whole(&self) -> bool {
        self.app.find("part").is_none()
    }

    fn lists(&self, kind: Kind) -> bool {
        self.app.find(&self.id_of(kind)).is_some()
    }
}

#[test]
fn a_drag_shows_only_that_part_and_a_double_click_all_of_it() {
    let mut window = Window::open(LARGE);
    let total = window.app.state.analysis().unwrap().totals.duration_ms;
    let axis = window.words_in("beat");
    window.drags_on(0.05, 0.25);
    let between = format!("{} to {}", texts::time(total * 0.05), texts::time(total * 0.25));
    assert!(
        window.words_in("beat-tip").contains(&between),
        "{:?}",
        window.words_in("beat-tip")
    );
    let [x, _, width, _] = window.rect("beat");
    let [from, _, wide, _] = window.rect("beat-drag");
    assert!((from - x - width * 0.05).abs() < 1.5 && (wide - width * 0.2).abs() < 1.5);
    assert!(window.is_whole(), "not before it is let go");

    window.drags(0.05, 0.25);
    assert!(window.app.find("beat-drag").is_none());
    assert!(
        window.words_in("part").contains(&between),
        "{:?}",
        window.words_in("part")
    );
    // What is selected is in it, and so is all that is listed.
    assert_eq!(window.kind(), Kind::SlowQuery);
    assert!(window.lists(Kind::SlowQuery) && !window.lists(Kind::NPlusOne));
    assert!(window.words_in("Findings").contains(&"1".to_owned()));
    assert_ne!(window.words_in("beat"), axis);
    // The query stands where it is in this part.
    let query = window.app.state.finding().unwrap().ranges[0];
    let place = |ms: f64| ((ms / total - 0.05) / 0.2) as f32 * width;
    let line = window.beat_at(39.25);
    let red: Vec<usize> = (0..line.len()).filter(|x| line[*x] == ACCENT).collect();
    assert!((red[0] as f32 - place(query.start_ms)).abs() < 3.0, "{red:?}");
    assert!((*red.last().unwrap() as f32 - place(query.end_ms).min(width)).abs() < 4.0);

    window.clicks(0.5, 2);
    assert!(window.is_whole() && window.lists(Kind::NPlusOne));
    assert_eq!(window.kind(), Kind::SlowQuery, "what was selected stays");
    assert!(window.words_in("beat").iter().any(|words| words == "1.6 s"));
}

#[test]
fn a_double_click_keeps_what_was_selected() {
    let mut window = Window::open(LARGE);
    window.drags(0.42, 0.74);
    let selected = window.app.state.finding().unwrap().id.clone();
    // A click there goes to the next one of the findings at that moment.
    window.clicks(0.6, 1);
    assert_ne!(window.app.state.finding().unwrap().id, selected);
    window.app.frame(2.0);
    let selected = window.app.state.finding().unwrap().id.clone();
    window.clicks(0.6, 2);
    assert!(window.is_whole());
    assert_eq!(window.app.state.finding().unwrap().id, selected);

    window.types("t");
    window.drags(0.25, 0.8);
    window.clicks(0.9, 1);
    assert!(window.row().contains("exhibition-card.twig"), "{}", window.row());
    window.app.frame(2.0);
    window.clicks(0.1, 1);
    assert!(!window.row().contains("exhibition-card.twig"), "{}", window.row());
    window.app.frame(0.02);
    window.clicks(0.1, 1);
    assert!(window.is_whole());
    assert!(window.row().contains("exhibition-card.twig"), "{}", window.row());
}

#[test]
fn a_part_can_be_dragged_backwards_past_the_edge_and_in_a_part() {
    let mut window = Window::open(LARGE);
    let total = window.app.state.analysis().unwrap().totals.duration_ms;
    window.drags(0.5, -0.3);
    let words = window.words_in("part");
    assert!(
        words[0].starts_with("0.0 ms to") || words[0].starts_with("0 ms to"),
        "{words:?}"
    );
    window.drags(0.5, 1.4);
    let half = format!("{} to {}", texts::time(total * 0.25), texts::time(total * 0.5));
    assert!(window.words_in("part").contains(&half), "{:?}", window.words_in("part"));

    // Down to 1 ms, and not further.
    for _ in 0..8 {
        window.drags(0.4, 0.42);
    }
    let words = window.words_in("part");
    assert!(words[0].contains(" ms to ") || words[0].contains(" s to "), "{words:?}");
    window.press(Key::Escape);
    assert!(window.is_whole());
    window.drags(-0.0, 1.0);
    assert!(window.is_whole(), "all of it is no part");
}

#[test]
fn a_click_and_a_drag_that_is_given_up_leave_the_whole_request() {
    let mut window = Window::open(LARGE);
    window.clicks(0.17, 1);
    assert_eq!(window.kind(), Kind::SlowQuery);
    window.clicks(0.7, 1);
    let first = window.kind();
    assert!(window.is_whole() && first != Kind::SlowQuery);

    window.drags_on(0.1, 0.4);
    window.press(Key::Escape);
    window.app.pointer_up(0.0, 0.0);
    window.settles();
    assert!(window.is_whole() && window.app.find("beat-drag").is_none());
    // Back to where it started.
    window.drags_on(0.1, 0.4);
    window.drags(0.1, 0.1);
    assert!(window.is_whole());
    assert_eq!(window.kind(), first, "a drag is no click");
}

#[test]
fn the_trace_has_only_the_rows_of_the_part_on_the_same_scale() {
    let mut window = Window::open((1440.0, 3000.0));
    window.types("t");
    let before = window.all_rows();
    let analysis = window.analysis();
    let total = analysis.totals.duration_ms;
    window.drags(0.25, 0.4);
    let after = window.all_rows();
    assert!(after.len() > 1 && after.len() < before.len(), "{after:?}");
    assert!(after[0].contains("GET /exhibitions"), "what is around it stays");
    let timeline = window.row_with("timeline.twig");
    let span = analysis
        .tree
        .spans
        .iter()
        .find(|span| analysis.tree.works[span.work as usize].detail.contains("timeline.twig"))
        .unwrap();
    let width = window.rect("beat")[2];
    let place = |ms: f64| ((ms / total - 0.25) / 0.15) as f32 * width;
    let [from, to] = window.bars(&timeline, DIM).expect("a bar");
    let end = place(span.start_ms + span.ms).min(width);
    assert!(
        (from - place(span.start_ms)).abs() < 2.0 && (to - end).abs() < 2.0,
        "{from} {to}"
    );

    // The same rows are back, with what was selected in the part.
    window.clicks((from + 20.0) / width, 1);
    assert!(window.row().contains("timeline.twig"), "{}", window.row());
    window.press(Key::Escape);
    assert!(window.is_whole());
    assert_eq!(window.all_rows(), before);
    assert!(window.row().contains("timeline.twig"), "{}", window.row());
}

#[test]
fn a_repeat_counts_what_ran_in_the_part() {
    let mut window = Window::open((1440.0, 3000.0));
    window.show(&window.id_of(Kind::NPlusOne));
    let times = |window: &Window| -> usize {
        let rows = window.all_rows();
        let card = rows
            .iter()
            .find(|row| row.contains("exhibition-card.twig"))
            .expect("the cards");
        let count = card.split_whitespace().find_map(|word| word.strip_suffix('×'));
        count.map_or(1, |count| count.parse().unwrap())
    };
    assert_eq!(times(&window), 22);
    window.drags(0.6, 0.8);
    let left = times(&window);
    assert!((5..12).contains(&left), "{left}");
    assert!(window.shows("ms in all"));
    assert!(window.is_marked(&window.rows().into_iter().find(|row| window.is_marked(row)).unwrap()));
}

#[test]
fn a_part_without_findings_says_so() {
    let mut window = Window::open(LARGE);
    window.drags(0.0, 0.03);
    assert!(
        window.shows("No findings in this part"),
        "{:?}",
        window.words_in("pane")
    );
    window.click("part");
    assert!(window.is_whole());
    assert_eq!(window.kind(), Kind::NPlusOne);
}

#[test]
fn another_request_is_shown_whole_and_only_the_same_page_takes_over() {
    let mut window = Window::open(LARGE);
    window.drags(0.05, 0.25);
    window.arrives(data::about(3, NOW + 1000));
    assert_eq!(window.path(), "/exhibitions", "someone reads this part");
    assert!(!window.is_whole());
    window.click(&window.trace_id(0));
    assert!(window.is_whole());
    window.click(&window.trace_id(1));
    assert!(window.is_whole());

    let mut window = Window::open(LARGE);
    window.drags(0.05, 0.25);
    window.arrives(same_page(5));
    window.wait(1.2);
    assert!(window.is_whole(), "its times are others");
}

#[test]
fn new_data_waits_while_the_button_is_down() {
    let mut window = Window::open(LARGE);
    let shown = window.on_screen();
    window.drags_on(0.05, 0.25);
    window.arrives(same_page(5));
    assert_eq!(window.on_screen(), shown);
    let [x, y, width, _] = window.rect("beat");
    window.app.pointer_up(x + width * 0.25, y + 100.0);
    window.settles();
    assert_ne!(window.on_screen(), shown);
}

#[test]
fn the_way_back_fits_in_a_small_window() {
    let mut window = Window::open(SMALL);
    window.press(Key::Enter);
    window.drags(0.62, 0.64);
    let [x, _, width, _] = window.rect("part");
    let [back, _, wide, _] = window.rect("back");
    assert!(back + wide <= x && x + width <= SMALL.0 - 12.0);
    let line = window.beat_at(39.25);
    assert!(line.iter().any(|colour| *colour == ACCENT || *colour == SECOND));
}
