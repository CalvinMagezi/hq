//! Background commands on the owner's computers (`sql/198_host_jobs.sql`): `host_run` with
//! `background: true` records one row when the pane starts, and the daemon's pass marks it ended,
//! posts one line in the chat that asked (a topic's, else main), and removes the pane a day later. Never leaves the device.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostJob {
    pub pane: String,
    pub host: String,
    pub cwd: String,
    pub command: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub exit_code: Option<i64>,
    pub end_reason: Option<String>,
    /// The chat that asked for the run.
    pub owner_thread: Option<String>,
    /// When Stop everything asked for it to end; the pass keeps trying until it has.
    pub stop_asked_at: Option<i64>,
}

const COLUMNS: &str = "pane, host, cwd, command, started_at, ended_at, exit_code, end_reason, \
     owner_thread, stop_asked_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<HostJob> {
    Ok(HostJob {
        pane: r.get(0)?,
        host: r.get(1)?,
        cwd: r.get(2)?,
        command: r.get(3)?,
        started_at: r.get(4)?,
        ended_at: r.get(5)?,
        exit_code: r.get(6)?,
        end_reason: r.get(7)?,
        owner_thread: r.get(8)?,
        stop_asked_at: r.get(9)?,
    })
}

pub fn start(
    db: &Database,
    host: &str,
    pane: &str,
    cwd: &str,
    command: &str,
    owner_thread: Option<&str>,
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO host_jobs (pane, host, cwd, command, started_at, owner_thread) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![pane, host, cwd, command, now, owner_thread],
        )?;
        Ok(())
    })
}

/// Every job whose pane name starts with `prefix`, newest first: the jobs of one full pass.
pub fn with_pane_prefix(db: &Database, prefix: &str) -> Result<Vec<HostJob>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM host_jobs WHERE substr(pane, 1, ?2) = ?1
             ORDER BY started_at DESC, pane"
        ))?;
        let rows = stmt
            .query_map(
                params![prefix, i64::try_from(prefix.len()).unwrap_or(0)],
                row,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    })
}

/// Marks a running job as one Stop everything could not reach yet.
pub fn owe_stop(db: &Database, host: &str, pane: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE host_jobs SET stop_asked_at = ?3 \
             WHERE host = ?1 AND pane = ?2 AND ended_at IS NULL AND stop_asked_at IS NULL",
            params![host, pane, now],
        )?;
        Ok(())
    })
}

/// Jobs whose end has not been seen yet, oldest first.
pub fn running(db: &Database) -> Result<Vec<HostJob>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM host_jobs WHERE ended_at IS NULL ORDER BY started_at"
        ))?;
        let rows = stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Marks the job ended. `false` when another pass already did, so the chat line is posted once.
pub fn end(
    db: &Database,
    host: &str,
    pane: &str,
    exit_code: Option<i64>,
    reason: &str,
    now: i64,
) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE host_jobs SET ended_at = ?3, exit_code = ?4, end_reason = ?5 \
             WHERE host = ?1 AND pane = ?2 AND ended_at IS NULL",
            params![host, pane, now, exit_code, reason],
        )?;
        Ok(n == 1)
    })
}

/// Ended jobs whose pane is still on the host and ended before `before`.
pub fn to_remove(db: &Database, before: i64) -> Result<Vec<HostJob>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM host_jobs \
             WHERE ended_at IS NOT NULL AND ended_at < ?1 AND removed_at IS NULL ORDER BY ended_at"
        ))?;
        let rows = stmt
            .query_map(params![before], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub fn removed(db: &Database, host: &str, pane: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE host_jobs SET removed_at = ?3 WHERE host = ?1 AND pane = ?2",
            params![host, pane, now],
        )?;
        Ok(())
    })
}

pub fn get(db: &Database, host: &str, pane: &str) -> Result<Option<HostJob>> {
    db.with_conn(|c| {
        let job = c
            .query_row(
                &format!("SELECT {COLUMNS} FROM host_jobs WHERE host = ?1 AND pane = ?2"),
                params![host, pane],
                row,
            )
            .optional()?;
        Ok(job)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_ends_once_and_is_removed_a_day_later() {
        let db = Database::open_memory().unwrap();
        start(
            &db,
            "mac",
            "job-a",
            "/Users/alice/app",
            "cargo test",
            Some("t1"),
            100,
        )
        .unwrap();
        assert_eq!(running(&db).unwrap().len(), 1);
        assert!(end(&db, "mac", "job-a", Some(0), "exited", 200).unwrap());
        assert!(!end(&db, "mac", "job-a", Some(1), "exited", 300).unwrap());
        assert!(running(&db).unwrap().is_empty());
        let job = get(&db, "mac", "job-a").unwrap().unwrap();
        assert_eq!(job.exit_code, Some(0));
        assert_eq!(job.owner_thread.as_deref(), Some("t1"));
        assert!(to_remove(&db, 150).unwrap().is_empty());
        assert_eq!(to_remove(&db, 201).unwrap().len(), 1);
        removed(&db, "mac", "job-a", 400).unwrap();
        assert!(to_remove(&db, 1_000).unwrap().is_empty());
    }
}
