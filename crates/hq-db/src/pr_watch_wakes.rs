//! Wakes raised when a `pr_watch` settles (`sql/215_pr_watch_wakes.sql`). The daemon's sweep
//! [`add`]s one per pull request, outcome, commit and attempt; the web driver [`claim`]s them and
//! starts a turn in the owning chat. A second add of the same state is ignored, and a claim hands
//! each row to one caller. Never leaves the device.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

pub const FAILED: &str = "failed";
pub const GREEN: &str = "green";
/// A claim with no outcome after this long is handed out again.
const STALE_CLAIM_SECS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wake {
    pub id: String,
    pub watch_id: String,
    pub owner_thread: Option<String>,
    pub repo: String,
    pub number: u64,
    pub outcome: String,
    pub sha: String,
    pub attempt: i64,
    pub checks: Vec<String>,
    pub others: Vec<String>,
    pub host: Option<String>,
    pub created_at: i64,
}

impl Wake {
    pub fn pr(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }
}

pub struct NewWake<'a> {
    pub watch_id: &'a str,
    pub owner_thread: Option<&'a str>,
    pub repo: &'a str,
    pub number: u64,
    pub outcome: &'a str,
    pub sha: &'a str,
    pub attempt: i64,
    pub checks: &'a [String],
    pub others: &'a [String],
    pub host: Option<&'a str>,
    pub now: i64,
}

/// Records a wake. `false` when the same pull request, outcome, commit and attempt already woke.
pub fn add(db: &Database, w: &NewWake<'_>) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "INSERT OR IGNORE INTO pr_watch_wakes (id, watch_id, owner_thread, repo, number, outcome, sha, attempt, checks, others, host, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                uuid::Uuid::new_v4().to_string(),
                w.watch_id,
                w.owner_thread,
                w.repo,
                w.number as i64,
                w.outcome,
                w.sha,
                w.attempt,
                serde_json::to_string(w.checks)?,
                serde_json::to_string(w.others)?,
                w.host,
                w.now
            ],
        )?;
        Ok(n == 1)
    })
}

/// Any wake not yet claimed (one cheap query for the web pass).
pub fn any_due(db: &Database, now: i64) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM pr_watch_wakes WHERE done_as IS NULL AND (claimed_at IS NULL OR claimed_at < ?1))",
            params![now - STALE_CLAIM_SECS],
            |r| r.get::<_, i64>(0),
        )? != 0)
    })
    .unwrap_or(false)
}

/// Seconds until an open wake is due: 0 when one is waiting now, the rest of a claim's time when
/// one is held, None when nothing is open. The longest a loop that sleeps between changes waits.
pub fn next_due_in(db: &Database, now: i64) -> Option<i64> {
    db.with_conn(|c| {
        let soonest: Option<i64> = c.query_row(
            "SELECT MIN(CASE WHEN claimed_at IS NULL THEN 0 ELSE claimed_at + ?1 END) \
             FROM pr_watch_wakes WHERE done_as IS NULL",
            params![STALE_CLAIM_SECS],
            |r| r.get(0),
        )?;
        Ok(soonest.map(|at| (at - now).max(0)))
    })
    .unwrap_or(Some(60))
}

/// Takes every due wake, each exactly once.
pub fn claim(db: &Database, now: i64) -> Result<Vec<Wake>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "UPDATE pr_watch_wakes SET claimed_at = ?1 WHERE done_as IS NULL AND (claimed_at IS NULL OR claimed_at < ?2) \
             RETURNING id, watch_id, owner_thread, repo, number, outcome, sha, attempt, checks, others, host, created_at",
        )?;
        let rows = stmt
            .query_map(params![now, now - STALE_CLAIM_SECS], |r| {
                let checks: String = r.get(8)?;
                let others: String = r.get(9)?;
                Ok(Wake {
                    id: r.get(0)?,
                    watch_id: r.get(1)?,
                    owner_thread: r.get(2)?,
                    repo: r.get(3)?,
                    number: r.get::<_, i64>(4)? as u64,
                    outcome: r.get(5)?,
                    sha: r.get(6)?,
                    attempt: r.get(7)?,
                    checks: serde_json::from_str(&checks).unwrap_or_default(),
                    others: serde_json::from_str(&others).unwrap_or_default(),
                    host: r.get(10)?,
                    created_at: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Hands a claimed wake back (the chat was busy): it is due again at once.
pub fn release(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watch_wakes SET claimed_at = NULL WHERE id = ?1 AND done_as IS NULL",
            params![id],
        )?;
        Ok(())
    })
}

/// Marks a wake finished with what was done about it (`turn`, `rerun`, `refused`).
pub fn finish(db: &Database, id: &str, done_as: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watch_wakes SET done_as = ?2 WHERE id = ?1",
            params![id, done_as],
        )?;
        Ok(())
    })
}

