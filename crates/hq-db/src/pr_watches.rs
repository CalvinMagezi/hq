//! Watches on the CI of pull requests (`sql/202_pr_watches.sql`): the `pr_watch` chat tool writes
//! one row, the daemon's pass reads the pull requests until they settle, then ends the row and
//! tells the owner once. Never leaves the device.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::Database;

pub const WATCHING: &str = "watching";
pub const GREEN: &str = "green";
pub const RED: &str = "red";
pub const EXPIRED: &str = "expired";
pub const CANCELLED: &str = "cancelled";
pub const UNREADABLE: &str = "unreadable";

/// Characters of a watch id shown to the owner; [`find`] resolves it back.
pub const SHORT_REF_LEN: usize = 8;

/// One pull request in a watch and what the last read said about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedPr {
    pub repo: String,
    pub number: u64,
    /// passed, failed, pending, merged, closed, or unknown before the first read.
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrWatch {
    pub id: String,
    pub prs: Vec<WatchedPr>,
    pub host: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub next_check_at: i64,
    pub status: String,
    pub ended_at: Option<i64>,
    pub early_red_sent: bool,
    pub unreadable_since: Option<i64>,
    pub last_error: Option<String>,
    /// The web chat to wake when the watch settles; `None` where no chat can be woken.
    pub owner_thread: Option<String>,
    /// The `hq/*` branch of the one pull request a pipeline watch follows.
    pub branch: Option<String>,
    /// The task that branch belongs to (its display id).
    pub task_id: Option<String>,
    /// Fingerprint of the last real CI failure HQ tried to fix on this pull request.
    pub last_signature: Option<String>,
}

impl PrWatch {
    pub fn short_ref(&self) -> &str {
        self.id.get(..SHORT_REF_LEN).unwrap_or(&self.id)
    }
}

const COLUMNS: &str = "id, prs, host, created_at, expires_at, next_check_at, status, ended_at, \
                       early_red_sent, unreadable_since, last_error, owner_thread, branch, task_id, \
                       last_signature";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PrWatch> {
    let prs: String = r.get(1)?;
    Ok(PrWatch {
        id: r.get(0)?,
        prs: serde_json::from_str(&prs).unwrap_or_default(),
        host: r.get(2)?,
        created_at: r.get(3)?,
        expires_at: r.get(4)?,
        next_check_at: r.get(5)?,
        status: r.get(6)?,
        ended_at: r.get(7)?,
        early_red_sent: r.get::<_, i64>(8)? != 0,
        unreadable_since: r.get(9)?,
        last_error: r.get(10)?,
        owner_thread: r.get(11)?,
        branch: r.get(12)?,
        task_id: r.get(13)?,
        last_signature: r.get(14)?,
    })
}

/// Watches still running, oldest first.
pub fn watching(db: &Database) -> Result<Vec<PrWatch>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM pr_watches WHERE status = 'watching' ORDER BY created_at"
        ))?;
        let rows = stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Pull requests whose watch settled at or after `since` (unix seconds), as `owner/repo#12` and
/// `passed`, `failed` or `timed out`, newest first, at most `limit`. A watch the owner cancelled or
/// that could not be read says nothing worth a line.
pub fn settled_since(db: &Database, since: i64, limit: usize) -> Result<Vec<(String, String)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM pr_watches WHERE status IN ('green', 'red', 'expired') \
             AND ended_at >= ?1 ORDER BY ended_at DESC LIMIT ?2"
        ))?;
        let watches = stmt
            .query_map(
                params![since, i64::try_from(limit).unwrap_or(i64::MAX)],
                row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = Vec::new();
        for w in watches {
            let outcome = match w.status.as_str() {
                GREEN => "passed",
                RED => "failed",
                _ => "timed out",
            };
            for pr in &w.prs {
                out.push((format!("{}#{}", pr.repo, pr.number), outcome.to_string()));
            }
        }
        out.truncate(limit);
        Ok(out)
    })
}

/// What a new watch needs.
pub struct NewWatch<'a> {
    pub id: &'a str,
    pub prs: &'a [WatchedPr],
    pub host: Option<&'a str>,
    pub created_at: i64,
    pub expires_at: i64,
    pub first_check_at: i64,
    pub owner_thread: Option<&'a str>,
    /// Only for a watch of exactly one pull request: its `hq/*` branch and task.
    pub branch: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub last_signature: Option<&'a str>,
}

