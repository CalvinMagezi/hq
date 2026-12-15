//! Helpers that are paused (`sql/211_helper_pauses.sql`, `docs/security/JOB_ENVELOPES.md`).
//! Pausing only ever narrows what a helper may do, so a halt, the dollar cap and the owner's Pause
//! all write here. Resuming widens it back, and only the owner's authenticated route calls
//! [`resume`] (a test in `crates/hq-web/src/envelope_api.rs` fails if a
//! tool names it).

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use crate::Database;

pub const BY_ANOMALY: &str = "anomaly";
pub const BY_SPEND: &str = "spend";
pub const BY_OWNER: &str = "owner";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pause {
    pub session_id: String,
    pub card_id: Option<String>,
    pub by: String,
    pub why: String,
    pub root: Option<String>,
    pub paused_at: i64,
}

/// Pauses `session`. True when it was not paused before, so the caller raises the one question.
pub fn pause(
    db: &Database,
    session: &str,
    card: Option<&str>,
    by: &str,
    why: &str,
    now: i64,
) -> Result<bool> {
    pause_with(db, session, card, (by, why, None), now)
}

/// [`pause`] for a helper taken down with the team of `root`: (by, why, root).
pub fn pause_with(
    db: &Database,
    session: &str,
    card: Option<&str>,
    (by, why, root): (&str, &str, Option<&str>),
    now: i64,
) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "INSERT OR IGNORE INTO helper_pauses (session_id, card_id, by, why, root, paused_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                session,
                card,
                by,
                why.chars().take(300).collect::<String>(),
                root,
                now
            ],
        )? > 0)
    })
}

pub fn is_paused(db: &Database, session: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM helper_pauses WHERE session_id = ?1 AND resumed_at IS NULL)",
            params![session],
            |r| r.get(0),
        )?)
    })
}

/// Lifts the pause. True when there was one. Owner routes only.
pub fn resume(db: &Database, session: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE helper_pauses SET resumed_at = ?2 WHERE session_id = ?1 AND resumed_at IS NULL",
            params![session, now],
        )? > 0)
    })
}

/// [`is_paused`] on an open connection.
pub fn is_paused_conn(c: &rusqlite::Connection, session: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM helper_pauses WHERE session_id = ?1 AND resumed_at IS NULL)",
        params![session],
        |r| r.get(0),
    )?)
}

/// [`resume_team`] on an open connection.
pub fn resume_team_conn(c: &rusqlite::Connection, root: &str, now: i64) -> Result<usize> {
    Ok(c.execute(
        "UPDATE helper_pauses SET resumed_at = ?2
         WHERE resumed_at IS NULL AND (session_id = ?1 OR root = ?1)",
        params![root, now],
    )?)
}

/// Lifts the pause of `root` and of every helper paused with its team. Owner routes only. Returns
/// the helpers that were paused, `root` first.
pub fn resume_team(db: &Database, root: &str, now: i64) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT session_id FROM helper_pauses
             WHERE resumed_at IS NULL AND (session_id = ?1 OR root = ?1)
             ORDER BY (session_id = ?1) DESC, paused_at",
        )?;
        let ids = stmt
            .query_map(params![root], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        c.execute(
            "UPDATE helper_pauses SET resumed_at = ?2
             WHERE resumed_at IS NULL AND (session_id = ?1 OR root = ?1)",
            params![root, now],
        )?;
        Ok(ids)
    })
}

/// Every helper paused now, oldest first.
pub fn open(db: &Database) -> Result<Vec<Pause>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT session_id, card_id, by, why, root, paused_at FROM helper_pauses
             WHERE resumed_at IS NULL ORDER BY paused_at",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Pause {
                session_id: r.get(0)?,
                card_id: r.get(1)?,
                by: r.get(2)?,
                why: r.get(3)?,
                root: r.get(4)?,
                paused_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// How many times `card`'s helpers were paused, for the return brief.
pub fn count_for_card(db: &Database, card: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM helper_pauses WHERE card_id = ?1",
            params![card],
            |r| r.get(0),
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_recorded_once_and_lifted_by_a_resume() {
        let db = Database::open_memory().unwrap();
        assert!(!is_paused(&db, "h1").unwrap());
        assert!(pause(&db, "h1", Some("c1"), BY_ANOMALY, "asked for a key", 10).unwrap());
        assert!(!pause(&db, "h1", Some("c1"), BY_SPEND, "again", 11).unwrap());
        assert!(is_paused(&db, "h1").unwrap());
        assert_eq!(open(&db).unwrap().len(), 1);
        assert_eq!(open(&db).unwrap()[0].by, BY_ANOMALY);
        assert!(resume(&db, "h1", 20).unwrap());
        assert!(!resume(&db, "h1", 21).unwrap());
        assert!(!is_paused(&db, "h1").unwrap());
        // It can be paused again, and both pauses are kept for the brief.
        assert!(pause(&db, "h1", Some("c1"), BY_OWNER, "", 30).unwrap());
        assert_eq!(count_for_card(&db, "c1").unwrap(), 2);
        assert_eq!(count_for_card(&db, "c2").unwrap(), 0);
    }

    #[test]
    fn a_team_pauses_together_and_one_resume_brings_it_back() {
        let db = Database::open_memory().unwrap();
        pause_with(&db, "lead", None, (BY_OWNER, "", None), 10).unwrap();
        pause_with(&db, "w1", None, (BY_OWNER, "", Some("lead")), 10).unwrap();
        pause_with(&db, "w2", None, (BY_OWNER, "", Some("lead")), 10).unwrap();
        pause_with(&db, "other", None, (BY_OWNER, "", None), 10).unwrap();
        let back = resume_team(&db, "lead", 20).unwrap();
        assert_eq!(back[0], "lead");
        assert_eq!(back.len(), 3);
        assert!(is_paused(&db, "other").unwrap());
        assert!(!is_paused(&db, "w2").unwrap());
    }
}
