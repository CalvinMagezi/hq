//! Whether the edge could last reach a device, kept so the logs say when it stopped.
//!
//! A phone that sleeps or loses signal looks to a client like a Bad Gateway, and the edge used
//! to count the failed dial and say nothing. One line when a device goes unreachable and one when
//! it comes back, each with how long the edge has known it either way, is enough to tell a
//! sleeping phone from a broken edge. Only the transitions log: a client retrying every second
//! against a device that is down must not fill the log.

use std::time::{Duration, Instant};

/// What a dial or a first answer just showed about a device.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Nothing worth a line: the state is the same as the last attempt.
    None,
    /// The first successful contact since the edge started, or since the device went away.
    Up {
        /// How long it was unreachable, when it had been.
        was_down_for: Option<Duration>,
    },
    /// The first failure after the device was reachable (or the first attempt at all).
    Down {
        /// How long ago it was last reached, if it ever was since the edge started.
        last_reached_ago: Option<Duration>,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Link {
    state: State,
    last_reached: Option<Instant>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Unknown,
    Up,
    Down {
        since: Option<Instant>,
    },
}

impl Link {
    /// A connection reached the device.
    pub(crate) fn reached(&mut self, now: Instant) -> Change {
        self.last_reached = Some(now);
        let was = std::mem::replace(&mut self.state, State::Up);
        match was {
            State::Up => Change::None,
            State::Unknown => Change::Up { was_down_for: None },
            State::Down { since } => Change::Up {
                was_down_for: since.map(|s| now.saturating_duration_since(s)),
            },
        }
    }

    /// An attempt to reach the device failed or got no answer.
    pub(crate) fn failed(&mut self, now: Instant) -> Change {
        if matches!(self.state, State::Down { .. }) {
            return Change::None;
        }
        self.state = State::Down { since: Some(now) };
        Change::Down {
            last_reached_ago: self.last_reached.map(|t| now.saturating_duration_since(t)),
        }
    }
}

/// "3m 20s", "45s", "2h 5m": a duration for a log line.
pub(crate) fn plain(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, (secs % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_changes_are_reported() {
        let t0 = Instant::now();
        let mut link = Link::default();
        assert_eq!(link.reached(t0), Change::Up { was_down_for: None });
        assert_eq!(link.reached(t0 + Duration::from_secs(5)), Change::None);

        let down = t0 + Duration::from_secs(100);
        assert_eq!(
            link.failed(down),
            Change::Down {
                last_reached_ago: Some(Duration::from_secs(95))
            }
        );
        // A client retrying against a device that is down adds no lines.
        assert_eq!(link.failed(down + Duration::from_secs(1)), Change::None);
        assert_eq!(link.failed(down + Duration::from_secs(2)), Change::None);

        assert_eq!(
            link.reached(down + Duration::from_secs(300)),
            Change::Up {
                was_down_for: Some(Duration::from_secs(300))
            }
        );
    }

    #[test]
    fn a_first_failure_says_it_was_never_reached() {
        let mut link = Link::default();
        assert_eq!(
            link.failed(Instant::now()),
            Change::Down {
                last_reached_ago: None
            }
        );
    }

    #[test]
    fn durations_read_plainly() {
        assert_eq!(plain(Duration::from_secs(45)), "45s");
        assert_eq!(plain(Duration::from_secs(200)), "3m 20s");
        assert_eq!(plain(Duration::from_secs(7500)), "2h 5m");
    }
}
