//! What reviewer lanes got right (`sql/222_review_outcomes.sql`): the data behind the learned part
//! of reviewer routing.
//!
//! A helper review is opened as a `review_runs` row when it starts (reviewer, builder, stack tags
//! of the diff). The pipeline files its verdict and, once the builder's work is a pull request, the
//! pull request. Later, when the watch on that pull request has read its CI, [`settle`] turns the
//! pair into outcomes per `(harness, stack tag)`:
//!
//! - an approval whose pull request passes CI: `clean_approval` (+1);
//! - an approval whose pull request fails CI: `missed_defect` (-1);
//! - a changes-needed review of a task whose later approval passes CI: `useful_catch` (+1).
//!
//! [`rollup`] folds the outcomes of the last [`DEFAULT_WINDOW_DAYS`] days into one bounded score
//! per lane and tag ([`score`]). The score is smoothed toward 0, needs [`MIN_SAMPLES`] outcomes
//! before it leaves 0, never passes [`MAX_SCORE`] either way, and ages out with the window, so a
//! lane is never blacklisted for good. Counts only: no review text is kept.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

pub const CLEAN_APPROVAL: &str = "clean_approval";
pub const MISSED_DEFECT: &str = "missed_defect";
pub const USEFUL_CATCH: &str = "useful_catch";

pub const APPROVED: &str = "approved";
pub const CHANGES_NEEDED: &str = "changes_needed";

/// Outcomes a lane needs for one stack tag before its score leaves 0.
pub const MIN_SAMPLES: u64 = 3;
/// Imagined neutral outcomes added to every count, which pulls a small sample toward 0.
const PRIOR: f64 = 5.0;
/// The score never goes past this, either way.
pub const MAX_SCORE: i32 = 20;
/// Outcomes older than this no longer count, so a bad patch is forgiven.
pub const DEFAULT_WINDOW_DAYS: u32 = 90;
/// An unsettled review older than this is dropped from the settle pass.
const STALE_DAYS: i64 = 30;

/// A review that is starting.
pub struct NewRun<'a> {
    pub reviewer_session: &'a str,
    pub builder_session: &'a str,
    pub task_key: Option<&'a str>,
    /// The lane that really runs it (any alias is made canonical here).
    pub harness: &'a str,
    pub stack_tags: &'a [String],
    pub now: i64,
}

pub fn open(c: &Connection, r: &NewRun<'_>) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO review_runs
             (reviewer_session, builder_session, task_key, harness, stack_tags, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            r.reviewer_session,
            r.builder_session,
            r.task_key,
            hq_core::harness_alias::canonical_name(r.harness),
            serde_json::to_string(r.stack_tags)?,
            r.now,
        ],
    )?;
    Ok(())
}

/// The reviewer filed its verdict. A review that was never opened here is ignored.
pub fn note_verdict(c: &Connection, reviewer_session: &str, approved: bool) -> Result<()> {
    c.execute(
        "UPDATE review_runs SET verdict = ?2 WHERE reviewer_session = ?1 AND verdict IS NULL",
        params![
            reviewer_session,
            if approved { APPROVED } else { CHANGES_NEEDED }
        ],
    )?;
    Ok(())
}

/// The builder's approved work became pull request `pr` of `repo`.
pub fn note_pr(c: &Connection, builder_session: &str, repo: &str, pr: u64) -> Result<usize> {
    Ok(c.execute(
        "UPDATE review_runs SET repo = ?2, pr = ?3
         WHERE builder_session = ?1 AND verdict = ?4 AND pr IS NULL",
        params![builder_session, repo, pr as i64, APPROVED],
    )?)
}

