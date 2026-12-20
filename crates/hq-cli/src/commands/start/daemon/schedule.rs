//! When the daemon next needs to wake.
//!
//! The scheduler used to wake every 5 seconds to look at the clock (17,280 wakes a day), though
//! its shortest task ran every 30 seconds. It now sleeps until the earliest of: a task's due
//! time, a housekeeping timer, or a database change that may move a task's deadline (a reminder
//! set from chat). A phone that is idle wakes a few times a minute instead of several times a
//! second, and all that fall due within [`SLACK`] of each other share one wake.

use std::time::Duration;
use tokio::time::Instant;

/// Work due within this long of a wake runs in that wake, so near neighbours share it.
pub const SLACK: Duration = Duration::from_secs(5);

/// A housekeeping timer (state save, status files, lock touch, config check) with its own period.
pub struct Every {
    every: Duration,
    next: Instant,
}

impl Every {
    /// Fires first one `secs` period from now.
    pub fn secs(secs: u64) -> Self {
        Self::secs_from(secs, Instant::now())
    }

    /// Fires at once, then every `secs`.
    pub fn secs_first_now(secs: u64) -> Self {
        Self {
            every: Duration::from_secs(secs),
            next: Instant::now(),
        }
    }

    pub(super) fn secs_from(secs: u64, now: Instant) -> Self {
        let every = Duration::from_secs(secs);
        Self {
            every,
            next: now + every,
        }
    }

    /// True once when its time has come (or is within [`SLACK`]), then rearms from `now`.
    pub fn fire(&mut self) -> bool {
        self.fire_at(Instant::now())
    }

    pub(super) fn fire_at(&mut self, now: Instant) -> bool {
        if self.next > now + SLACK {
            return false;
        }
        self.next = now + self.every;
        true
    }

    /// When it fires next.
    pub fn next(&self) -> Instant {
        self.next
    }
}

/// The earliest of the instants, or `fallback` from `now` when there are none.
pub fn earliest(instants: impl IntoIterator<Item = Instant>, now: Instant) -> Instant {
    instants
        .into_iter()
        .min()
        .unwrap_or(now + Duration::from_secs(3600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_fires_once_a_period_and_not_in_between() {
        let t0 = Instant::now();
        let mut timer = Every::secs_from(60, t0);
        assert!(!timer.fire_at(t0 + Duration::from_secs(10)));
        assert!(!timer.fire_at(t0 + Duration::from_secs(50)));
        assert!(timer.fire_at(t0 + Duration::from_secs(60)));
        assert!(!timer.fire_at(t0 + Duration::from_secs(61)));
        assert!(timer.fire_at(t0 + Duration::from_secs(120)));
    }

    /// A wake a few seconds early still runs the work that is almost due, so two timers a few
    /// seconds apart cost one wake.
    #[test]
    fn work_within_the_slack_shares_the_wake() {
        let t0 = Instant::now();
        let mut timer = Every::secs_from(60, t0);
        assert!(timer.fire_at(t0 + Duration::from_secs(56)));
    }

    #[test]
    fn a_first_now_timer_fires_at_once_then_waits_a_period() {
        let t0 = Instant::now();
        let mut timer = Every::secs_first_now(60);
        assert!(timer.fire_at(t0 + Duration::from_millis(1)));
        assert!(!timer.fire_at(t0 + Duration::from_secs(30)));
    }

    #[test]
    fn the_wake_is_the_earliest_deadline() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        assert_eq!(earliest([at(90), at(30), at(60)], t0), at(30));
        assert_eq!(earliest([], t0), at(3600));
    }
}
