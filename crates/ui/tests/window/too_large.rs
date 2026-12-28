//! A request whose trace has too many spans to read: it is in the list and says so, and offers nothing that needs the rest.

use super::*;

fn window(size: (f32, f32), state: &str) -> Window {
    let mut window = Window::open(size);
    window.snapshot = states::snapshot(state, NOW).unwrap();
    window.send();
    window
}

#[test]
fn it_is_listed_with_its_size() {
    let mut window = window(LARGE, "too-large");
    assert_eq!(window.path(), "/exhibitions", "it doesn't take the place of a page");
    let words = window.words_in(&window.trace_id(0)).join(" ");
    for said in ["/actions/queue/run", "648,213 spans", "too large"] {
        assert!(words.contains(said), "{said} in {words}");
    }
    assert!(!words.contains("queries") && !words.contains("no findings"), "{words}");

    window.click(&window.trace_id(0));
    assert!(window.shows("Too large to analyse"));
    assert!(window.shows("This request has 648,213 spans. Flatline reads up to 50,000"));
    let figures = window.words_in("counts");
    assert_eq!(figures, ["648,213", "spans"], "its queries aren't known");
    assert!(!window.shows("Everything stayed under these limits"));
    assert!(!window.shows("aren’t measured"), "more measuring is no help");
}

#[test]
fn every_tab_says_so_and_no_key_breaks() {
    for (size, state) in [
        (LARGE, "too-large"),
        (LARGE, "too-large-coming-in"),
        ((900.0, 600.0), "too-large"),
    ] {
        let mut window = window(size, state);
        let id = window.trace_id(0);
        window.snapshot.requests.truncate(1);
        window.send();
        for key in ["t", "d", "f"] {
            window.types(key);
            assert!(window.shows("Too large to analyse"), "{state}, {key}");
            for key in [Key::Down, Key::Up, Key::Enter, Key::Right, Key::Left, Key::Escape] {
                window.press(key);
            }
            window.types("cCw");
        }
        assert_eq!(window.on_screen(), id, "{state}");
    }
}

#[test]
fn it_cannot_be_pinned() {
    let mut window = window(LARGE, "too-large");
    window.click(&window.trace_id(0));
    window.types("p");
    assert!(window.shows("This request is too large to pin"));
    assert!(window.wire.borrow().pins.is_empty());
}

#[test]
fn it_still_comes_in_until_it_would_have_been_counted_again() {
    for (minutes, words) in [(0, "Still coming in"), (4, "Still coming in"), (7, "Incomplete")] {
        let mut window = Window::open(LARGE);
        window.snapshot = states::snapshot("too-large-coming-in", now_ms() - minutes * 60_000).unwrap();
        window.snapshot.requests.truncate(1);
        window.send();
        assert!(window.shows(words), "after {minutes} minutes");
        assert!(window.shows("This request already has more than 50,688 spans"));
    }
}
