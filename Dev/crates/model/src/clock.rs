//! The order of messages from different devices, whose wall clocks disagree.
//!
//! A hybrid logical clock: milliseconds since the Unix epoch in the high 48 bits, a counter in the
//! low 16. A device that has seen an entry always stamps its next one later, so a reply never sorts
//! above the message it answers, and the stamp stays close enough to wall time to show as one.

use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// A peer whose clock is further ahead than this does not pull ours along with it. One of the two
/// is wrong, and the user has to be told.
pub const MAX_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Stamp(pub u64);

impl Stamp {
    pub fn from_ms(ms: u64) -> Self {
        Self(ms << 16)
    }

    pub fn ms(self) -> u64 {
        self.0 >> 16
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("the clock is before 1970").as_millis()
        as u64
}

#[derive(Debug, Default)]
pub struct Clock(AtomicU64);

impl Clock {
    /// Continues after `last`, the newest stamp this device has stored.
    pub fn after(last: Stamp) -> Self {
        let clock = Self::default();
        clock.observe(last);
        clock
    }

    /// A stamp later than every one this clock has issued or observed.
    pub fn next(&self) -> Stamp {
        self.next_at(now_ms())
    }

    pub fn observe(&self, seen: Stamp) {
        self.observe_at(seen, now_ms());
    }

    fn next_at(&self, now: u64) -> Stamp {
        let wall = Stamp::from_ms(now).0;
        let mut last = self.0.load(Ordering::Acquire);
        loop {
            let next = wall.max(last + 1);
            match self.0.compare_exchange_weak(last, next, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Stamp(next),
                Err(changed) => last = changed,
            }
        }
    }

    fn observe_at(&self, seen: Stamp, now: u64) {
        if seen.ms() <= now + MAX_AHEAD_MS {
            self.0.fetch_max(seen.0, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_rise_within_one_millisecond_and_when_the_clock_goes_back() {
        let clock = Clock::default();
        let (a, b, c) = (clock.next_at(1_000), clock.next_at(1_000), clock.next_at(400));
        assert!(a < b && b < c);
        assert_eq!(c.ms(), 1_000);
    }

    #[test]
    fn a_reply_sorts_after_a_message_from_a_faster_clock() {
        let clock = Clock::default();
        let seen = Stamp::from_ms(9_000);
        clock.observe_at(seen, 5_000);
        assert!(clock.next_at(5_000) > seen);
    }

    #[test]
    fn a_clock_a_year_ahead_is_not_followed() {
        let clock = Clock::default();
        clock.observe_at(Stamp::from_ms(365 * 24 * 60 * 60 * 1000), 5_000);
        assert_eq!(clock.next_at(5_000).ms(), 5_000);
    }
}
