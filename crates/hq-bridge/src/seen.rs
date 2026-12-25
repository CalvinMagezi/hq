//! Recording when a paired peer was last in touch. One place, called from the gate every inbound
//! paired-only connection passes, from `Dialer::dial` for outbound ones, and again on a timer while
//! a long-lived connection stays open (a forward can sit idle for days and the peer is still there).

use hq_db::{Database, bridge as peers};
use iroh::{EndpointId, endpoint::Connection};
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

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

/// A connection to or from `id` was just opened: noted like [`note_seen`], and it also wakes
/// anything waiting for that machine. Only an open does this, never the refresh of one that has
/// stayed open, which says nothing new. `addr` is where the peer was reached, when that was a
/// direct path: it is kept for the next dial, since the one given at pairing may be stale by then.
pub(crate) fn note_up(db: &Database, id: EndpointId, addr: Option<SocketAddr>) {
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let id = id.to_string();
        let _ = peers::touch(&db, &id);
        if let Some(addr) = addr {
            let _ = peers::remember_addr(&db, &id, &addr.to_string());
        }
        wake_waiters(&db, &id);
    });
}

/// Records whether the connection just made has quantum-safe keys, before anything is sent on it: the
/// Lockbox reads this when it has a login to hand over. False when a connection that is not safe could
/// not be recorded as such, and then it must not be used, or the last safe one would vouch for it.
pub(crate) async fn note_keys(db: &Database, conn: &Connection) -> bool {
    let (db, id, safe) = (db.clone(), conn.remote_id(), crate::quantum::is_safe(conn));
    let noted =
        tokio::task::spawn_blocking(move || peers::set_quantum_safe(&db, &id.to_string(), safe))
            .await;
    safe || matches!(noted, Ok(Ok(())))
}

/// A paired machine just proved it is there, so anything waiting for its host to come back can
/// start. Costs one indexed read when nothing waits.
fn wake_waiters(db: &Database, id: &str) {
    if !hq_db::wake_waits::any_pending(db) {
        return;
    }
    // Only a machine that offers its gate is a host (`hq-tools` `bridge_hosts`): the phone, a hub
    // or a machine with no gate coming up wakes nothing.
    let name = hq_db::bridge_setup::get(db, id)
        .ok()
        .flatten()
        .filter(|s| !s.is_hub() && s.peer_offers)
        .map(|s| s.peer_name);
    if let Some(name) = name
        && let Err(e) = hq_db::wake_waits::fire_host_up(db, &name)
    {
        tracing::warn!(host = %name, "a wait for this host could not be raised: {e:#}");
    }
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
