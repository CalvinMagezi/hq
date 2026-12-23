//! Lane-failover attempts (`sql/219_failover_attempts.sql`): one row per failed helper HQ tried to
//! move, written before the move starts and settled when it ends. A move cut off in between (the
//! session supervisor's sweep timeout drops it) leaves a `started` row the next sweep finds.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

pub const STARTED: &str = "started";
pub const MOVED: &str = "moved";
pub const DECLINED: &str = "declined";
/// Retries ran out, or the move can no longer be tried: the owner was told.
pub const GAVE_UP: &str = "gave_up";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub session_id: String,
    pub nonce: String,
    pub status: String,
    pub tries: i64,
    pub failure: String,
    pub replacement_id: Option<String>,
    pub note: Option<String>,
    pub started_at: i64,
    pub updated_at: i64,
}

const COLS: &str =
    "session_id, nonce, status, tries, failure, replacement_id, note, started_at, updated_at";

fn read(r: &Row<'_>) -> rusqlite::Result<Attempt> {
    Ok(Attempt {
        session_id: r.get(0)?,
        nonce: r.get(1)?,
        status: r.get(2)?,
        tries: r.get(3)?,
        failure: r.get(4)?,
        replacement_id: r.get(5)?,
        note: r.get(6)?,
        started_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

/// The tail of the replacement's session id for `session_id`: ten hex digits, the room a host agent
/// name leaves. The same failed session always gets the same one, so two tries for it can never
/// start two different replacements.
pub fn nonce_for(session_id: &str) -> String {
    let digest = Sha256::digest(session_id.as_bytes());
    digest[..5].iter().map(|b| format!("{b:02x}")).collect()
}

/// Records that a move of `session_id` is beginning. A row that was `started` is a retry and
/// counts one more try; one that ended starts over; one that `moved` is left alone, and the caller
/// reads its status.
pub fn begin(c: &Connection, session_id: &str, failure: &str, now: i64) -> Result<Attempt> {
    c.execute(
        "INSERT INTO failover_attempts (session_id, nonce, status, tries, failure, started_at, updated_at)
         VALUES (?1, ?2, 'started', 1, ?3, ?4, ?4)
         ON CONFLICT(session_id) DO UPDATE SET
             tries = CASE WHEN status = 'started' THEN tries + 1 ELSE 1 END,
             status = 'started', failure = excluded.failure, note = NULL,
             started_at = excluded.started_at, updated_at = excluded.updated_at
         WHERE status <> 'moved'",
        params![session_id, nonce_for(session_id), failure, now],
    )?;
    Ok(get(c, session_id)?.expect("the row was just written"))
}

pub fn get(c: &Connection, session_id: &str) -> Result<Option<Attempt>> {
    Ok(c.query_row(
        &format!("SELECT {COLS} FROM failover_attempts WHERE session_id = ?1"),
        [session_id],
        read,
    )
    .optional()?)
}

/// Moves still marked as under way, oldest first.
pub fn list_started(c: &Connection) -> Result<Vec<Attempt>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {COLS} FROM failover_attempts WHERE status = 'started' ORDER BY started_at, session_id"
    ))?;
    let rows = stmt.query_map([], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Ends the attempt with `status`. Only a `started` row is settled, so a late finisher cannot undo
/// what a recovery pass recorded.
pub fn settle(
    c: &Connection,
    session_id: &str,
    status: &str,
    replacement_id: Option<&str>,
    note: Option<&str>,
    now: i64,
) -> Result<bool> {
    let n = c.execute(
        "UPDATE failover_attempts SET status = ?2, replacement_id = ?3, note = ?4, updated_at = ?5
         WHERE session_id = ?1 AND status = 'started'",
        params![session_id, status, replacement_id, note, now],
    )?;
    Ok(n > 0)
}

/// The session a move already started for this attempt, if one landed: its id ends in the nonce.
/// A live (`running`) one is preferred over any ended one, so a row an earlier launch left behind
/// after failing late (stopped, exited) is never adopted while a working replacement exists; the
/// newest ended one stands in only when nothing is live.
pub fn landed_replacement(c: &Connection, nonce: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT id FROM harness_sessions WHERE id LIKE 'hs-%-' || ?1
         ORDER BY (status = 'running') DESC, created_at DESC, id LIMIT 1",
        [nonce],
        |r| r.get(0),
    )
    .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn begin_counts_retries_and_never_reopens_a_move() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let first = begin(c, "hs-a-1", "{}", 100)?;
            assert_eq!((first.tries, first.status.as_str()), (1, STARTED));
            assert_eq!(first.nonce, nonce_for("hs-a-1"));
            assert_eq!(first.nonce.len(), 10);
            assert_eq!(begin(c, "hs-a-1", "{}", 200)?.tries, 2);
            assert_eq!(list_started(c)?.len(), 1);

            assert!(settle(c, "hs-a-1", DECLINED, None, Some("why"), 300)?);
            assert!(!settle(c, "hs-a-1", MOVED, Some("x"), None, 301)?);
            assert!(list_started(c)?.is_empty());
            // A later failure of the same session starts over.
            assert_eq!(begin(c, "hs-a-1", "{}", 400)?.tries, 1);

            assert!(settle(c, "hs-a-1", MOVED, Some("hs-b-2"), None, 500)?);
            let kept = begin(c, "hs-a-1", "{}", 600)?;
            assert_eq!(kept.status, MOVED);
            assert_eq!(kept.replacement_id.as_deref(), Some("hs-b-2"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_nonce_finds_the_replacement_that_landed() {
        let db = Database::open_memory().unwrap();
        let nonce = nonce_for("hs-a-1");
        db.with_conn(|c| {
            assert_eq!(landed_replacement(c, &nonce)?, None);
            crate::harness_sessions_registry::insert(
                c,
                &crate::harness_sessions_registry::NewSession {
                    id: &format!("hs-codex-{nonce}"),
                    harness: "codex",
                    label: "x",
                    cwd: "/w",
                    mission_id: None,
                    placement: crate::harness_sessions_registry::Placement {
                        host: "laptop",
                        agent_name: "a",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            assert_eq!(
                landed_replacement(c, &nonce)?,
                Some(format!("hs-codex-{nonce}"))
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_live_replacement_is_adopted_over_an_ended_one() {
        use crate::harness_sessions_registry as reg;
        let db = Database::open_memory().unwrap();
        let nonce = nonce_for("hs-a-1");
        let add = |c: &Connection, harness: &str, status: &str| -> Result<()> {
            let id = format!("hs-{harness}-{nonce}");
            reg::insert(
                c,
                &reg::NewSession {
                    id: &id,
                    harness,
                    label: "x",
                    cwd: "/w",
                    mission_id: None,
                    placement: reg::Placement {
                        host: "laptop",
                        agent_name: &id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            reg::set_status(c, &id, status)
        };
        db.with_conn(|c| {
            // Ids sort the ended ones first, so only the status can put the live one ahead.
            add(c, "aaa", reg::STATUS_STOPPED)?;
            add(c, "bbb", reg::STATUS_EXITED)?;
            // Times are whole seconds: without this the second one is sometimes the newer.
            c.execute(
                "UPDATE harness_sessions SET created_at = '2026-01-01 00:00:00'",
                [],
            )?;
            assert_eq!(
                landed_replacement(c, &nonce)?,
                Some(format!("hs-aaa-{nonce}")),
                "with nothing live, an ended one still stands for the move"
            );
            add(c, "zzz", reg::STATUS_RUNNING)?;
            assert_eq!(
                landed_replacement(c, &nonce)?,
                Some(format!("hs-zzz-{nonce}"))
            );
            Ok(())
        })
        .unwrap();
    }
}
