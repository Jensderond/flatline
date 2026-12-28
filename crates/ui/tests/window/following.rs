//! Which request is on screen after another one comes in, and the way back.

use super::*;

/// A page load that someone else asked for.
fn other_page(seconds_later: u64) -> Analysis {
    data::about(3, NOW + seconds_later * 1000)
}

/// The same without its last spans, as Jaeger gives it at first.
fn first_part(whole: &Analysis) -> Analysis {
    let mut part = whole.clone();
    part.request = flatline_core::Request {
        method: String::new(),
        path: String::new(),
        status: None,
        page_load: false,
        partial: true,
        ..part.request
    };
    part
}

fn wheel(window: &mut Window, key: &str, down: f32) {
    let [x, y, width, height] = window.rect(key);
    window.app.wheel(x + width / 2.0, y + height / 2.0, -down);
    window.wait(0.5);
}

#[test]
fn reading_a_picked_finding_is_only_ended_by_the_same_page() {
    let mut window = Window::open(LARGE);
    window.press(Key::Down);
    window.press(Key::Down);
    let picked = window.app.state.finding().unwrap().id.clone();
    window.arrives(other_page(1));
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.shows("1 newer request") && !window.shows("Live"));
    window.arrives(same_page(2));
    assert_eq!(window.trace_id(0), window.on_screen(), "the new load of this page");
    assert_eq!(window.app.state.finding().unwrap().id, picked);
    assert!(window.shows("Live"));

    // The first finding is picked as well when it is reached with the keys.
    window.press(Key::Up);
    window.press(Key::Up);
    assert_eq!(window.kind(), Kind::NPlusOne);
    window.arrives(other_page(5));
    assert_eq!(window.path(), "/exhibitions");
    window.click("newest");
    window.arrives(same_page(9));
    assert_eq!(window.path(), "/exhibitions", "the button ends reading");
}

#[test]
fn a_click_on_the_first_finding_picks_it() {
    let mut window = Window::open(LARGE);
    window.arrives(other_page(1));
    window.arrives(same_page(2));
    assert_eq!(window.path(), "/exhibitions", "selected by itself it isn't picked");
    window.click(&window.id_of(Kind::NPlusOne));
    window.arrives(other_page(4));
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.shows("1 newer request"));
    window.arrives(same_page(6));
    window.arrives(other_page(8));
    assert_eq!(window.path(), "/exhibitions", "also after the same page came again");
}

#[test]
fn a_detail_that_is_scrolled_is_being_read_and_stays_where_it_is() {
    let mut window = Window::open(SMALL);
    let detail = format!("detail-{}", window.id_of(Kind::NPlusOne));
    let button = |window: &Window| window.rect("whole")[1];
    let before = button(&window);
    wheel(&mut window, &detail, 120.0);
    let scrolled = button(&window);
    assert!(scrolled < before - 60.0, "{before} {scrolled}");
    window.arrives(other_page(1));
    assert_eq!(window.path(), "/exhibitions");
    window.arrives(same_page(2));
    window.wait(0.2);
    assert_eq!((window.on_screen(), button(&window)), (window.trace_id(0), scrolled));

    wheel(&mut window, &detail, -500.0);
    window.arrives(other_page(5));
    assert_eq!(window.path(), "/about", "at its top it isn't read");
}

#[test]
fn another_page_with_the_same_finding_starts_at_its_top() {
    for way in ["newest", "n", "row", "by itself"] {
        let mut window = Window::open((1200.0, 600.0));
        let detail = format!("detail-{}", window.id_of(Kind::NPlusOne));
        let top = window.rect("whole")[1];
        wheel(&mut window, &detail, 120.0);
        let mut other = same_page(1);
        other.request.path = "/other".into();
        if way == "by itself" {
            // The page on screen falls off the list.
            window.snapshot.requests.remove(0);
        }
        window.arrives(other);
        match way {
            "newest" => window.click("newest"),
            "n" => window.press(Key::Text("n".into())),
            "row" => window.click(&window.trace_id(0)),
            _ => {}
        }
        window.wait(0.3);
        assert_eq!((window.path(), window.rect("whole")[1]), ("/other", top), "{way}");
        window.arrives(other_page(4));
        assert_eq!(window.path(), "/about", "{way}: following again");
    }
}

