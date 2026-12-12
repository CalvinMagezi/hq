//! Calls parked after the owner did not answer within the turn's wait (`sql/206_parked_calls.sql`).
//!
//! The governance layer parks a call; the web server starts a turn when the owner answers, tells
//! the owner when a request expires, and drops every row on "Stop everything". Nothing here
//! approves anything: an approval is still the signed item the call's gate spends.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

pub const PARKED: &str = "parked";
pub const RESUMING: &str = "resuming";
pub const RESUMED: &str = "resumed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    pub id: String,
    pub scope: String,
    pub dedup_key: String,
    pub tool: String,
    pub args_json: String,
    pub tainted: bool,
    pub status: String,
    pub created_at: i64,
    pub expires_at: i64,
}

const COLS: &str = "id, scope, dedup_key, tool, args_json, tainted, status, created_at, expires_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Parked> {
    Ok(Parked {
        id: r.get(0)?,
        scope: r.get(1)?,
        dedup_key: r.get(2)?,
        tool: r.get(3)?,
        args_json: r.get(4)?,
        tainted: r.get::<_, i64>(5)? != 0,
        status: r.get(6)?,
        created_at: r.get(7)?,
        expires_at: r.get(8)?,
    })
}

/// Parks the call behind `dedup_key`. Asking the same call again (a fresh request after an
/// expiry) parks it afresh.
pub fn park(
    db: &Database,
    scope: &str,
    dedup_key: &str,
    tool: &str,
    args_json: &str,
    tainted: bool,
    expires_at: i64,
) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO parked_calls
               (id, scope, dedup_key, tool, args_json, tainted, status, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'parked', ?7, ?8)
             ON CONFLICT(dedup_key) DO UPDATE SET status = 'parked', tainted = excluded.tainted,
                 created_at = excluded.created_at, expires_at = excluded.expires_at,
                 settled_at = NULL
             WHERE parked_calls.status NOT IN ('parked', 'resuming')",
            params![
                uuid::Uuid::new_v4().to_string(),
                scope,
                dedup_key,
                tool,
                args_json,
                tainted as i64,
                now,
                expires_at
            ],
        )?;
        Ok(())
    })
}

/// Every call still parked, oldest first.
pub fn list_parked(db: &Database) -> Result<Vec<Parked>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLS} FROM parked_calls WHERE status = 'parked' ORDER BY created_at, rowid"
        ))?;
        Ok(stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// How many calls of this chat are parked.
pub fn count_parked(db: &Database, scope: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM parked_calls WHERE scope = ?1 AND status = 'parked'",
            [scope],
            |r| r.get(0),
        )?)
    })
}

/// The row for one request, in any status.
pub fn get(db: &Database, dedup_key: &str) -> Result<Option<Parked>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLS} FROM parked_calls WHERE dedup_key = ?1"),
            [dedup_key],
            row,
        )
        .optional()?)
    })
}

/// Takes a parked call for the pass that will report on it. False when another pass has it, or it
/// was cancelled meanwhile, so a call is never reported twice.
pub fn claim(db: &Database, id: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE parked_calls SET status = 'resuming' WHERE id = ?1 AND status = 'parked'",
            [id],
        )? > 0)
    })
}

/// Gives a claimed call back (the chat was busy).
pub fn release(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET status = 'parked' WHERE id = ?1 AND status = 'resuming'",
            [id],
        )?;
        Ok(())
    })
}

/// Ends a call's parking with its outcome (`resumed`, `declined`, `expired`, `retired`, `spent`).
/// Never moves a cancelled row.
pub fn settle(db: &Database, id: &str, status: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE parked_calls SET status = ?2, settled_at = ?3
             WHERE id = ?1 AND status IN ('parked', 'resuming')",
            params![id, status, chrono::Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

/// "Stop everything": nothing parked will start a turn. Returns how many were open.
pub fn cancel_all(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE parked_calls SET status = 'cancelled', settled_at = ?1
             WHERE status IN ('parked', 'resuming')",
            [chrono::Utc::now().timestamp()],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    fn park_one(db: &Database, key: &str) {
        park(
            db,
            "web:t1",
            key,
            "bash",
            r#"{"command":"ls"}"#,
            false,
            i64::MAX / 2,
        )
        .unwrap();
    }

    #[test]
    fn a_parked_call_is_claimed_once_and_released() {
        let db = db();
        park_one(&db, "k1");
        let row = list_parked(&db).unwrap().remove(0);
        assert!(claim(&db, &row.id).unwrap());
        assert!(!claim(&db, &row.id).unwrap(), "claimed twice");
        assert!(list_parked(&db).unwrap().is_empty());
        release(&db, &row.id).unwrap();
        assert_eq!(list_parked(&db).unwrap().len(), 1);
    }

    #[test]
    fn parking_the_same_request_twice_keeps_one_row() {
        let db = db();
        park_one(&db, "k1");
        park_one(&db, "k1");
        assert_eq!(count_parked(&db, "web:t1").unwrap(), 1);
    }

    #[test]
    fn cancel_all_stops_parked_and_claimed_rows_and_settle_cannot_revive_them() {
        let db = db();
        park_one(&db, "k1");
        park_one(&db, "k2");
        let first = list_parked(&db).unwrap().remove(0);
        assert!(claim(&db, &first.id).unwrap());
        assert_eq!(cancel_all(&db).unwrap(), 2);
        settle(&db, &first.id, RESUMED).unwrap();
        assert_eq!(get(&db, "k1").unwrap().unwrap().status, "cancelled");
        assert!(list_parked(&db).unwrap().is_empty());
    }

    #[test]
    fn a_settled_call_parks_again_when_asked_again() {
        let db = db();
        park_one(&db, "k1");
        let id = list_parked(&db).unwrap().remove(0).id;
        settle(&db, &id, "expired").unwrap();
        park(&db, "web:t1", "k1", "bash", "{}", true, i64::MAX / 2 + 5).unwrap();
        let again = get(&db, "k1").unwrap().unwrap();
        assert_eq!(again.status, PARKED);
        assert!(again.tainted);
    }
}