/// Whether the newest independent review of pull request `pr` of `repo` approved it. `false`
/// when there is none on record, or the newest one asked for changes. The pipeline records a
/// pull request here only when it published a builder's approved work (`note_pr`), so a pull
/// request HQ did not make has no row.
pub fn latest_review_approved(c: &Connection, repo: &str, pr: u64) -> Result<bool> {
    let verdict: Option<String> = c
        .query_row(
            "SELECT verdict FROM review_runs
             WHERE repo = ?1 COLLATE NOCASE AND pr = ?2
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![repo, pr as i64],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(verdict.as_deref() == Some(APPROVED))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ci {
    Passed,
    Failed,
}

/// What the watches say about one pull request's CI: `passed` or `failed`, from the newest watch
/// that has read it.
fn ci_of(c: &Connection, repo: &str, pr: i64) -> Option<Ci> {
    let mut stmt = c
        .prepare("SELECT prs, failure_kind FROM pr_watches ORDER BY created_at DESC LIMIT 200")
        .ok()?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .ok()?;
    for (prs, kind) in rows.flatten() {
        let Ok(list) = serde_json::from_str::<Vec<crate::pr_watches::WatchedPr>>(&prs) else {
            continue;
        };
        for p in &list {
            if p.repo == repo && p.number as i64 == pr {
                match p.state.as_str() {
                    "passed" => return Some(Ci::Passed),
                    // A runner or network flake says nothing about the reviewed code: wait for
                    // the re-run's own result. A watch of several pull requests names no one.
                    "failed" if kind.as_deref() == Some("infra") && list.len() == 1 => {}
                    "failed" => return Some(Ci::Failed),
                    _ => {}
                }
            }
        }
    }
    None
}

fn tags_of(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn outcome(
    c: &Connection,
    session: &str,
    harness: &str,
    tags: &[String],
    kind: &str,
    now: i64,
) -> Result<()> {
    for tag in tags {
        c.execute(
            "INSERT OR IGNORE INTO review_outcomes
                 (reviewer_session, harness, stack_tag, kind, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session, harness, tag, kind, now],
        )?;
    }
    Ok(())
}

/// Settles every review whose pull request's CI has been read. Idempotent: a review settles once.
/// Returns how many reviews settled.
pub fn settle(c: &Connection, now: i64) -> Result<usize> {
    let floor = now - STALE_DAYS * 86_400;
    let mut settled = 0;
    let approved: Vec<(String, String, String, String, i64)> = {
        let mut stmt = c.prepare(
            "SELECT reviewer_session, harness, stack_tags, repo, pr FROM review_runs
             WHERE verdict = ?1 AND settled_at IS NULL AND pr IS NOT NULL AND created_at >= ?2",
        )?;
        stmt.query_map(params![APPROVED, floor], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    for (session, harness, tags, repo, pr) in approved {
        let kind = match ci_of(c, &repo, pr) {
            Some(Ci::Passed) => CLEAN_APPROVAL,
            Some(Ci::Failed) => MISSED_DEFECT,
            None => continue,
        };
        outcome(c, &session, &harness, &tags_of(&tags), kind, now)?;
        c.execute(
            "UPDATE review_runs SET settled_at = ?2 WHERE reviewer_session = ?1",
            params![session, now],
        )?;
        settled += 1;
    }
    // A review that asked for changes was useful when the same task's approval then passed CI.
    let caught: Vec<(String, String, String)> = {
        let mut stmt = c.prepare(
            "SELECT r.reviewer_session, r.harness, r.stack_tags FROM review_runs r
             WHERE r.verdict = ?1 AND r.settled_at IS NULL AND r.task_key IS NOT NULL
               AND r.created_at >= ?2
               AND EXISTS (SELECT 1 FROM review_runs a
                           JOIN review_outcomes o ON o.reviewer_session = a.reviewer_session
                                                 AND o.kind = ?3
                           WHERE a.task_key = r.task_key AND a.created_at >= r.created_at)",
        )?;
        stmt.query_map(params![CHANGES_NEEDED, floor, CLEAN_APPROVAL], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    for (session, harness, tags) in caught {
        outcome(c, &session, &harness, &tags_of(&tags), USEFUL_CATCH, now)?;
        c.execute(
            "UPDATE review_runs SET settled_at = ?2 WHERE reviewer_session = ?1",
            params![session, now],
        )?;
        settled += 1;
    }
    Ok(settled)
}

/// One lane's record for one stack tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneScore {
    pub harness: String,
    pub stack_tag: String,
    pub positive: u64,
    pub negative: u64,
    pub score: i32,
}

/// The bounded, smoothed score for `positive` good and `negative` bad outcomes: 0 below
/// [`MIN_SAMPLES`], else `(positive - negative) / (samples + 5)` scaled to [`MAX_SCORE`].
pub fn score(positive: u64, negative: u64) -> i32 {
    let n = positive + negative;
    if n < MIN_SAMPLES {
        return 0;
    }
    let raw = (positive as f64 - negative as f64) / (n as f64 + PRIOR) * f64::from(MAX_SCORE);
    (raw.round() as i32).clamp(-MAX_SCORE, MAX_SCORE)
}

/// Every lane and tag with outcomes inside the last `days` days.
pub fn rollup(c: &Connection, now: i64, days: u32) -> Result<Vec<LaneScore>> {
    let since = now - i64::from(days.max(1)) * 86_400;
    let mut stmt = c.prepare(
        "SELECT harness, stack_tag,
                SUM(CASE WHEN kind = ?2 THEN 0 ELSE 1 END),
                SUM(CASE WHEN kind = ?2 THEN 1 ELSE 0 END)
         FROM review_outcomes WHERE recorded_at >= ?1
         GROUP BY harness, stack_tag ORDER BY harness, stack_tag",
    )?;
    let rows = stmt.query_map(params![since, MISSED_DEFECT], |r| {
        let (positive, negative): (i64, i64) = (r.get(2)?, r.get(3)?);
        Ok(LaneScore {
            harness: r.get(0)?,
            stack_tag: r.get(1)?,
            positive: positive.max(0) as u64,
            negative: negative.max(0) as u64,
            score: score(positive.max(0) as u64, negative.max(0) as u64),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// [`settle`] then [`rollup`] as a lookup by `(canonical harness, stack tag)`. A read that fails
/// gives an empty map, so routing carries on with no learned score.
pub fn scores(c: &Connection, now: i64) -> HashMap<(String, String), i32> {
    if let Err(e) = settle(c, now) {
        tracing::warn!(error = %e, "review outcomes could not be settled");
    }
    rollup(c, now, DEFAULT_WINDOW_DAYS)
        .unwrap_or_default()
        .into_iter()
        .map(|s| ((s.harness, s.stack_tag), s.score))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    const NOW: i64 = 1_800_000_000;

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    fn watch(c: &Connection, id: &str, repo: &str, number: u64, state: &str) {
        let prs = serde_json::to_string(&[crate::pr_watches::WatchedPr {
            repo: repo.into(),
            number,
            state: state.into(),
        }])
        .unwrap();
        c.execute(
            "INSERT INTO pr_watches (id, prs, created_at, expires_at, next_check_at, status)
             VALUES (?1, ?2, ?3, ?3, ?3, 'watching')",
            params![id, prs, NOW],
        )
        .unwrap();
    }

    fn approved_review(c: &Connection, n: u32, harness: &str, tag: &[&str], pr: u64) {
        let (rev, bld) = (format!("rev-{n}"), format!("bld-{n}"));
        open(
            c,
            &NewRun {
                reviewer_session: &rev,
                builder_session: &bld,
                task_key: Some(&format!("HQ-{n}")),
                harness,
                stack_tags: &tags(tag),
                now: NOW,
            },
        )
        .unwrap();
        note_verdict(c, &rev, true).unwrap();
        note_pr(c, &bld, "example/app", pr).unwrap();
    }

    fn score_of(db: &Database, harness: &str, tag: &str) -> i32 {
        db.with_conn(|c| Ok(scores(c, NOW + 10)))
            .unwrap()
            .get(&(harness.to_string(), tag.to_string()))
            .copied()
            .unwrap_or(0)
    }

    #[test]
    fn only_an_approving_newest_review_of_the_pull_request_counts() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert!(!latest_review_approved(c, "example/app", 7)?, "no review on record");
            approved_review(c, 1, "claude", &["rust"], 7);
            assert!(latest_review_approved(c, "Example/App", 7)?);
            assert!(!latest_review_approved(c, "example/app", 8)?);
            // A later review of the same pull request that asked for changes wins.
            open(
                c,
                &NewRun {
                    reviewer_session: "rev-9",
                    builder_session: "bld-9",
                    task_key: None,
                    harness: "claude",
                    stack_tags: &tags(&["rust"]),
                    now: NOW + 5,
                },
            )?;
            c.execute(
                "UPDATE review_runs SET verdict = ?1, repo = 'example/app', pr = 7 WHERE reviewer_session = 'rev-9'",
                params![CHANGES_NEEDED],
            )?;
            assert!(!latest_review_approved(c, "example/app", 7)?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_score_is_zero_below_three_outcomes_and_never_passes_the_bound() {
        assert_eq!(score(0, 0), 0);
        assert_eq!(score(2, 0), 0);
        assert_eq!(score(0, 2), 0);
        assert!(score(3, 0) > 0);
        assert!(score(0, 3) < 0);
        assert_eq!(score(3, 0), -score(0, 3));
        // More evidence moves it further, but only toward the bound.
        assert!(score(30, 0) > score(3, 0));
        assert!(score(10_000, 0) <= MAX_SCORE);
        assert!(score(0, 10_000) >= -MAX_SCORE);
        // A mixed record sits between.
        assert!(score(5, 5) == 0);
    }

    #[test]
    fn a_pull_request_that_passes_makes_a_clean_approval_and_a_failing_one_a_missed_defect() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for n in 1..=3 {
                approved_review(c, n, "codex", &["rust"], n as u64);
                watch(c, &format!("w{n}"), "example/app", n as u64, "passed");
            }
            for n in 4..=6 {
                approved_review(c, n, "cursor", &["rust"], n as u64);
                watch(c, &format!("w{n}"), "example/app", n as u64, "failed");
            }
            // Still pending: nothing is recorded yet.
            approved_review(c, 7, "codex", &["rust"], 7);
            watch(c, "w7", "example/app", 7, "pending");
            assert_eq!(settle(c, NOW + 1)?, 6);
            assert_eq!(settle(c, NOW + 2)?, 0, "a review settles once");
            Ok(())
        })
        .unwrap();
        assert!(score_of(&db, "codex", "rust") > 0);
        assert!(score_of(&db, "cursor", "rust") < 0);
        // Another stack has no record, so no opinion.
        assert_eq!(score_of(&db, "codex", "kotlin"), 0);
    }

    #[test]
    fn a_flaky_failure_does_not_mark_the_reviewer_down() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            approved_review(c, 1, "codex", &["rust"], 1);
            watch(c, "w1", "example/app", 1, "failed");
            c.execute(
                "UPDATE pr_watches SET failure_kind = 'infra' WHERE id = 'w1'",
                [],
            )?;
            assert_eq!(settle(c, NOW + 1)?, 0, "an infra failure settles nothing");
            // The re-run's own result decides.
            watch(c, "w2", "example/app", 1, "passed");
            c.execute(
                "UPDATE pr_watches SET created_at = created_at + 5 WHERE id = 'w2'",
                [],
            )?;
            assert_eq!(settle(c, NOW + 2)?, 1);
            // A real failure still counts.
            approved_review(c, 2, "cursor", &["rust"], 2);
            watch(c, "w3", "example/app", 2, "failed");
            c.execute(
                "UPDATE pr_watches SET failure_kind = 'real' WHERE id = 'w3'",
                [],
            )?;
            assert_eq!(settle(c, NOW + 3)?, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_review_that_asked_for_changes_is_a_catch_once_the_fixed_work_passes() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for n in 1..=3 {
                let task = format!("HQ-{n}");
                // Round one: this lane asked for changes.
                open(
                    c,
                    &NewRun {
                        reviewer_session: &format!("first-{n}"),
                        builder_session: &format!("b1-{n}"),
                        task_key: Some(&task),
                        harness: "agy",
                        stack_tags: &tags(&["ts"]),
                        now: NOW,
                    },
                )?;
                note_verdict(c, &format!("first-{n}"), false)?;
                // Round two: another lane approved, and CI passed.
                open(
                    c,
                    &NewRun {
                        reviewer_session: &format!("second-{n}"),
                        builder_session: &format!("b2-{n}"),
                        task_key: Some(&task),
                        harness: "codex",
                        stack_tags: &tags(&["ts"]),
                        now: NOW + 5,
                    },
                )?;
                note_verdict(c, &format!("second-{n}"), true)?;
                note_pr(c, &format!("b2-{n}"), "example/app", 10 + n as u64)?;
                watch(c, &format!("w{n}"), "example/app", 10 + n as u64, "passed");
            }
            settle(c, NOW + 10)?;
            Ok(())
        })
        .unwrap();
        // The alias is stored under the canonical name.
        assert!(score_of(&db, "antigravity", "ts") > 0);
        assert!(score_of(&db, "codex", "ts") > 0);
    }

    #[test]
    fn a_failed_approval_gives_the_asking_reviewer_no_credit() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            open(
                c,
                &NewRun {
                    reviewer_session: "first",
                    builder_session: "b1",
                    task_key: Some("HQ-1"),
                    harness: "codex",
                    stack_tags: &tags(&["rust"]),
                    now: NOW,
                },
            )?;
            note_verdict(c, "first", false)?;
            approved_review(c, 1, "cursor", &["rust"], 1);
            watch(c, "w1", "example/app", 1, "failed");
            settle(c, NOW + 10)?;
            let n: i64 = c.query_row(
                "SELECT COUNT(*) FROM review_outcomes WHERE kind = ?1",
                [USEFUL_CATCH],
                |r| r.get(0),
            )?;
            assert_eq!(n, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn old_outcomes_age_out_so_a_lane_recovers() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for n in 1..=4 {
                approved_review(c, n, "codex", &["rust"], n as u64);
                watch(c, &format!("w{n}"), "example/app", n as u64, "failed");
            }
            settle(c, NOW + 1)?;
            assert!(rollup(c, NOW + 2, DEFAULT_WINDOW_DAYS)?[0].score < 0);
            let later = NOW + (i64::from(DEFAULT_WINDOW_DAYS) + 1) * 86_400;
            assert!(rollup(c, later, DEFAULT_WINDOW_DAYS)?.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
