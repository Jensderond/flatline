//! There are only releases for macOS, so elsewhere nothing looks for one.

pub fn take_over() {}

pub fn open_the_app() -> bool {
    false
}

pub fn renew_skill() {}

pub fn in_the_background() {}

pub struct Updating;

impl Updating {
    #[expect(clippy::new_ret_no_self, reason = "on a Mac it is the same with updates around it")]
    pub fn new<S>(source: S) -> S {
        source
    }
}
