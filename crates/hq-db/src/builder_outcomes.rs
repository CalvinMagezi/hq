//! What builder lanes earned on the owner's own work, read from data HQ already keeps.
//!
//! Every helper review the pipeline starts is a `review_runs` row (`sql/222_review_outcomes.sql`)
//! that names the builder session, the reviewer's verdict and, once the work is a pull request,
//! the pull request. From those and the CI reads in `pr_watches`, each builder lane gets outcomes:
//!
//! - its work was approved and the pull request's **first** conclusive CI read passed: `+1`;
//! - its work was approved and that first read failed for real (a runner flake is skipped): `-1`;
//! - its work came back from review with changes needed: `-1` (rework).
//!
//! [`scores`] folds the last [`WINDOW_DAYS`] days into one bounded score per lane with the same
//! smoothing as reviewer scores (`review_outcomes::score`): 0 below three outcomes, never past
//! +/-20, ageing out with the window. Nothing is written, so there is no second source of truth
//! and no store to settle. Counts only: no prompt, diff or finding text is read.

use crate::rows::RowsExt;
use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, params};

use crate::review_outcomes::{APPROVED, CHANGES_NEEDED, score};

/// Outcomes older than this no longer count.
pub const WINDOW_DAYS: u32 = 60;

/// What one lane's builds earned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneBuilds {
    pub harness: String,
    /// First-push CI green on approved work.
    pub green: u64,
    /// First-push CI red on approved work.
    pub red: u64,
    /// Reviews that sent the work back.
    pub rework: u64,
    pub score: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ci {
    Passed,
    Failed,
}

