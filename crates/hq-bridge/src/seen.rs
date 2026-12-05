//! Recording when a paired peer was last in touch. One place, called from the gate every inbound
//! paired-only connection passes, from `Dialer::dial` for outbound ones, and again on a timer while
//! a long-lived connection stays open (a forward can sit idle for days and the peer is still there).

use hq_db::{Database, bridge as peers};
use iroh::EndpointId;
use std::time::{Duration, Instant};

/// How often an open connection refreshes the peer's last-seen time. A minute keeps the list
/// honest to the minute without a database write every second.
pub(crate) const SEEN_EVERY: Duration = Duration::from_secs(60);

/// Writes `id`'s last-seen time in the background. A peer not on the list, or a busy database,
/// is ignored: this is bookkeeping and never a reason to drop a connection.
pub(crate) fn note_seen(db: &Database, id: EndpointId) {
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let _ = peers::touch(&db, &id.to_string());
    });
}

/// Says when a connection that is still open is due to be noted again.
pub(crate) struct SeenClock {
    last: Instant,
    every: Duration,
}

impl SeenClock {
    /// Starts now: the open itself has just been noted.
    pub(crate) fn new() -> Self {
        Self::every(SEEN_EVERY)
    }

    fn every(every: Duration) -> Self {
        Self {
            last: Instant::now(),
            every,
        }
    }

    /// Whether a refresh is due at `now`, and if so the clock restarts from `now`.
    pub(crate) fn due(&mut self, now: Instant) -> bool {
        let due = now.duration_since(self.last) >= self.every;
        if due {
            self.last = now;
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_left_open_is_due_once_a_period_and_not_before() {
        let mut clock = SeenClock::every(Duration::from_secs(60));
        let start = clock.last;
        assert!(
            !clock.due(start + Duration::from_secs(1)),
            "one tick is too soon"
        );
        assert!(!clock.due(start + Duration::from_secs(59)));
        assert!(clock.due(start + Duration::from_secs(60)));
        assert!(
            !clock.due(start + Duration::from_secs(61)),
            "the clock restarted at the refresh"
        );
        assert!(clock.due(start + Duration::from_secs(120)));
    }
}
