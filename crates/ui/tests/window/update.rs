//! A newer version of Flatline.

use flatline_ui::{Leave, Update};

use super::*;

fn with(update: Update, size: (f32, f32)) -> Window {
    let mut window = Window::open(size);
    window.wire.borrow_mut().update = update;
    window.wait(0.1);
    window
}

#[test]
fn a_newer_version_has_a_button_that_installs_it() {
    for size in [SMALL, LARGE] {
        let mut window = with(Update::None, size);
        assert!(window.app.find("update").is_none());
        for update in [Update::Ready("0.2.0".into()), Update::ByHand("0.2.0".into())] {
            window.wire.borrow_mut().update = update;
            window.wait(0.1);
            let before = window.wire.borrow().installs;
            window.click("update");
            assert_eq!(window.wire.borrow().installs, before + 1);
        }
        // It took the place of nothing, and is still inside the window.
        let elements = window.app.elements();
        for key in ["pin", "jaeger", "update", "keys"] {
            let element = elements.iter().find(|element| element.key.as_deref() == Some(key));
            let [x, _, width, _] = element.unwrap_or_else(|| panic!("{key} is there")).rect;
            assert!(x + width <= size.0, "{key}");
        }
    }
}

#[test]
fn it_says_once_that_it_is_downloaded_and_when_it_installs() {
    let words = "Flatline 0.2.0 is downloaded. It installs when you close Flatline, or now with Update";
    for size in [SMALL, LARGE] {
        let mut window = with(Update::Ready("0.2.0".into()), size);
        // It names the button, so that shows its name in every window.
        assert!(window.shows(words) && window.shows("Update"));
        window.seconds_pass(10);
        assert!(!window.shows(words));
        assert!(window.app.find("update").is_some());
        // One that has to be downloaded by hand isn't there yet.
        assert!(!with(Update::ByHand("0.2.0".into()), size).shows("is downloaded"));
    }
}

#[test]
fn it_is_there_without_requests_too() {
    let mut window = Window::just_opened(SMALL);
    window.snapshot.requests.clear();
    window.wire.borrow_mut().update = Update::Ready("0.2.0".into());
    window.send();
    window.click("update");
    assert_eq!(window.wire.borrow().installs, 1);
}

#[test]
fn an_update_that_fails_says_so_and_can_be_tried_again() {
    let mut window = with(Update::Ready("0.2.0".into()), LARGE);
    window.click("update");
    window.wire.borrow_mut().leave = Some(Leave::Stay);
    window.wait(0.1);
    assert!(window.shows("The update didn’t work"));
    window.click("update");
    assert_eq!(window.wire.borrow().installs, 2);
}
