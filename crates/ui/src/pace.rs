//! An even pace while an arrow key is held.
//!
//! macOS repeats a key every 30 ms at its quickest, and a screen of 60 Hz draws every 16.7 ms. So the steps would come
//! 2, 2, 2, 2 and then 1 frame after each other, which looks like a stutter however quickly each one is drawn. A repeat
//! that comes a frame early waits for that frame, and now and then one falls out. No row is passed over: the way there is
//! one step shorter.

use std::time::Duration;

use rune::Tx;

use crate::state::State;

/// With this part fewer steps nobody notices that the list goes slower. A rhythm that costs more isn't kept.
const SLOWER: f64 = 0.15;
/// So many repeats show how quickly they come.
const KNOWN: u32 = 3;

#[derive(Debug, Default)]
pub(crate) struct Pace {
    /// The clock of the frames, in seconds, and the shortest time between two of them while the key is held.
    now: f64,
    frame: Option<f64>,
    /// When the first repeat came, how many there were, and the time between them.
    first: f64,
    repeats: u32,
    every: f64,
    /// When the last step was, and the one that waits for its moment.
    stepped: f64,
    waiting: Option<isize>,
}

impl Pace {
    /// The key was pressed, or another one.
    fn restart(&mut self) {
        *self = Self {
            now: self.now,
            stepped: self.now,
            ..Self::default()
        };
    }

    fn tick(&mut self, now: f64) {
        let since = now - self.now;
        if since > 0.001 && self.repeats > 0 {
            self.frame = Some(self.frame.map_or(since, |frame| frame.min(since)));
        }
        self.now = now;
    }

    /// The key repeats. True when it may step now.
    fn repeat(&mut self, by: isize) -> bool {
        if self.repeats == 0 {
            self.first = self.now;
        }
        self.every = (self.now - self.first) / f64::from(self.repeats.max(1));
        self.repeats += 1;
        if self.is_early() {
            self.waiting = Some(by);
            return false;
        }
        self.waiting = None;
        self.stepped = self.now;
        true
    }

    /// The step that waited, once its moment is there.
    fn due(&mut self) -> Option<isize> {
        if self.is_early() {
            return None;
        }
        let by = self.waiting.take()?;
        self.stepped = self.now;
        Some(by)
    }

    /// Whether the last step was fewer frames ago than there are between two repeats, rounded up.
    fn is_early(&self) -> bool {
        let Some(frame) = self.frame.filter(|_| self.repeats >= KNOWN) else {
            return false;
        };
        // The clock only knows in which frame a repeat came, so this can be a little too much.
        let frames = (self.every / frame - 0.1).ceil().max(1.0);
        let is_even = frames * frame <= self.every * (1.0 + SLOWER);
        is_even && self.now - self.stepped < (frames - 0.5) * frame
    }
}

impl State {
    /// Something else is chosen, so the step that waited has nothing to do there.
    pub(crate) fn forget_step(&mut self) {
        self.pace.waiting = None;
    }

    /// Another key was pressed: the step that waited comes first.
    pub(crate) fn settle_step(&mut self, tx: &mut Tx) {
        if let Some(by) = self.pace.waiting.take_if(|_| !tx.key_repeat()) {
            self.step(by, tx);
        }
    }
}

/// An arrow key, held or not.
pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
    if !tx.key_repeat() {
        state.pace.restart();
    } else if !state.pace.repeat(by) {
        // Nothing to show yet.
        tx.live_only();
        return tx.wake_after(Duration::ZERO);
    }
    state.step(by, tx);
}

/// At the start of every frame. True when the step that waited was taken.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.pace.tick(now);
    if state.pace.waiting.is_none() {
        return false;
    }
    // Something opened in the meantime, which the key isn't for.
    if state.menu.is_some() || state.overview {
        state.pace.waiting = None;
        return false;
    }
    let Some(by) = state.pace.due() else {
        tx.wake_after(Duration::ZERO);
        return false;
    };
    state.step(by, tx);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many frames there are between the steps while a key that repeats every so many milliseconds is held.
    fn between(hz: f64, every_ms: f64) -> Vec<usize> {
        let mut pace = Pace::default();
        pace.restart();
        let (mut steps, mut repeats) = (Vec::new(), 0.0);
        for frame in 0..600 {
            let now = f64::from(frame) / hz;
            pace.tick(now);
            let mut stepped = pace.waiting.is_some() && pace.due().is_some();
            while 0.225 + repeats * every_ms / 1000.0 <= now {
                stepped |= pace.repeat(1);
                repeats += 1.0;
            }
            if stepped {
                steps.push(frame as usize);
            }
        }
        steps.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    #[test]
    fn steps_come_evenly() {
        for (hz, every_ms, frames) in [
            (60.0, 30.0, 2),
            (120.0, 30.0, 4),
            (60.0, 15.0, 1),
            (120.0, 15.0, 2),
            (60.0, 90.0, 6),
            (100.0, 30.0, 3),
        ] {
            let between = between(hz, every_ms);
            // The first few show how quickly it repeats.
            let uneven = between[6..].iter().filter(|between| **between != frames).count();
            assert_eq!(uneven, 0, "{hz} Hz, every {every_ms} ms: {between:?}");
        }
    }

    #[test]
    fn is_never_much_slower() {
        for hz in [50.0, 60.0, 75.0, 90.0, 100.0, 120.0, 144.0, 240.0] {
            for every_ms in [15.0, 30.0, 45.0, 60.0, 75.0, 90.0, 120.0] {
                let between = between(hz, every_ms);
                let frames = between.iter().sum::<usize>() as f64 / between.len() as f64;
                let wanted = (every_ms / 1000.0 * hz).max(1.0);
                assert!(
                    frames < wanted * 1.2,
                    "{hz} Hz, every {every_ms} ms: {frames} instead of {wanted}"
                );
            }
        }
    }
}