/// Starts a watch. Refuses when `max_open` are already running, so a looping model cannot pile
/// them up. Returns the stored row.
pub fn create(db: &Database, new: &NewWatch<'_>, max_open: usize) -> Result<PrWatch> {
    db.with_conn(|c| {
        let open: i64 = c.query_row(
            "SELECT COUNT(*) FROM pr_watches WHERE status = 'watching'",
            [],
            |r| r.get(0),
        )?;
        if open as usize >= max_open {
            anyhow::bail!(
                "{open} watches are already running (at most {max_open}); cancel one with pr_watch action cancel first"
            );
        }
        c.execute(
            "INSERT INTO pr_watches (id, prs, host, created_at, expires_at, next_check_at, owner_thread, \
             branch, task_id, last_signature) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new.id,
                serde_json::to_string(new.prs)?,
                new.host,
                new.created_at,
                new.expires_at,
                new.first_check_at,
                new.owner_thread,
                new.branch,
                new.task_id,
                new.last_signature
            ],
        )?;
        Ok(())
    })?;
    get(db, new.id)?
        .ok_or_else(|| anyhow::anyhow!("watch {} was not found after it was stored", new.id))
}

pub fn get(db: &Database, id: &str) -> Result<Option<PrWatch>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} FROM pr_watches WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()?)
    })
}

/// The most recent watch, running or ended, that follows exactly this pull request and nothing
/// else. A new watch for a pull request takes its branch, task and last failure fingerprint from
/// it, so what HQ learned about the pull request outlives one watch.
pub fn latest_for(db: &Database, repo: &str, number: u64) -> Result<Option<PrWatch>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} FROM pr_watches ORDER BY created_at DESC, rowid DESC LIMIT 200"
        ))?;
        let rows = stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().find(|w| {
            w.prs.len() == 1
                && w.prs[0].number == number
                && w.prs[0].repo.eq_ignore_ascii_case(repo)
        }))
    })
}

/// Remembers the fingerprint of the failure HQ is about to try to fix. `None` forgets it.
pub fn set_signature(db: &Database, id: &str, signature: Option<&str>) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watches SET last_signature = ?2 WHERE id = ?1",
            params![id, signature],
        )?;
        Ok(())
    })
}

/// Remembers why the watch's pull request failed: `infra` (a runner or network flake) or `real`.
pub fn set_failure_kind(db: &Database, id: &str, kind: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watches SET failure_kind = ?2 WHERE id = ?1",
            params![id, kind],
        )?;
        Ok(())
    })
}

/// A watch by its short ref or full id, among the running ones. `Ok(None)` when nothing matches.
pub fn find_running(db: &Database, reference: &str) -> Result<Option<PrWatch>> {
    let reference = reference.trim().trim_matches('`');
    if reference.chars().count() < 4 {
        anyhow::bail!("a watch ref is at least 4 characters, as pr_watch list shows it");
    }
    let mut hits: Vec<PrWatch> = watching(db)?
        .into_iter()
        .filter(|w| w.id.starts_with(reference))
        .collect();
    if hits.len() > 1 {
        anyhow::bail!("`{reference}` matches more than one watch; give more characters");
    }
    Ok(hits.pop())
}

/// Records one read: the new states, when to look next, and whether reading worked.
pub fn record_read(
    db: &Database,
    id: &str,
    prs: &[WatchedPr],
    next_check_at: i64,
    early_red_sent: bool,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watches SET prs = ?2, next_check_at = ?3, early_red_sent = ?4, \
             unreadable_since = NULL, last_error = NULL WHERE id = ?1 AND status = 'watching'",
            params![
                id,
                serde_json::to_string(prs)?,
                next_check_at,
                early_red_sent
            ],
        )?;
        Ok(())
    })
}

/// Records a read that failed. `unreadable_since` keeps the first failure of the run.
pub fn record_failure(
    db: &Database,
    id: &str,
    now: i64,
    next_check_at: i64,
    error: &str,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE pr_watches SET next_check_at = ?2, last_error = ?3, \
             unreadable_since = COALESCE(unreadable_since, ?4) WHERE id = ?1 AND status = 'watching'",
            params![id, next_check_at, error, now],
        )?;
        Ok(())
    })
}

/// Ends a running watch with `status`. `false` when something else ended it first, so the
/// owner is told once.
pub fn end(db: &Database, id: &str, status: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE pr_watches SET status = ?2, ended_at = ?3 WHERE id = ?1 AND status = 'watching'",
            params![id, status, now],
        )?;
        Ok(n == 1)
    })
}

