//! The hub lease on a device that has a vault: the newest term its voter promised (see `hq-lease`).
//! One row, written before a vote is said out loud, so a restart cannot forget a promise.

use anyhow::{Context, Result};
use hq_lease::{VoterState, VoterStore};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Database;

/// Tables that describe this device and must never be copied onto another hub with a snapshot: a
/// standby that took the leader's promise as its own would vote with the leader's memory. The
/// replication slice (`hq/hub/1`) skips these; add a table here when it is per device.
pub const DEVICE_ONLY_TABLES: &[&str] = &["hub_term"];

pub fn load(conn: &Connection) -> Result<VoterState> {
    let row = conn
        .query_row(
            "SELECT term, leader_node, granted_at, expires_at FROM hub_term WHERE id = 1",
            [],
            |r| {
                Ok(VoterState {
                    term: r.get::<_, i64>(0)? as u64,
                    holder: r.get(1)?,
                    granted_at_ms: r.get::<_, i64>(2)? as u64,
                    expires_at_ms: r.get::<_, i64>(3)? as u64,
                })
            },
        )
        .optional()
        .context("reading the hub term")?;
    Ok(row.unwrap_or_default())
}

pub fn save(conn: &Connection, state: &VoterState) -> Result<()> {
    conn.execute(
        "INSERT INTO hub_term (id, term, leader_node, granted_at, expires_at)
              VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET term = excluded.term, leader_node = excluded.leader_node,
                granted_at = excluded.granted_at, expires_at = excluded.expires_at",
        params![
            state.term as i64,
            state.holder,
            state.granted_at_ms as i64,
            state.expires_at_ms as i64
        ],
    )
    .context("saving the hub term")?;
    Ok(())
}

/// The voter's promise kept in the vault database.
pub struct DbVoterStore(pub Database);

impl VoterStore for DbVoterStore {
    fn load(&self) -> std::io::Result<VoterState> {
        self.0.with_conn(load).map_err(std::io::Error::other)
    }

    fn save(&self, state: &VoterState) -> std::io::Result<()> {
        self.0
            .with_conn(|c| save(c, state))
            .map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_lease::{Reply, Request, SharedVoter};

    #[test]
    fn an_empty_table_is_a_voter_that_promised_nothing() {
        let db = Database::open_memory().unwrap();
        assert_eq!(db.with_conn(load).unwrap(), VoterState::default());
    }

    #[test]
    fn a_promise_is_kept_and_overwritten_in_place() {
        let db = Database::open_memory().unwrap();
        let state = VoterState {
            term: 3,
            holder: Some("mac".into()),
            granted_at_ms: 10,
            expires_at_ms: 90_010,
        };
        db.with_conn(|c| save(c, &state)).unwrap();
        assert_eq!(db.with_conn(load).unwrap(), state);
        let next = VoterState {
            term: 4,
            holder: None,
            ..state
        };
        db.with_conn(|c| save(c, &next)).unwrap();
        assert_eq!(db.with_conn(load).unwrap(), next);
        let rows: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM hub_term", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn a_voter_over_the_database_remembers_its_vote_after_a_restart() {
        let db = Database::open_memory().unwrap();
        let first = SharedVoter::open(DbVoterStore(db.clone()), || 1_000).unwrap();
        let ask = Request::Acquire {
            term: 1,
            node: "mac".into(),
        };
        assert!(matches!(first.handle(&ask), Reply::Granted { .. }));
        // A new process opens the same database: the seat is still held, and term 1 is spent.
        let second = SharedVoter::open(DbVoterStore(db), || 2_000).unwrap();
        let rival = Request::Acquire {
            term: 2,
            node: "note".into(),
        };
        assert!(matches!(
            second.handle(&rival),
            Reply::Denied { term: 1, .. }
        ));
    }

    #[test]
    fn the_table_is_on_the_list_a_snapshot_never_carries() {
        assert!(DEVICE_ONLY_TABLES.contains(&"hub_term"));
    }
}
