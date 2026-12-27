//! The runs of night testing (`sql/284_night_tests.sql`). Only `hq_tools::night_tests` writes here.

use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};

use crate::Database;

pub const RUNNING: &str = "running";
pub const DONE: &str = "done";
/// The helper ended without filing a verdict.
pub const NO_REPORT: &str = "no_report";
/// Its computer went away for good, for example in a power cut.
pub const INTERRUPTED: &str = "interrupted";
pub const TIMED_OUT: &str = "timed_out";
/// It never started.
pub const FAILED: &str = "failed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: i64,
    pub night: String,
    pub repo: String,
    pub kind: String,
    pub host: String,
    pub harness: String,
    pub session_id: String,
    pub state: String,
    pub faults: i64,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub done_seen_at: Option<i64>,
    pub note: String,
}

pub struct NewRun<'a> {
    pub night: &'a str,
    pub repo: &'a str,
    pub kind: &'a str,
    pub host: &'a str,
    pub harness: &'a str,
    pub session_id: &'a str,
    /// [`RUNNING`], or [`FAILED`] with `note` saying why.
    pub state: &'a str,
    pub note: &'a str,
}

const COLS: &str = "id, night, repo, kind, host, harness, session_id, state, faults, started_at, \
                    ended_at, done_seen_at, note";

fn run_of(r: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        night: r.get(1)?,
        repo: r.get(2)?,
        kind: r.get(3)?,
        host: r.get(4)?,
        harness: r.get(5)?,
        session_id: r.get(6)?,
        state: r.get(7)?,
        faults: r.get(8)?,
        started_at: r.get(9)?,
        ended_at: r.get(10)?,
        done_seen_at: r.get(11)?,
        note: r.get(12)?,
    })
}

pub fn insert(db: &Database, new: &NewRun, now: i64) -> Result<i64> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO night_test_runs \
             (night, repo, kind, host, harness, session_id, state, started_at, ended_at, note) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new.night,
                new.repo,
                new.kind,
                new.host,
                new.harness,
                new.session_id,
                new.state,
                now,
                (new.state != RUNNING).then_some(now),
                new.note
            ],
        )?;
        Ok(c.last_insert_rowid())
    })
}

/// Closes a running run. A run already closed stays as it is.
pub fn finish(db: &Database, id: i64, state: &str, faults: i64, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE night_test_runs SET state = ?2, faults = ?3, ended_at = ?4 \
             WHERE id = ?1 AND state = 'running'",
            params![id, state, faults, now],
        )?;
        Ok(())
    })
}

/// A run follows its helper when failover moves the work to another session.
pub fn move_to(db: &Database, id: i64, session_id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE night_test_runs SET session_id = ?2, done_seen_at = NULL WHERE id = ?1",
            params![id, session_id],
        )?;
        Ok(())
    })
}

pub fn note_done_seen(db: &Database, id: i64, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE night_test_runs SET done_seen_at = COALESCE(done_seen_at, ?2) WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    })
}

pub fn set_note(db: &Database, id: i64, note: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE night_test_runs SET note = ?2 WHERE id = ?1",
            params![id, note],
        )?;
        Ok(())
    })
}

fn query(db: &Database, filter: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Run>> {
    db.with_conn(|c| {
        let sql = format!("SELECT {COLS} FROM night_test_runs {filter} ORDER BY id");
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map(args, run_of)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn running(db: &Database) -> Result<Vec<Run>> {
    query(db, "WHERE state = 'running'", &[])
}

pub fn of_night(db: &Database, night: &str) -> Result<Vec<Run>> {
    query(db, "WHERE night = ?1", &[&night])
}

/// Runs cut off since `since`, whose helper may still be there.
pub fn cut_off_since(db: &Database, since: i64) -> Result<Vec<Run>> {
    query(
        db,
        "WHERE state = 'interrupted' AND ended_at >= ?1",
        &[&since],
    )
}

/// When each repository and kind last had its turn: a run that started and was not cut off,
/// whether or not it reported, so a job that never reports cannot take every night's runs.
pub fn last_turns(db: &Database) -> Result<Vec<(String, String, i64)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT repo, kind, MAX(started_at) FROM night_test_runs \
             WHERE state IN ('running', 'done', 'no_report', 'timed_out') \
             GROUP BY repo, kind",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Why nothing could start in `night`; empty once something did.
pub fn set_waiting(db: &Database, night: &str, why: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO night_test_nights (night, waiting) VALUES (?1, ?2) \
             ON CONFLICT(night) DO UPDATE SET waiting = excluded.waiting",
            params![night, why],
        )?;
        Ok(())
    })
}

pub fn mark_reported(db: &Database, night: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO night_test_nights (night, reported_at) VALUES (?1, ?2) \
             ON CONFLICT(night) DO UPDATE SET reported_at = excluded.reported_at",
            params![night, now],
        )?;
        Ok(())
    })
}

/// Nights with something to tell that have not been told, oldest first.
pub fn unreported(db: &Database) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT night FROM ( \
                 SELECT night FROM night_test_runs UNION SELECT night FROM night_test_nights \
             ) AS n \
             WHERE NOT EXISTS (SELECT 1 FROM night_test_nights t \
                               WHERE t.night = n.night AND t.reported_at IS NOT NULL) \
             ORDER BY night",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn waiting(db: &Database, night: &str) -> Result<String> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT waiting FROM night_test_nights WHERE night = ?1",
            params![night],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
    })
}

/// The newest night that has anything, for the owner who asks how it went.
pub fn latest_night(db: &Database) -> Result<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT MAX(night) FROM ( \
                 SELECT night FROM night_test_runs UNION SELECT night FROM night_test_nights)",
            [],
            |r| r.get(0),
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(night: &'a str, state: &'a str) -> NewRun<'a> {
        NewRun {
            night,
            repo: "owner/repo",
            kind: "gates",
            host: "native",
            harness: "codex",
            session_id: "s",
            state,
            note: "",
        }
    }

    #[test]
    fn a_closed_run_stays_closed_and_a_night_is_told_once() {
        let db = Database::open_memory().unwrap();
        let id = insert(&db, &new("2026-01-02", RUNNING), 10).unwrap();
        finish(&db, id, DONE, 2, 20).unwrap();
        finish(&db, id, TIMED_OUT, 0, 30).unwrap();
        let runs = of_night(&db, "2026-01-02").unwrap();
        assert_eq!((runs[0].state.as_str(), runs[0].faults), (DONE, 2));
        assert!(running(&db).unwrap().is_empty());
        assert_eq!(
            last_turns(&db).unwrap(),
            vec![("owner/repo".to_string(), "gates".to_string(), 10)]
        );
        set_waiting(&db, "2026-01-03", "no computer answered").unwrap();
        assert_eq!(unreported(&db).unwrap(), ["2026-01-02", "2026-01-03"]);
        mark_reported(&db, "2026-01-02", 40).unwrap();
        mark_reported(&db, "2026-01-03", 40).unwrap();
        assert!(unreported(&db).unwrap().is_empty());
        assert_eq!(latest_night(&db).unwrap().as_deref(), Some("2026-01-03"));
    }
}