#[test]
fn a_picked_finding_that_is_gone_makes_place_for_the_first() {
    let mut window = Window::open(SMALL);
    window.click(&window.id_of(Kind::SlowQuery));
    let mut fixed = same_page(5);
    fixed.findings.retain(|finding| finding.kind != Kind::SlowQuery);
    fixed.groups.clear();
    window.arrives(fixed);
    assert_eq!(
        (window.on_screen(), window.kind()),
        (window.trace_id(0), Kind::NPlusOne)
    );
    window.arrives(other_page(9));
    assert_eq!(window.path(), "/about", "nothing is read any more");
}

#[test]
fn the_first_finding_stays_the_first_when_nobody_picked_it() {
    let mut window = Window::open(LARGE);
    let mut other_order = same_page(5);
    let first = &mut other_order.findings[0];
    assert_eq!(first.kind, Kind::NPlusOne);
    first.cost_ms = 1.0;
    other_order.groups.clear();
    window.arrives(other_order);
    assert_eq!(window.kind(), Kind::TemplateRenderedOften);
}

#[test]
fn nothing_takes_the_place_of_an_older_request() {
    let mut window = Window::open(LARGE);
    let old = window.trace_id(6);
    window.click(&old);
    assert!(window.shows("6 newer requests"));
    window.arrives(same_page(1));
    window.arrives(other_page(2));
    assert_eq!(window.on_screen(), old);
    assert!(window.shows("8 newer requests"));
}

#[test]
fn the_button_and_its_key_go_back_to_following() {
    for by_key in [false, true] {
        let mut window = Window::open(LARGE);
        window.click(&window.trace_id(3));
        if by_key {
            window.press(Key::Text("n".into()));
        } else {
            window.click("newest");
        }
        assert_eq!(window.on_screen(), window.trace_id(0));
        assert_eq!(window.kind(), Kind::NPlusOne);
        assert!(window.app.find("newest").is_none() && window.shows("Live"));
        // The arrow keys are for the findings, not for the requests.
        window.press(Key::Down);
        assert_eq!(window.on_screen(), window.trace_id(0));
        window.click(&window.trace_id(1));
        window.click("newest");
        window.arrives(other_page(1));
        assert_eq!(window.path(), "/about");
        window.press(Key::Text("n".into()));
        assert_eq!(window.path(), "/about", "there is nothing newer");
    }
}

#[test]
fn the_button_says_that_a_newer_request_failed_and_skips_the_background() {
    let mut window = Window::open(LARGE);
    window.press(Key::Down);
    let mut failed = other_page(1);
    failed.request.status = Some(500);
    failed.request.path = "/checkout".into();
    window.arrives(failed);
    let mut queue = other_page(2);
    queue.request.path = "/actions/queue/run".into();
    queue.request.page_load = false;
    window.arrives(queue);
    assert!(window.shows("1 newer request"));
    assert_eq!(window.boxes_in("newest", RED).len(), 1);
    assert_eq!(window.words_in("newest"), ["500", "1 newer request"]);
    window.snapshot.requests[1] = Arc::new({
        let mut missing = window.snapshot.requests[1].as_ref().clone();
        missing.request.status = Some(404);
        missing
    });
    window.send();
    assert_eq!(window.words_in("newest"), ["404", "1 newer request"]);
    window.click("newest");
    assert_eq!(window.path(), "/checkout");
    assert!(window.shows("Live"));
}

#[test]
fn a_page_that_comes_in_in_parts_takes_over_once_it_says_what_it_is() {
    let mut window = Window::open(LARGE);
    let whole = other_page(5);
    window.arrives(first_part(&whole));
    assert_eq!(window.path(), "/exhibitions");
    assert!(
        window
            .words_in(&window.trace_id(0))
            .contains(&"unknown page".to_owned())
    );
    window.snapshot.requests[0] = Arc::new(whole.clone());
    window.send();
    assert_eq!(window.path(), "/about");
    assert!(!window.shows("Heartbeat"), "and its line draws itself");
    window.wait(1.2);

    // Only once: after another one was selected it doesn't come back.
    window.click(&window.trace_id(1));
    let mut grown = whole;
    grown.totals.spans += 1;
    window.snapshot.requests[0] = Arc::new(grown);
    window.send();
    assert_eq!(window.path(), "/exhibitions");
}

