//! Notices that Windows has silently removed the low-level input hooks.

use std::time::{Duration, Instant};

/// A check this late means the computer slept or stalled.
const STALLED: Duration = Duration::from_secs(10);
/// Least time between two reinstalls.
const APART: Duration = Duration::from_secs(5);

pub(crate) struct HookWatch {
    cursor: (i32, i32),
    events: u64,
    checked: Instant,
    reinstalled: Option<Instant>,
    misses: u8,
}

impl HookWatch {
    pub fn new() -> Self {
        Self {
            cursor: (0, 0),
            events: u64::MAX,
            checked: Instant::now(),
            reinstalled: None,
            misses: 0,
        }
    }

    /// Takes the pointer position and the events seen so far; `true` when the
    /// hooks should be installed again.
    pub fn lost(&mut self, cursor: (i32, i32), events: u64, now: Instant) -> bool {
        let stalled = now.duration_since(self.checked) > STALLED;
        // Twice in a row, as a program may move the pointer without any input.
        let unseen = cursor != self.cursor && events == self.events;
        self.misses = if unseen { self.misses + 1 } else { 0 };
        (self.cursor, self.events, self.checked) = (cursor, events, now);
        let soon = self
            .reinstalled
            .is_some_and(|at| now.duration_since(at) < APART);
        if soon || !(stalled || self.misses >= 2) {
            return false;
        }
        self.reinstalled = Some(now);
        self.misses = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_that_moves_unseen_twice_reinstalls_the_hooks() {
        let mut watch = HookWatch::new();
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        assert!(!watch.lost((1, 1), 5, at(1)));
        assert!(!watch.lost((2, 2), 9, at(2)));
        assert!(!watch.lost((3, 3), 9, at(3)));
        assert!(watch.lost((4, 4), 9, at(4)));
        // Not again straight away.
        assert!(!watch.lost((5, 5), 9, at(5)));
        assert!(!watch.lost((6, 6), 9, at(6)));
    }

    #[test]
    fn waking_from_sleep_reinstalls_them() {
        let mut watch = HookWatch::new();
        assert!(watch.lost((0, 0), 0, Instant::now() + Duration::from_secs(60)));
    }
}
