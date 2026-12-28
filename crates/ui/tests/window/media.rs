//! The images and files that a page asks for: one row in the list, and never on screen by themselves.

use super::*;

/// The museum without its uploads: 8 of them after the newest page, and 5 after the page before it.
fn window(size: (f32, f32)) -> Window {
    let mut window = Window::open(size);
    window.snapshot = states::snapshot("missing-media", NOW).unwrap();
    window.send();
    window
}

/// The keys of both groups: each has the page before it.
fn groups(window: &Window) -> [String; 2] {
    [8, 14].map(|page| format!("media-{}", window.trace_id(page)))
}

fn shown(window: &Window, i: usize) -> bool {
    window.app.find(&window.trace_id(i)).is_some()
}

#[test]
fn they_are_one_row_that_says_what_failed() {
    let mut window = window(LARGE);
    assert_eq!(window.path(), "/exhibitions", "the page stays on screen");
    assert!(window.shows("Live"), "they aren't announced as newer requests");
    let [newest, older] = groups(&window);
    let words = window.words_in(&newest).join(" ");
    for said in ["8 images and files", "background", "3× 404", "5× 500", "up to "] {
        assert!(words.contains(said), "{said} in {words}");
    }
    assert!(window.words_in(&older).contains(&"5 images and files".to_owned()));
    assert!(!shown(&window, 0) && shown(&window, 8), "only the page has a row");

    window.click(&newest);
    assert_eq!(window.path(), "/exhibitions", "opening it selects nothing");
    assert!((0..8).all(|i| shown(&window, i)) && !shown(&window, 9));
    assert!(
        window
            .words_in(&window.trace_id(0))
            .contains(&"transformId=104".to_owned())
    );
    assert!(
        window
            .words_in(&window.trace_id(6))
            .contains(&"model-ship.jpg".to_owned())
    );
    window.click(&window.trace_id(0));
    assert_eq!(window.kind(), Kind::Error);
    assert!(window.shows("Craft couldn’t make this image."));

    window.click(&newest);
    assert!(!shown(&window, 0));
    assert_eq!(
        window.on_screen(),
        window.trace_id(0),
        "closing it changes nothing on screen"
    );
}

#[test]
fn more_of_them_join_the_open_row_and_change_nothing_on_screen() {
    let mut window = window(LARGE);
    let [newest, _] = groups(&window);
    window.click(&newest);
    window.click(&window.trace_id(0));
    let on_screen = window.on_screen();
    for media in data::missing_media(NOW + 1000).into_iter().skip(1).take(2).rev() {
        window.arrives(media);
    }
    assert_eq!(window.on_screen(), on_screen, "another image isn't the same page again");
    assert!(window.words_in(&newest).contains(&"10 images and files".to_owned()));
    assert!(shown(&window, 0) && shown(&window, 9), "it stays open");
    window.arrives(data::about(3, NOW + 5000));
    assert_eq!(window.path(), "/about", "a page still takes over");
    assert!(window.app.find(&newest).is_some());
}

#[test]
fn other_requests_keep_their_own_row() {
    let mut window = Window::open(LARGE);
    let missing = data::missing_media(NOW + 1000);
    window.arrives(missing[7].clone());
    assert!(shown(&window, 0), "one image is a row like any other");
    let mut queue = data::about(3, NOW + 2000);
    queue.request.path = "/actions/queue/run".into();
    queue.request.page_load = false;
    window.arrives(queue);
    window.arrives(missing[6].clone());
    let group = format!("media-{}", window.trace_id(3));
    assert!(window.words_in(&group).contains(&"2 images".to_owned()));
    assert!(
        shown(&window, 1),
        "work in between doesn't divide them, and stays in sight"
    );
}

#[test]
fn arrow_keys_pass_a_closed_row_and_go_through_an_open_one() {
    let mut window = window(LARGE);
    let [newest, older] = groups(&window);
    window.press(Key::Text("r".into()));
    window.press(Key::Down);
    assert_eq!(window.on_screen(), window.trace_id(14), "past the closed row");
    window.press(Key::Up);
    window.press(Key::Up);
    assert_eq!(window.on_screen(), window.trace_id(8), "nothing to select above it");

    window.click(&newest);
    window.press(Key::Up);
    assert_eq!(window.on_screen(), window.trace_id(7));
    window.press(Key::Home);
    assert_eq!(window.on_screen(), window.trace_id(0));

    // From inside a row that was closed, on from that row.
    window.click(&older);
    window.click(&window.trace_id(11));
    window.click(&older);
    window.press(Key::ContextMenu);
    assert!(window.app.find("menu").is_none(), "no menu for what can't be seen");
    window.press(Key::Down);
    assert_eq!(window.on_screen(), window.trace_id(14));
    window.click(&older);
    window.click(&window.trace_id(11));
    window.click(&older);
    window.press(Key::Up);
    assert_eq!(window.on_screen(), window.trace_id(8));
}

#[test]
fn the_keyboard_opens_a_row_too() {
    let mut window = window(LARGE);
    let [newest, _] = groups(&window);
    for _ in 0..30 {
        if window.focused() == newest {
            break;
        }
        window.press(Key::Tab);
    }
    window.press(Key::Enter);
    assert!(shown(&window, 0));
    window.press(Key::Enter);
    assert!(!shown(&window, 0));
}

#[test]
fn the_filter_looks_inside() {
    let mut window = window(LARGE);
    let [newest, older] = groups(&window);
    window.press(Key::Text("/".into()));
    window.types("transform");
    assert!(window.words_in(&newest).contains(&"5 image transforms".to_owned()));
    assert!(window.words_in(&older).contains(&"2 image transforms".to_owned()));
    window.press(Key::Enter);
    assert_eq!(window.on_screen(), window.trace_id(0), "the first in a closed row");
    window.press(Key::Text("/".into()));
    window.types("model-ship");
    // Of each page only one is left.
    assert!(shown(&window, 6) && window.app.find(&newest).is_none());
}

#[test]
fn every_word_stays_in_its_row() {
    for size in [SMALL, (1100.0, 700.0), (1200.0, 780.0), LARGE, (1800.0, 1100.0)] {
        let mut window = window(size);
        // What lies under the drawer isn't in it.
        let under: Vec<_> = match size {
            SMALL => window.app.elements().into_iter().map(|e| (e.text, e.rect)).collect(),
            _ => Vec::new(),
        };
        if size == SMALL {
            window.press(Key::Text("b".into()));
        }
        let [newest, _] = groups(&window);
        window.click(&newest);
        let rows = [newest].into_iter().chain((0..8).map(|i| window.trace_id(i)));
        for row in rows.collect::<Vec<_>>() {
            let [x, y, width, height] = window.rect(&row);
            for element in window.app.elements() {
                let [left, top, w, h] = element.rect;
                let in_row = top >= y && top + h <= y + height && left >= x && left < x + width;
                if in_row && element.text.is_some() && !under.contains(&(element.text.clone(), element.rect)) {
                    assert!(left + w <= x + width - 9.0, "{:?} at {size:?}", element.text);
                }
            }
        }
    }
}