#[test]
fn background_work_that_comes_in_in_parts_stays_there() {
    let mut window = Window::open(LARGE);
    let mut queue = other_page(5);
    queue.request.path = "/actions/queue/run".into();
    queue.request.page_load = false;
    window.arrives(first_part(&queue));
    window.snapshot.requests[0] = Arc::new(queue);
    window.send();
    assert_eq!(window.path(), "/exhibitions");
    assert!(window.shows("Live"));
}

#[test]
fn an_older_request_that_comes_in_late_is_only_listed() {
    let mut window = Window::open(LARGE);
    window.arrives(other_page(5));
    // As after starting: the second question to Jaeger goes further back than the first.
    for second in 1..4 {
        let older = data::exhibitions(30 + second as u32, NOW + second * 1000);
        window.snapshot.requests.insert(1, Arc::new(older));
    }
    window.send();
    assert_eq!(window.path(), "/about");
    assert!(window.shows("Live"), "nothing newer was missed");
    assert!(window.app.find(&window.trace_id(1)).is_some());

    // Two loads right after each other, of which the first gets complete last.
    let first = same_page(6);
    window.arrives(first_part(&first));
    window.arrives(other_page(7));
    window.snapshot.requests[1] = Arc::new(first);
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(0));
}

#[test]
fn of_several_new_pages_the_newest_comes_on_screen() {
    let mut window = Window::open(LARGE);
    window.snapshot.requests.insert(0, Arc::new(same_page(1)));
    window.arrives(other_page(2));
    assert_eq!(window.on_screen(), window.trace_id(0));
}

#[test]
fn a_selected_request_that_falls_off_the_list_starts_following_again() {
    let mut window = Window::open(LARGE);
    window.click(&window.trace_id(6));
    window.snapshot.requests.pop();
    window.send();
    assert_eq!(window.on_screen(), window.trace_id(0));
    window.arrives(other_page(1));
    assert_eq!(window.path(), "/about");
}

#[test]
fn the_toolbar_has_room_for_the_button_in_a_small_window() {
    let mut window = Window::open(SMALL);
    let mut long = same_page(1);
    long.request.path = "/a-very-long-path/that-goes-on/".repeat(4);
    window.arrives(long);
    window.press(Key::Down);
    let says_how_old = |window: &Window| window.words_in("toolbar").iter().any(|words| words.ends_with(" ago"));
    assert!(says_how_old(&window));
    for second in 2..14 {
        window.arrives(other_page(second));
    }
    assert!(window.shows("12 newer requests") && !says_how_old(&window));
    let [x, _, width, _] = window.rect("newest");
    assert!(x + width <= window.rect("pin")[0]);
    let keys = window.rect("keys");
    assert!(keys[0] + keys[2] <= SMALL.0);
}

#[test]
fn requests_of_several_sites_stand_under_the_name_of_their_site() {
    let mut window = Window::open(LARGE);
    assert!(window.app.find("site-0").is_none(), "one site needs no name");
    window.snapshot = states::snapshot("several-sites", NOW).unwrap();
    window.send();
    let headings = |window: &Window| -> Vec<(f32, String)> {
        let elements = window.app.elements().into_iter();
        let mut found: Vec<(f32, String)> = elements
            .filter(|element| element.key.as_deref().is_some_and(|key| key.starts_with("site-")))
            .map(|element| {
                let key = element.key.unwrap();
                (element.rect[1], window.words_in(&key).remove(0))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
    };
    let names: Vec<String> = headings(&window).into_iter().map(|(_, name)| name).collect();
    let (main, shop) = ("www.harbour-museum.ddev.site", "shop.harbour-museum.ddev.site");
    assert_eq!(names, [main, shop, main, shop]);
    assert!(window.words_in("toolbar").contains(&format!("{main}/exhibitions")));
    // The same path on another site is another page.
    window.press(Key::Text("t".into()));
    let mut other = same_page(5);
    other.request.host = Some(shop.into());
    window.arrives(other);
    assert!(window.shows("1 newer request"));

    window.press(Key::Text("/".into()));
    window.types("shop.");
    let names: Vec<String> = headings(&window).into_iter().map(|(_, name)| name).collect();
    assert_eq!(names, [shop]);
}
