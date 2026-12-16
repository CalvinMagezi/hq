//! Resume points of native `hq-edge` sessions and the offline dispatch queue
//! (`sql/218_edge_checkpoints.sql`). The machine in `hq_tools::harness_session::edge` writes a
//! checkpoint after each coder step; a restart or a network drop reads it back instead of
//! starting over. The patch and baseline texts are opaque JSON here: the machine owns their shape.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checkpoint {
    pub session_id: String,
    pub phase: String,
    pub branch: String,
    pub attempt: i64,
    pub patches: String,
    pub baseline: String,
}

/// Writes (or replaces) the session's one checkpoint.
pub fn save(conn: &Connection, cp: &Checkpoint) -> Result<()> {
    conn.execute(
        "INSERT INTO edge_checkpoints (session_id, phase, branch, attempt, patches, baseline)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(session_id) DO UPDATE SET phase = ?2, branch = ?3, attempt = ?4,
             patches = ?5, baseline = ?6, updated_at = datetime('now')",
        params![
            cp.session_id,
            cp.phase,
            cp.branch,
            cp.attempt,
            cp.patches,
            cp.baseline
        ],
    )?;
    Ok(())
}

pub fn load(conn: &Connection, session_id: &str) -> Result<Option<Checkpoint>> {
    Ok(conn
        .query_row(
            "SELECT session_id, phase, branch, attempt, patches, baseline
             FROM edge_checkpoints WHERE session_id = ?1",
            params![session_id],
            |r| {
                Ok(Checkpoint {
                    session_id: r.get(0)?,
                    phase: r.get(1)?,
                    branch: r.get(2)?,
                    attempt: r.get(3)?,
                    patches: r.get(4)?,
                    baseline: r.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Moves only the phase, for the steps that change nothing on disk (waiting for CI).
pub fn set_phase(conn: &Connection, session_id: &str, phase: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_checkpoints SET phase = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![phase, session_id],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, session_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM edge_checkpoints WHERE session_id = ?1",
        params![session_id],
    )?;
    Ok(())
}

/// Adds network bytes to a session's running total.
pub fn add_bytes(conn: &Connection, session_id: &str, bytes: u64) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET bytes_transferred = bytes_transferred + ?1,
             updated_at = datetime('now') WHERE session_id = ?2",
        params![i64::try_from(bytes).unwrap_or(i64::MAX), session_id],
    )?;
    Ok(())
}

pub fn bytes_transferred(conn: &Connection, session_id: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT bytes_transferred FROM edge_sessions WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub const QUEUE_PENDING: &str = "pending";
pub const QUEUE_DISPATCHED: &str = "dispatched";
pub const QUEUE_FAILED: &str = "failed";

/// Attempts a queued request gets before it is parked as failed.
pub const QUEUE_MAX_ATTEMPTS: i64 = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Queued {
    pub id: i64,
    pub args: String,
    pub repo: Option<String>,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub session_id: Option<String>,
}

fn queued(r: &rusqlite::Row) -> rusqlite::Result<Queued> {
    Ok(Queued {
        id: r.get(0)?,
        args: r.get(1)?,
        repo: r.get(2)?,
        status: r.get(3)?,
        attempts: r.get(4)?,
        last_error: r.get(5)?,
        session_id: r.get(6)?,
    })
}

const QCOLS: &str = "id, args, repo, status, attempts, last_error, session_id";

/// Queues a spawn request (its arguments as JSON text); returns its id.
pub fn enqueue(conn: &Connection, args: &str, repo: Option<&str>) -> Result<i64> {
    conn.execute(
        "INSERT INTO edge_offline_queue (args, repo) VALUES (?1, ?2)",
        params![args, repo],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Pending requests, oldest first.
pub fn pending(conn: &Connection) -> Result<Vec<Queued>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {QCOLS} FROM edge_offline_queue WHERE status = 'pending' ORDER BY id"
    ))?;
    Ok(stmt
        .query_map([], queued)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_queued(conn: &Connection, id: i64) -> Result<Option<Queued>> {
    Ok(conn
        .query_row(
            &format!("SELECT {QCOLS} FROM edge_offline_queue WHERE id = ?1"),
            params![id],
            queued,
        )
        .optional()?)
}

pub fn mark_dispatched(conn: &Connection, id: i64, session_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_offline_queue SET status = 'dispatched', session_id = ?1,
             attempts = attempts + 1, dispatched_at = datetime('now') WHERE id = ?2",
        params![session_id, id],
    )?;
    Ok(())
}

/// Records a failed attempt. `permanent` (or the attempt cap) parks the request as failed;
/// otherwise it stays pending for the next sweep.
pub fn mark_attempt_failed(conn: &Connection, id: i64, error: &str, permanent: bool) -> Result<()> {
    let error: String = error.chars().take(1_000).collect();
    conn.execute(
        "UPDATE edge_offline_queue SET attempts = attempts + 1, last_error = ?1,
             status = CASE WHEN ?2 = 1 OR attempts + 1 >= ?3 THEN 'failed' ELSE 'pending' END
         WHERE id = ?4",
        params![error, i64::from(permanent), QUEUE_MAX_ATTEMPTS, id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn cp(phase: &str, patches: &str) -> Checkpoint {
        Checkpoint {
            session_id: "hs-e".into(),
            phase: phase.into(),
            branch: "hq/x".into(),
            attempt: 1,
            patches: patches.into(),
            baseline: "{}".into(),
        }
    }

    #[test]
    fn a_checkpoint_is_replaced_not_duplicated_and_can_be_dropped() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert!(load(c, "hs-e")?.is_none());
            save(c, &cp("editing", "[]"))?;
            save(c, &cp("waiting_ci", "[{\"path\":\"a\"}]"))?;
            let got = load(c, "hs-e")?.unwrap();
            assert_eq!(got.phase, "waiting_ci");
            assert_eq!(got.patches, "[{\"path\":\"a\"}]");
            set_phase(c, "hs-e", "publishing")?;
            assert_eq!(load(c, "hs-e")?.unwrap().phase, "publishing");
            delete(c, "hs-e")?;
            assert!(load(c, "hs-e")?.is_none());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn bytes_add_up_on_the_session() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            crate::edge_sessions::insert(c, "hs-e", "o/r", "hq/x", None, "cloning", 3)?;
            add_bytes(c, "hs-e", 1_000)?;
            add_bytes(c, "hs-e", 234)?;
            assert_eq!(bytes_transferred(c, "hs-e")?, 1_234);
            assert_eq!(
                crate::edge_sessions::get(c, "hs-e")?
                    .unwrap()
                    .bytes_transferred,
                1_234
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_queue_keeps_order_and_parks_a_request_that_keeps_failing() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let a = enqueue(c, "{\"prompt\":\"a\"}", Some("o/r"))?;
            let b = enqueue(c, "{\"prompt\":\"b\"}", None)?;
            assert_eq!(
                pending(c)?.iter().map(|q| q.id).collect::<Vec<_>>(),
                vec![a, b]
            );
            mark_dispatched(c, a, "hs-1")?;
            assert_eq!(pending(c)?.len(), 1);
            assert_eq!(
                get_queued(c, a)?.unwrap().session_id.as_deref(),
                Some("hs-1")
            );
            for _ in 0..QUEUE_MAX_ATTEMPTS - 1 {
                mark_attempt_failed(c, b, "offline", false)?;
                assert_eq!(get_queued(c, b)?.unwrap().status, QUEUE_PENDING);
            }
            mark_attempt_failed(c, b, "offline", false)?;
            assert_eq!(get_queued(c, b)?.unwrap().status, QUEUE_FAILED);
            Ok(())
        })
        .unwrap();
    }
}