/// Ended watches older than `before` are deleted, so the table stays small.
pub fn prune(db: &Database, before: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM pr_watches WHERE status != 'watching' AND ended_at < ?1",
            params![before],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(n: u64) -> WatchedPr {
        WatchedPr {
            repo: "acme/widgets".into(),
            number: n,
            state: "unknown".into(),
        }
    }

    fn make(
        db: &Database,
        id: &str,
        prs: &[WatchedPr],
        host: Option<&str>,
        max_open: usize,
    ) -> Result<PrWatch> {
        let new = NewWatch {
            id,
            prs,
            host,
            created_at: 100,
            expires_at: 9_000,
            first_check_at: 220,
            owner_thread: Some("th-1"),
            branch: None,
            task_id: None,
            last_signature: None,
        };
        create(db, &new, max_open)
    }

    #[test]
    fn a_watch_is_stored_found_by_its_short_ref_and_ends_once() {
        let db = Database::open_memory().unwrap();
        let w = make(&db, "abcd1234-0000", &[pr(1), pr(2)], Some("mac"), 3).unwrap();
        assert_eq!(w.short_ref(), "abcd1234");
        assert_eq!(w.prs.len(), 2);
        assert_eq!(w.host.as_deref(), Some("mac"));
        assert_eq!(w.owner_thread.as_deref(), Some("th-1"));
        assert_eq!(watching(&db).unwrap().len(), 1);
        assert_eq!(find_running(&db, "abcd").unwrap().unwrap().id, w.id);
        assert!(find_running(&db, "zzzz").unwrap().is_none());
        assert!(find_running(&db, "ab").is_err());

        assert!(end(&db, &w.id, GREEN, 300).unwrap());
        assert!(!end(&db, &w.id, CANCELLED, 301).unwrap(), "ended once");
        assert!(watching(&db).unwrap().is_empty());
        assert!(find_running(&db, "abcd").unwrap().is_none());
        assert_eq!(get(&db, &w.id).unwrap().unwrap().status, GREEN);
    }

    #[test]
    fn what_a_pull_request_taught_one_watch_is_found_for_the_next() {
        let db = Database::open_memory().unwrap();
        let prs = [pr(7)];
        let new = |id: &'static str, at: i64| NewWatch {
            id,
            prs: &prs,
            host: Some("mac"),
            created_at: at,
            expires_at: 9_000,
            first_check_at: at + 1,
            owner_thread: Some("th-1"),
            branch: Some("hq/fix"),
            task_id: Some("HQ-1"),
            last_signature: None,
        };
        create(&db, &new("w-old-aaaa", 100), 5).unwrap();
        set_signature(&db, "w-old-aaaa", Some("sig-1")).unwrap();
        end(&db, "w-old-aaaa", RED, 150).unwrap();
        create(&db, &new("w-new-aaaa", 200), 5).unwrap();
        // A watch of two pull requests says nothing about either one alone.
        make(&db, "w-two-aaaa", &[pr(7), pr(8)], None, 5).unwrap();

        let latest = latest_for(&db, "ACME/widgets", 7).unwrap().unwrap();
        assert_eq!(latest.id, "w-new-aaaa");
        assert_eq!(latest.branch.as_deref(), Some("hq/fix"));
        assert_eq!(latest.task_id.as_deref(), Some("HQ-1"));
        assert_eq!(latest.last_signature, None);
        let old = get(&db, "w-old-aaaa").unwrap().unwrap();
        assert_eq!(old.last_signature.as_deref(), Some("sig-1"));
        assert!(latest_for(&db, "acme/widgets", 9).unwrap().is_none());
    }

    #[test]
    fn the_number_of_running_watches_is_capped() {
        let db = Database::open_memory().unwrap();
        for i in 0..2 {
            make(&db, &format!("id-{i}-aaaa"), &[pr(i)], None, 2).unwrap();
        }
        let err = make(&db, "id-9-aaaa", &[pr(9)], None, 2)
            .unwrap_err()
            .to_string();
        assert!(err.contains("at most 2"), "{err}");
        end(&db, "id-0-aaaa", CANCELLED, 5).unwrap();
        make(&db, "id-9-aaaa", &[pr(9)], None, 2).unwrap();
    }

    #[test]
    fn a_failed_read_keeps_the_first_failure_and_a_good_read_clears_it() {
        let db = Database::open_memory().unwrap();
        make(&db, "w-aaaa-1", &[pr(1)], None, 5).unwrap();
        record_failure(&db, "w-aaaa-1", 100, 220, "host asleep").unwrap();
        record_failure(&db, "w-aaaa-1", 220, 340, "host asleep").unwrap();
        let w = get(&db, "w-aaaa-1").unwrap().unwrap();
        assert_eq!(w.unreadable_since, Some(100));
        assert_eq!(w.next_check_at, 340);
        record_read(&db, "w-aaaa-1", &[pr(1)], 460, true).unwrap();
        let w = get(&db, "w-aaaa-1").unwrap().unwrap();
        assert_eq!((w.unreadable_since, w.last_error), (None, None));
        assert!(w.early_red_sent);
    }

    #[test]
    fn only_old_ended_watches_are_pruned() {
        let db = Database::open_memory().unwrap();
        make(&db, "old-aaaa-1", &[pr(1)], None, 5).unwrap();
        make(&db, "run-aaaa-1", &[pr(2)], None, 5).unwrap();
        end(&db, "old-aaaa-1", RED, 50).unwrap();
        assert_eq!(prune(&db, 40).unwrap(), 0);
        assert_eq!(prune(&db, 60).unwrap(), 1);
        assert!(get(&db, "old-aaaa-1").unwrap().is_none());
        assert!(get(&db, "run-aaaa-1").unwrap().is_some());
    }
}
