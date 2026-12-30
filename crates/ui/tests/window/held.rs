//! An arrow key that is held.

use super::*;

/// With 60 requests, on the newest one.
fn window() -> Window {
    let mut window = Window::just_opened(LARGE);
    let page = data::about(3, NOW);
    window.snapshot.requests = (0..60)
        .map(|i| {
            let mut page = page.clone();
            page.request.trace_id = format!("page-{i}");
            page.request.started_at_ms = NOW + 100_000 - i * 1000;
            Arc::new(page)
        })
        .collect();
    window.send();
    window.wait(1.2);
    window.press(Key::Text("r".into()));
    window.press(Key::Home);
    window
}

fn at(window: &Window) -> usize {
    window.on_screen()["page-".len()..].parse().expect("a number")
}

fn down() -> KeyEvent {
    KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    }
}

/// Holds ↓ for so many frames of 60 Hz, repeating every 30 ms as macOS does. The rows that were seen, one per frame.
fn hold(window: &mut Window, frames: usize) -> Vec<usize> {
    window.app.key(down());
    let mut repeats = 0.0;
    let mut seen = Vec::new();
    for frame in 0..frames {
        while 0.225 + repeats * 0.030 <= frame as f64 / 60.0 {
            window.app.repeat_key(down());
            repeats += 1.0;
        }
        window.app.frame(1.0 / 60.0);
        seen.push(at(window));
    }
    seen
}

#[test]
fn steps_evenly_and_passes_over_nothing() {
    let mut window = window();
    let seen = hold(&mut window, 120);
    assert!(seen.windows(2).all(|pair| pair[1] - pair[0] <= 1), "{seen:?}");
    let steps: Vec<usize> = (1..seen.len()).filter(|i| seen[*i] != seen[i - 1]).collect();
    let between: Vec<usize> = steps.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // The first one is the wait before a key repeats, and a few more show how quickly it does.
    assert!(between[8..].iter().all(|frames| *frames == 2), "{between:?}");
}

#[test]
fn is_complete_as_soon_as_it_is_let_go() {
    for frames in 60..65 {
        let mut window = window();
        hold(&mut window, frames);
        // At most one step still has to come, within two frames.
        let let_go = at(&window);
        window.app.frame(1.0 / 60.0);
        window.app.frame(1.0 / 60.0);
        let end = at(&window);
        assert!(end - let_go <= 1);
        let row = window.rect(&format!("page-{end}"));
        assert!(row[1] > 0.0 && row[1] + row[3] <= 900.0, "its row is in sight");
        window.wait(0.5);
        assert_eq!(at(&window), end, "and it stays there");
    }
}

#[test]
fn another_key_comes_after_the_steps_before_it() {
    let mut window = window();
    let seen = hold(&mut window, 80);
    window.app.repeat_key(down());
    window.app.repeat_key(down());
    window.press(Key::Up);
    let end = at(&window);
    assert!(end + 1 >= *seen.last().unwrap(), "{end} after {seen:?}");
    window.press(Key::Home);
    window.wait(0.2);
    assert_eq!(at(&window), 0, "nothing comes after it");
}

#[test]
fn a_menu_stops_it() {
    let mut window = window();
    hold(&mut window, 80);
    window.app.repeat_key(down());
    window.press(Key::Text("s".into()));
    let there = at(&window);
    window.app.repeat_key(down());
    window.wait(0.2);
    assert_eq!(at(&window), there);
}

#[test]
fn is_for_the_list_that_has_the_keys() {
    let mut window = Window::open(LARGE);
    window.press(Key::Text("t".into()));
    window.press(Key::Down);
    let before = window
        .app
        .state
        .analysis()
        .expect("a request is open")
        .request
        .trace_id
        .clone();
    window.app.key(down());
    for _ in 0..30 {
        window.app.repeat_key(down());
        window.app.frame(1.0 / 60.0);
    }
    assert_eq!(window.on_screen(), before, "it is the trace that moves");
}