/// The first conclusive CI read of every pull request the watches mention, oldest watch first.
/// A runner or network flake (`failure_kind = infra` on a one-pull-request watch) says nothing
/// about the code and is skipped.
fn first_reads(c: &Connection, since: i64) -> Result<HashMap<(String, i64), Ci>> {
    let mut stmt = c.prepare(
        "SELECT prs, failure_kind FROM pr_watches WHERE created_at >= ?1 ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map(params![since - 86_400], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    let mut first = HashMap::new();
    for (prs, kind) in rows.readable()? {
        let Ok(list) = serde_json::from_str::<Vec<crate::pr_watches::WatchedPr>>(&prs) else {
            continue;
        };
        for p in &list {
            let read = match p.state.as_str() {
                "passed" => Ci::Passed,
                "failed" if kind.as_deref() == Some("infra") && list.len() == 1 => continue,
                "failed" => Ci::Failed,
                _ => continue,
            };
            first
                .entry((p.repo.clone(), p.number as i64))
                .or_insert(read);
        }
    }
    Ok(first)
}

/// Every builder lane with outcomes in the window, best first.
pub fn rollup(c: &Connection, now: i64, days: u32) -> Result<Vec<LaneBuilds>> {
    let since = now - i64::from(days.max(1)) * 86_400;
    let reads = first_reads(c, since)?;
    let mut stmt = c.prepare(
        "SELECT hs.harness, rr.verdict, rr.repo, rr.pr
         FROM review_runs rr JOIN harness_sessions hs ON hs.id = rr.builder_session
         WHERE rr.created_at >= ?1 AND rr.verdict IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let mut lanes: HashMap<String, LaneBuilds> = HashMap::new();
    for (harness, verdict, repo, pr) in rows.readable()? {
        let harness = hq_core::harness_alias::canonical_name(&harness).to_string();
        let lane = lanes.entry(harness.clone()).or_insert_with(|| LaneBuilds {
            harness,
            green: 0,
            red: 0,
            rework: 0,
            score: 0,
        });
        match verdict.as_str() {
            CHANGES_NEEDED => lane.rework += 1,
            APPROVED => {
                if let (Some(repo), Some(pr)) = (repo, pr) {
                    match reads.get(&(repo, pr)) {
                        Some(Ci::Passed) => lane.green += 1,
                        Some(Ci::Failed) => lane.red += 1,
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<LaneBuilds> = lanes
        .into_values()
        .map(|mut l| {
            l.score = score(l.green, l.red + l.rework);
            l
        })
        .collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then(a.harness.cmp(&b.harness)));
    Ok(out)
}

/// [`rollup`] as a lookup by canonical harness name. A read that fails gives an empty map, so
/// routing carries on with no learned score.
pub fn scores(c: &Connection, now: i64) -> HashMap<String, i32> {
    rollup(c, now, WINDOW_DAYS)
        .unwrap_or_default()
        .into_iter()
        .map(|l| (l.harness, l.score))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::review_outcomes::{NewRun, note_pr, note_verdict, open};

    const NOW: i64 = 1_800_000_000;

    fn session(c: &Connection, id: &str, harness: &str) {
        use crate::harness_sessions_registry::{NewSession, Placement, insert};
        insert(
            c,
            &NewSession {
                id,
                harness,
                label: "",
                cwd: "/w",
                mission_id: None,
                placement: Placement {
                    host: "laptop",
                    agent_name: id,
                    workspace_id: id,
                    pane_id: id,
                },
                purpose: Some("code"),
            },
        )
        .unwrap();
    }

    fn built(c: &Connection, n: u32, harness: &str, approved: bool, pr: Option<u64>) {
        let builder = format!("bld-{n}");
        session(c, &builder, harness);
        open(
            c,
            &NewRun {
                reviewer_session: &format!("rev-{n}"),
                builder_session: &builder,
                task_key: Some(&format!("HQ-{n}")),
                harness: "claude-code",
                stack_tags: &["rust".to_string()],
                now: NOW,
            },
        )
        .unwrap();
        note_verdict(c, &format!("rev-{n}"), approved).unwrap();
        if let Some(pr) = pr {
            note_pr(c, &builder, "example/app", pr).unwrap();
        }
    }

    fn watch(c: &Connection, id: &str, pr: u64, state: &str, at: i64, kind: Option<&str>) {
        let prs = serde_json::to_string(&[crate::pr_watches::WatchedPr {
            repo: "example/app".into(),
            number: pr,
            state: state.into(),
        }])
        .unwrap();
        c.execute(
            "INSERT INTO pr_watches (id, prs, created_at, expires_at, next_check_at, status, failure_kind)
             VALUES (?1, ?2, ?3, ?3, ?3, 'watching', ?4)",
            params![id, prs, at, kind],
        )
        .unwrap();
    }

    #[test]
    fn a_lane_earns_from_its_first_ci_read_and_loses_for_rework() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            // codex: three builds, first push green each time (one later red must not matter).
            for n in 1..=3 {
                built(c, n, "codex", true, Some(u64::from(n)));
                watch(c, &format!("g{n}"), u64::from(n), "passed", NOW + 10, None);
            }
            watch(c, "late", 1, "failed", NOW + 500, None);
            // cursor: first push red twice, one sent back.
            for n in 4..=5 {
                built(c, n, "cursor", true, Some(u64::from(n)));
                watch(
                    c,
                    &format!("r{n}"),
                    u64::from(n),
                    "failed",
                    NOW + 10,
                    Some("real"),
                );
            }
            built(c, 6, "cursor", false, None);
            // A flake is not the lane's fault, and an unread PR says nothing.
            built(c, 7, "antigravity", true, Some(7));
            watch(c, "f7", 7, "failed", NOW + 10, Some("infra"));
            built(c, 8, "antigravity", true, Some(8));
            let lanes = rollup(c, NOW + 100, WINDOW_DAYS)?;
            let by = |h: &str| lanes.iter().find(|l| l.harness == h).unwrap().clone();
            assert_eq!((by("codex").green, by("codex").red), (3, 0));
            assert!(by("codex").score > 0);
            assert_eq!((by("cursor").red, by("cursor").rework), (2, 1));
            assert!(by("cursor").score < 0);
            assert_eq!(
                by("antigravity").score,
                0,
                "no conclusive outcome, no opinion"
            );
            assert_eq!(lanes[0].harness, "codex", "best first");
            assert_eq!(
                scores(c, NOW + 100).get("cursor"),
                Some(&by("cursor").score)
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn old_outcomes_age_out_and_a_small_sample_has_no_opinion() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            built(c, 1, "codex", true, Some(1));
            watch(c, "g1", 1, "passed", NOW + 10, None);
            built(c, 2, "codex", true, Some(2));
            watch(c, "g2", 2, "passed", NOW + 10, None);
            assert_eq!(scores(c, NOW + 100).get("codex"), Some(&0), "two outcomes");
            let later = NOW + i64::from(WINDOW_DAYS + 1) * 86_400;
            assert!(rollup(c, later, WINDOW_DAYS)?.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
