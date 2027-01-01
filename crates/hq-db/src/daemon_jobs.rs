//! When each background job of the daemon last ran and whether it fails (`sql/303_daemon_jobs.sql`).
//! Writes are rare on purpose: a job that keeps going writes once in [`QUIET_SECS`], so a phone's
//! flash is not worn by a job that runs every minute.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

/// A job whose state has not changed is written again this long after its last write.
pub const QUIET_SECS: i64 = 10 * 60;
/// Failures are counted one by one up to this many, then written at the quiet pace.
const COUNTED: i64 = 5;
const MAX_ERROR: usize = 300;
/// The row the scheduler itself keeps, to show it is alive.
pub const SCHEDULER: &str = "scheduler";

/// How one run of a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran<'a> {
    Ok,
    /// Nothing is set up for it to work on, which is not a failure.
    Skipped(&'a str),
    Failed(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub interval_secs: i64,
    /// Since when this job is on the schedule.
    pub seen_at: i64,
    pub last_run_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub failures: i64,
    pub failing_since: Option<i64>,
    pub last_error: Option<String>,
    pub skipped: Option<String>,
}

/// Makes the table hold exactly the jobs on the schedule, so one that was switched off or removed
/// is not reported as stopped. History of the ones that stay is kept.
pub fn schedule(db: &Database, jobs: &[(&str, i64)], now: i64) -> Result<()> {
    db.with_conn(|c| {
        let kept = serde_json::to_string(&jobs.iter().map(|(name, _)| *name).collect::<Vec<_>>())?;
        c.execute(
            "DELETE FROM daemon_jobs WHERE name NOT IN (SELECT value FROM json_each(?1))",
            [&kept],
        )?;
        for (name, interval) in jobs {
            c.execute(
                "INSERT INTO daemon_jobs (name, interval_secs, seen_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(name) DO UPDATE SET interval_secs = excluded.interval_secs",
                params![name, interval, now],
            )?;
        }
        Ok(())
    })
}

/// Records how a run of `name` ended. A job that is not on the schedule is left out.
pub fn ran(db: &Database, name: &str, how: Ran<'_>, now: i64) -> Result<()> {
    let (ok, error, skipped) = match how {
        Ran::Ok => (true, None, None),
        Ran::Skipped(why) => (true, None, Some(clip(why))),
        Ran::Failed(why) => (false, Some(clip(why)), None),
    };
    db.with_conn(|c| {
        c.execute(
            "UPDATE daemon_jobs SET \
             last_run_at = ?2, \
             last_ok_at = CASE WHEN ?3 THEN ?2 ELSE last_ok_at END, \
             failures = CASE WHEN ?3 THEN 0 ELSE failures + 1 END, \
             failing_since = CASE WHEN ?3 THEN NULL ELSE COALESCE(failing_since, ?2) END, \
             last_error = ?4, \
             skipped = ?5 \
             WHERE name = ?1 AND (last_run_at IS NULL OR ?2 - last_run_at >= ?6 \
                OR (failures = 0) != ?3 OR (NOT ?3 AND failures < ?7) \
                OR skipped IS NOT ?5)",
            params![name, now, ok, error, skipped, QUIET_SECS, COUNTED],
        )?;
        Ok(())
    })
}

pub fn list(db: &Database) -> Result<Vec<Job>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT name, interval_secs, seen_at, last_run_at, last_ok_at, failures, \
             failing_since, last_error, skipped FROM daemon_jobs ORDER BY name",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Job {
                    name: r.get(0)?,
                    interval_secs: r.get(1)?,
                    seen_at: r.get(2)?,
                    last_run_at: r.get(3)?,
                    last_ok_at: r.get(4)?,
                    failures: r.get(5)?,
                    failing_since: r.get(6)?,
                    last_error: r.get(7)?,
                    skipped: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_ERROR).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(db: &Database, name: &str) -> Job {
        list(db)
            .unwrap()
            .into_iter()
            .find(|j| j.name == name)
            .unwrap()
    }

    #[test]
    fn a_steady_job_writes_rarely_and_a_change_at_once() {
        let db = Database::open_memory().unwrap();
        schedule(&db, &[("sample", 60)], 100).unwrap();
        ran(&db, "sample", Ran::Ok, 100).unwrap();
        ran(&db, "sample", Ran::Ok, 160).unwrap();
        assert_eq!(job(&db, "sample").last_run_at, Some(100));
        ran(&db, "sample", Ran::Failed("no route"), 220).unwrap();
        ran(&db, "sample", Ran::Failed("no route"), 280).unwrap();
        let failing = job(&db, "sample");
        assert_eq!((failing.failures, failing.failing_since), (2, Some(220)));
        assert_eq!(failing.last_ok_at, Some(100));
        ran(&db, "sample", Ran::Ok, 340).unwrap();
        let back = job(&db, "sample");
        assert_eq!(
            (back.failures, back.failing_since, back.last_ok_at),
            (0, None, Some(340))
        );
        ran(&db, "sample", Ran::Ok, 340 + QUIET_SECS).unwrap();
        assert_eq!(job(&db, "sample").last_run_at, Some(340 + QUIET_SECS));
    }

    #[test]
    fn a_job_taken_off_the_schedule_is_forgotten_and_the_rest_keep_their_history() {
        let db = Database::open_memory().unwrap();
        schedule(&db, &[("kept", 60), ("gone", 60)], 100).unwrap();
        ran(&db, "kept", Ran::Skipped("nothing set up"), 110).unwrap();
        schedule(&db, &[("kept", 120)], 200).unwrap();
        ran(&db, "gone", Ran::Ok, 210).unwrap();
        let jobs = list(&db).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            (jobs[0].interval_secs, jobs[0].seen_at, jobs[0].last_run_at),
            (120, 100, Some(110))
        );
        assert_eq!(jobs[0].skipped.as_deref(), Some("nothing set up"));
    }
}