/// Automatic re-runs already made for this commit of this pull request.
pub fn reruns(db: &Database, repo: &str, number: u64, sha: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COALESCE((SELECT count FROM pr_watch_reruns WHERE repo = ?1 AND number = ?2 AND sha = ?3), 0)",
            params![repo, number as i64, sha],
            |r| r.get(0),
        )?)
    })
}

/// Counts one more automatic re-run and returns the new total.
pub fn note_rerun(db: &Database, repo: &str, number: u64, sha: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "INSERT INTO pr_watch_reruns (repo, number, sha, count) VALUES (?1, ?2, ?3, 1) \
             ON CONFLICT (repo, number, sha) DO UPDATE SET count = count + 1 RETURNING count",
            params![repo, number as i64, sha],
            |r| r.get(0),
        )?)
    })
}

/// Finished wakes older than `before` are dropped.
pub fn prune(db: &Database, before: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM pr_watch_wakes WHERE done_as IS NOT NULL AND created_at < ?1",
            params![before],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(sha: &'a str, attempt: i64, checks: &'a [String]) -> NewWake<'a> {
        NewWake {
            watch_id: "w-1",
            owner_thread: Some("th-1"),
            repo: "acme/widgets",
            number: 7,
            outcome: FAILED,
            sha,
            attempt,
            checks,
            others: &[],
            host: None,
            now: 100,
        }
    }

    #[test]
    fn the_same_state_and_commit_wakes_once_but_a_new_commit_or_attempt_wakes_again() {
        let db = Database::open_memory().unwrap();
        let checks = vec!["lint".to_string()];
        assert!(add(&db, &new("aaa", 0, &checks)).unwrap());
        assert!(!add(&db, &new("aaa", 0, &checks)).unwrap(), "duplicate");
        assert!(add(&db, &new("aaa", 1, &checks)).unwrap(), "after a rerun");
        assert!(add(&db, &new("bbb", 0, &checks)).unwrap(), "new commit");
    }

    #[test]
    fn a_claim_hands_each_wake_to_one_caller_and_a_release_makes_it_due_again() {
        let db = Database::open_memory().unwrap();
        add(&db, &new("aaa", 0, &["lint".into()])).unwrap();
        assert!(any_due(&db, 200));
        let got = claim(&db, 200).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].pr(), "acme/widgets#7");
        assert_eq!(got[0].checks, vec!["lint".to_string()]);
        assert!(claim(&db, 201).unwrap().is_empty(), "claimed once");
        release(&db, &got[0].id).unwrap();
        assert_eq!(claim(&db, 202).unwrap().len(), 1);
        finish(&db, &got[0].id, "turn").unwrap();
        assert!(!any_due(&db, 10_000));
    }

    #[test]
    fn reruns_are_counted_per_commit() {
        let db = Database::open_memory().unwrap();
        assert_eq!(reruns(&db, "acme/widgets", 7, "aaa").unwrap(), 0);
        assert_eq!(note_rerun(&db, "acme/widgets", 7, "aaa").unwrap(), 1);
        assert_eq!(note_rerun(&db, "acme/widgets", 7, "aaa").unwrap(), 2);
        assert_eq!(reruns(&db, "acme/widgets", 7, "aaa").unwrap(), 2);
        assert_eq!(reruns(&db, "acme/widgets", 7, "bbb").unwrap(), 0);
    }
}
