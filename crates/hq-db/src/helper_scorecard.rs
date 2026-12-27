//! Deterministic rolling-window scorecard over helper telemetry (`harness_sessions`,
//! `harness_session_events`, `task_verdicts`, and `task_outcomes` with `origin = 'harness'`).
//!
//! Grouped by `(harness, purpose)`. Counts and timings only: never reads prompt, reply, or screen
//! text.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::desk_caps::ORIGIN_HARNESS;

/// Default rolling window for the helper scorecard.
pub const DEFAULT_WINDOW_DAYS: u32 = 30;
/// Maximum rolling window accepted by queries.
pub const MAX_WINDOW_DAYS: u32 = 3650;

const SQLITE_TIME: &str = "%Y-%m-%d %H:%M:%S";

/// Aggregated reliability, effectiveness, friction, and cost metrics for one `(harness, purpose)`
/// lane over a rolling window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScorecardRow {
    pub harness: String,
    pub purpose: String,

    // Reliability
    pub total_runs: u64,
    pub crashed_runs: u64,
    pub crash_rate: f64,
    pub non_crash_rate: f64,
    pub zero_diff_exit_runs: u64,
    pub zero_diff_exit_rate: f64,
    pub auth_quota_sandbox_failures: u64,

    // Effectiveness
    pub report_done_count: u64,
    pub report_done_rate: f64,
    pub total_commits: u64,
    pub commits_per_session: f64,
    pub reviewed_tasks: u64,
    pub first_pass_review_passes: u64,
    pub first_pass_review_pass_rate: Option<f64>,

    // Friction and cost
    pub policy_escalations: u64,
    pub policy_escalations_per_session: f64,
    pub median_dialog_wait_ms: Option<i64>,
    pub completed_runs: u64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
    pub tokens_per_completed_task: Option<f64>,
    pub cost_usd_per_completed_task: Option<f64>,
}

struct SessionStub {
    id: String,
    harness: String,
    purpose: String,
    status: String,
    mission_id: Option<String>,
    done_reported: bool,
    has_review_verdict: bool,
}

#[derive(Default)]
struct SessionEventsAgg {
    crashed: bool,
    reported_done: bool,
    commits: u64,
    /// `hq-edge` publishes through GitHub, not a checkout, and older runs of it recorded only
    /// the pull request. An opened pull request is work done, so it is never a zero-diff exit.
    opened_pr: bool,
    auth_quota_sandbox_failures: u64,
    policy_escalations: u64,
    dialog_waits_ms: Vec<i64>,
}

fn median_i64(values: &mut [i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let len = values.len();
    Some((values[(len - 1) / 2] + values[len / 2]) / 2)
}

fn is_lane_failure_kind(s: &str) -> bool {
    matches!(s, "auth" | "quota" | "sandbox")
}

/// When each agent last started a session (Unix seconds, newest first matters only as a maximum),
/// optionally for one `purpose`. Routing reads it to give a demoted lane a trial run once it has
/// been left alone for a while. Desktop sessions do not count.
pub fn last_started(conn: &Connection, purpose: Option<&str>) -> Result<HashMap<String, i64>> {
    let purpose = purpose.map(str::trim).filter(|p| !p.is_empty());
    let mut stmt = conn.prepare(
        "SELECT harness, MAX(CAST(strftime('%s', created_at) AS INTEGER))
         FROM harness_sessions
         WHERE origin <> 'desktop' AND (?1 IS NULL OR purpose = ?1)
         GROUP BY harness",
    )?;
    let rows = stmt.query_map(params![purpose], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (harness, at) = row?;
        if let Some(at) = at {
            out.insert(harness, at);
        }
    }
    Ok(out)
}

/// Compute the deterministic helper scorecard over the last `days` days (clamped to `1..=3650`),
/// optionally filtered to one `purpose`.
pub fn rollup(conn: &Connection, days: u32, purpose: Option<&str>) -> Result<Vec<ScorecardRow>> {
    rollup_at(conn, Utc::now(), days, purpose)
}

/// Same as [`rollup`], anchored at an explicit `now` timestamp for deterministic testing.
pub fn rollup_at(
    conn: &Connection,
    now: DateTime<Utc>,
    days: u32,
    purpose: Option<&str>,
) -> Result<Vec<ScorecardRow>> {
    let clamped_days = days.clamp(1, MAX_WINDOW_DAYS);
    let since = (now - Duration::days(i64::from(clamped_days)))
        .format(SQLITE_TIME)
        .to_string();
    let purpose = purpose.map(str::trim).filter(|p| !p.is_empty());

    let sessions: Vec<SessionStub> = {
        let mut stmt = conn.prepare(
            "SELECT id, harness, purpose, status, mission_id,
                    done_reported_at IS NOT NULL,
                    review_verdict IS NOT NULL
             FROM harness_sessions
             WHERE origin <> 'desktop'
               AND created_at >= ?1
               AND (?2 IS NULL OR purpose = ?2)
             ORDER BY harness, purpose, id",
        )?;
        let rows = stmt.query_map(params![since, purpose], |r| {
            Ok(SessionStub {
                id: r.get(0)?,
                harness: r.get(1)?,
                purpose: r.get(2)?,
                status: r.get(3)?,
                mission_id: r.get(4)?,
                done_reported: r.get::<_, i64>(5)? != 0,
                has_review_verdict: r.get::<_, i64>(6)? != 0,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    if sessions.is_empty() {
        return Ok(Vec::new());
    }

    let mut events_by_session: HashMap<String, SessionEventsAgg> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT e.session_id, e.kind, e.detail
             FROM harness_session_events e
             JOIN harness_sessions s ON s.id = e.session_id
             WHERE s.origin <> 'desktop'
               AND s.created_at >= ?1
               AND (?2 IS NULL OR s.purpose = ?2)
               AND e.kind IN (
                   'exited', 'commit', 'policy_decision', 'unblocked',
                   'failed_over', 'sandbox_denied', 'auth_failure',
                   'quota_failure', 'sandbox_failure', 'reported_done', 'pr'
               )",
        )?;
        let mut rows = stmt.query(params![since, purpose])?;
        while let Some(row) = rows.next()? {
            let sid: String = row.get(0)?;
            let kind: String = row.get(1)?;
            let detail_str: Option<String> = row.get(2)?;
            let detail = detail_str
                .as_deref()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
            let agg = events_by_session.entry(sid).or_default();
            match kind.as_str() {
                "exited" => {
                    if let Some(d) = detail.as_ref() {
                        if d.get("exit_code")
                            .and_then(serde_json::Value::as_i64)
                            .is_some_and(|c| c != 0)
                        {
                            agg.crashed = true;
                        }
                        let fk = d
                            .get("failure_kind")
                            .or_else(|| d.get("kind"))
                            .and_then(serde_json::Value::as_str);
                        if fk.is_some_and(is_lane_failure_kind) {
                            agg.auth_quota_sandbox_failures += 1;
                        }
                    }
                }
                "commit" => agg.commits += 1,
                "pr" => agg.opened_pr = true,
                "reported_done" => agg.reported_done = true,
                "policy_decision" => {
                    if detail
                        .as_ref()
                        .and_then(|d| d.get("outcome"))
                        .and_then(serde_json::Value::as_str)
                        == Some("escalated")
                    {
                        agg.policy_escalations += 1;
                    }
                }
                "unblocked" => {
                    if let Some(ms) = detail
                        .as_ref()
                        .and_then(|d| d.get("blocked_ms"))
                        .and_then(serde_json::Value::as_i64)
                        && ms >= 0
                    {
                        agg.dialog_waits_ms.push(ms);
                    }
                }
                "failed_over" | "sandbox_denied" | "auth_failure" | "quota_failure"
                | "sandbox_failure" => {
                    agg.auth_quota_sandbox_failures += 1;
                }
                _ => {}
            }
        }
    }

    // Earliest non-canary verdict per linked task_id.
    let mut first_verdict_by_task: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT tv.task_id, tv.verdict
             FROM task_verdicts tv
             WHERE tv.canary = 0
               AND tv.task_id IN (
                   SELECT DISTINCT mission_id
                   FROM harness_sessions
                   WHERE origin <> 'desktop'
                     AND created_at >= ?1
                     AND (?2 IS NULL OR purpose = ?2)
                     AND mission_id IS NOT NULL
               )
             ORDER BY tv.task_id, tv.created_at ASC, tv.rowid ASC",
        )?;
        let mut rows = stmt.query(params![since, purpose])?;
        while let Some(row) = rows.next()? {
            let task_id: String = row.get(0)?;
            let verdict: String = row.get(1)?;
            first_verdict_by_task.entry(task_id).or_insert(verdict);
        }
    }

    // Harness token and cost usage per session.
    let mut usage_by_session: HashMap<String, (u64, f64)> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT o.session_id,
                    COALESCE(SUM(COALESCE(o.input_tokens, 0) + COALESCE(o.output_tokens, 0)), 0),
                    COALESCE(SUM(o.cost_usd), 0.0)
             FROM task_outcomes o
             JOIN harness_sessions s ON s.id = o.session_id
             WHERE o.origin = ?1
               AND s.origin <> 'desktop'
               AND s.created_at >= ?2
               AND (?3 IS NULL OR s.purpose = ?3)
             GROUP BY o.session_id",
        )?;
        let mut rows = stmt.query(params![ORIGIN_HARNESS, since, purpose])?;
        while let Some(row) = rows.next()? {
            let sid: String = row.get(0)?;
            let tokens = row.get::<_, i64>(1)?.max(0) as u64;
            let cost: f64 = row.get(2)?;
            usage_by_session.insert(sid, (tokens, cost));
        }
    }

    // Group deterministically by (harness, purpose).
    let mut groups: BTreeMap<(String, String), Vec<&SessionStub>> = BTreeMap::new();
    for s in &sessions {
        groups
            .entry((
                hq_core::harness_alias::canonical_name(&s.harness).to_string(),
                s.purpose.clone(),
            ))
            .or_default()
            .push(s);
    }

    let mut out = Vec::with_capacity(groups.len());
    for ((harness, purpose), group) in groups {
        let total_runs = group.len() as u64;
        let mut crashed_runs = 0u64;
        let mut zero_diff_exit_runs = 0u64;
        let mut auth_quota_sandbox_failures = 0u64;
        let mut report_done_count = 0u64;
        let mut total_commits = 0u64;
        let mut policy_escalations = 0u64;
        let mut all_waits: Vec<i64> = Vec::new();
        let mut completed_runs = 0u64;
        let mut total_tokens = 0u64;
        let mut total_cost_usd = 0.0f64;
        let mut linked_tasks: BTreeSet<&str> = BTreeSet::new();

        for s in &group {
            let ev = events_by_session.get(&s.id);
            let crashed = s.status == "orphaned" || ev.is_some_and(|e| e.crashed);
            if crashed {
                crashed_runs += 1;
            }
            let commits = ev.map_or(0, |e| e.commits.max(u64::from(e.opened_pr)));
            total_commits += commits;

            // The column is dropped when a helper is given more work; the event stays.
            let done_reported = s.done_reported || ev.is_some_and(|e| e.reported_done);
            let ended = s.status != "running";
            if ended
                && s.purpose == "code"
                && commits == 0
                && !done_reported
                && !s.has_review_verdict
            {
                zero_diff_exit_runs += 1;
            }
            if let Some(e) = ev {
                auth_quota_sandbox_failures += e.auth_quota_sandbox_failures;
                policy_escalations += e.policy_escalations;
                all_waits.extend_from_slice(&e.dialog_waits_ms);
            }
            if done_reported {
                report_done_count += 1;
            }
            if done_reported || (s.purpose == "review" && s.has_review_verdict) {
                completed_runs += 1;
            }
            if let Some(tid) = s.mission_id.as_deref() {
                linked_tasks.insert(tid);
            }
            if let Some((toks, cost)) = usage_by_session.get(&s.id) {
                total_tokens = total_tokens.saturating_add(*toks);
                total_cost_usd += *cost;
            }
        }

        let mut reviewed_tasks = 0u64;
        let mut first_pass_review_passes = 0u64;
        for tid in linked_tasks {
            if let Some(verdict) = first_verdict_by_task.get(tid) {
                reviewed_tasks += 1;
                if verdict == "pass" {
                    first_pass_review_passes += 1;
                }
            }
        }

        let denom = total_runs as f64;
        let crash_rate = crashed_runs as f64 / denom;
        let non_crash_rate = 1.0 - crash_rate;
        let zero_diff_exit_rate = zero_diff_exit_runs as f64 / denom;
        let report_done_rate = report_done_count as f64 / denom;
        let commits_per_session = total_commits as f64 / denom;
        let first_pass_review_pass_rate =
            (reviewed_tasks > 0).then(|| first_pass_review_passes as f64 / reviewed_tasks as f64);
        let policy_escalations_per_session = policy_escalations as f64 / denom;
        let median_dialog_wait_ms = median_i64(&mut all_waits);
        let tokens_per_completed_task =
            (completed_runs > 0).then(|| total_tokens as f64 / completed_runs as f64);
        let cost_usd_per_completed_task =
            (completed_runs > 0).then(|| total_cost_usd / completed_runs as f64);

        out.push(ScorecardRow {
            harness,
            purpose,
            total_runs,
            crashed_runs,
            crash_rate,
            non_crash_rate,
            zero_diff_exit_runs,
            zero_diff_exit_rate,
            auth_quota_sandbox_failures,
            report_done_count,
            report_done_rate,
            total_commits,
            commits_per_session,
            reviewed_tasks,
            first_pass_review_passes,
            first_pass_review_pass_rate,
            policy_escalations,
            policy_escalations_per_session,
            median_dialog_wait_ms,
            completed_runs,
            total_tokens,
            total_cost_usd,
            tokens_per_completed_task,
            cost_usd_per_completed_task,
        });
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::harness_sessions_registry::{self as registry, NewSession, Placement};
    use crate::task_outcomes::{self, TaskOutcome};

    fn insert_session(
        c: &Connection,
        id: &str,
        harness: &str,
        purpose: &str,
        mission_id: Option<&str>,
        status: &str,
    ) {
        registry::insert(
            c,
            &NewSession {
                id,
                harness,
                label: id,
                cwd: "/repo",
                mission_id,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: Some(purpose),
            },
        )
        .unwrap();
        if status != "running" {
            c.execute(
                "UPDATE harness_sessions SET status = ?1 WHERE id = ?2",
                params![status, id],
            )
            .unwrap();
        }
    }

    fn setup_initiative(c: &Connection) {
        crate::tasks::create_space(c, "sp-1", "Test Space", "test-space").unwrap();
        crate::tasks::create_initiative(c, "init-1", "sp-1", None, "Init", "init", "TST").unwrap();
    }

    fn insert_task(c: &Connection, id: &str) {
        crate::tasks::create_task(
            c,
            id,
            "init-1",
            &crate::tasks::NewTask {
                title: id,
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn insert_verdict(c: &Connection, id: &str, task_id: &str, verdict: &str, created_at: &str) {
        c.execute(
            "INSERT INTO task_verdicts (id, task_id, tier, verdict, level, verifier, created_at)
             VALUES (?1, ?2, 1, ?3, 'peer', 'reviewer', ?4)",
            params![id, task_id, verdict, created_at],
        )
        .unwrap();
    }

    fn insert_usage(c: &Connection, session_id: &str, input: i64, output: i64, cost: f64) {
        let mut o = TaskOutcome::now(session_id, 1, "model-x", "provider-x", "coding");
        o.origin = ORIGIN_HARNESS.to_string();
        o.input_tokens = Some(input);
        o.output_tokens = Some(output);
        o.cost_usd = cost;
        task_outcomes::insert(c, &o).unwrap();
    }

    #[test]
    fn rolls_up_reliability_effectiveness_friction_and_cost_by_harness_and_purpose() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();

        db.with_conn(|c| {
            setup_initiative(c);
            insert_task(c, "task-1");
            insert_task(c, "task-2");

            // claude-code / code: 2 runs
            // Run 1: clean, reported done, 2 commits, first-pass review PASS, 1 escalation, wait 1000ms, usage 1000 tok / $0.10
            insert_session(c, "hs-c1", "claude-code", "code", Some("task-1"), "exited");
            registry::settle::store_done_report(
                c,
                "hs-c1",
                &registry::settle::DoneReport {
                    summary: "done".into(),
                    artifacts: vec![],
                    ..Default::default()
                },
            )?;
            registry::record_event(c, "hs-c1", "commit", "supervisor", None)?;
            registry::record_event(c, "hs-c1", "commit", "supervisor", None)?;
            registry::record_event(c, "hs-c1", "exited", "supervisor", Some(r#"{"exit_code":0}"#))?;
            registry::record_event(
                c,
                "hs-c1",
                "policy_decision",
                "supervisor",
                Some(r#"{"outcome":"escalated","kind":"command"}"#),
            )?;
            registry::record_event(
                c,
                "hs-c1",
                "policy_decision",
                "supervisor",
                Some(r#"{"outcome":"allowed","kind":"command"}"#),
            )?;
            registry::record_event(
                c,
                "hs-c1",
                "unblocked",
                "supervisor",
                Some(r#"{"blocked_ms":1000}"#),
            )?;
            insert_verdict(c, "v1", "task-1", "pass", "2026-12-10 10:00:00");
            insert_usage(c, "hs-c1", 600, 400, 0.10);

            // Run 2: crashed (exit_code=1), 0 commits, no done report (counts as zero-diff exit too),
            // failed_over (quota), first-pass review FAIL (even though second pass passed), wait 3000ms, usage 500 tok / $0.05
            insert_session(c, "hs-c2", "claude-code", "code", Some("task-2"), "exited");
            registry::record_event(c, "hs-c2", "exited", "supervisor", Some(r#"{"exit_code":1}"#))?;
            registry::record_event(
                c,
                "hs-c2",
                "failed_over",
                "hq",
                Some(r#"{"kind":"quota"}"#),
            )?;
            registry::record_event(
                c,
                "hs-c2",
                "unblocked",
                "supervisor",
                Some(r#"{"blocked_ms":3000}"#),
            )?;
            insert_verdict(c, "v2a", "task-2", "fail", "2026-12-10 11:00:00");
            insert_verdict(c, "v2b", "task-2", "pass", "2026-12-10 12:00:00");
            insert_usage(c, "hs-c2", 300, 200, 0.05);

            // codex / review: 1 run, clean review verdict, no task_verdicts
            insert_session(c, "hs-r1", "codex", "review", None, "exited");
            registry::settle::store_review_verdict(c, "hs-r1", r#"{"criteria":[]}"#)?;
            insert_usage(c, "hs-r1", 200, 100, 0.02);

            // Desktop session must be ignored.
            insert_session(c, "hs-desk", "claude-code", "code", None, "exited");
            c.execute(
                "UPDATE harness_sessions SET origin = 'desktop' WHERE id = 'hs-desk'",
                [],
            )?;

            // Session outside the 30-day window must be ignored.
            insert_session(c, "hs-old", "claude-code", "code", None, "exited");
            c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-45 days') WHERE id = 'hs-old'",
                [],
            )?;

            let rows = rollup_at(c, now, 30, None)?;
            assert_eq!(rows.len(), 2);

            let cc = &rows[0];
            assert_eq!(cc.harness, "claude-code");
            assert_eq!(cc.purpose, "code");
            assert_eq!(cc.total_runs, 2);
            assert_eq!(cc.crashed_runs, 1);
            assert!((cc.crash_rate - 0.5).abs() < 1e-9);
            assert!((cc.non_crash_rate - 0.5).abs() < 1e-9);
            assert_eq!(cc.zero_diff_exit_runs, 1);
            assert!((cc.zero_diff_exit_rate - 0.5).abs() < 1e-9);
            assert_eq!(cc.auth_quota_sandbox_failures, 1);
            assert_eq!(cc.report_done_count, 1);
            assert!((cc.report_done_rate - 0.5).abs() < 1e-9);
            assert_eq!(cc.total_commits, 2);
            assert!((cc.commits_per_session - 1.0).abs() < 1e-9);
            assert_eq!(cc.reviewed_tasks, 2);
            assert_eq!(cc.first_pass_review_passes, 1);
            assert_eq!(cc.first_pass_review_pass_rate, Some(0.5));
            assert_eq!(cc.policy_escalations, 1);
            assert!((cc.policy_escalations_per_session - 0.5).abs() < 1e-9);
            assert_eq!(cc.median_dialog_wait_ms, Some(2000));
            assert_eq!(cc.completed_runs, 1);
            assert_eq!(cc.total_tokens, 1500);
            assert!((cc.total_cost_usd - 0.15).abs() < 1e-9);
            assert_eq!(cc.tokens_per_completed_task, Some(1500.0));
            assert!((cc.cost_usd_per_completed_task.unwrap() - 0.15).abs() < 1e-9);

            let codex = &rows[1];
            assert_eq!(codex.harness, "codex");
            assert_eq!(codex.purpose, "review");
            assert_eq!(codex.total_runs, 1);
            assert_eq!(codex.zero_diff_exit_runs, 0);
            assert_eq!(codex.completed_runs, 1);
            assert_eq!(codex.first_pass_review_pass_rate, None);
            assert_eq!(codex.tokens_per_completed_task, Some(300.0));

            // Purpose filter narrows to only matching purpose.
            let only_review = rollup_at(c, now, 30, Some("review"))?;
            assert_eq!(only_review.len(), 1);
            assert_eq!(only_review[0].harness, "codex");

            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn median_is_exact_for_odd_even_and_empty() {
        assert_eq!(median_i64(&mut []), None);
        assert_eq!(median_i64(&mut [5]), Some(5));
        assert_eq!(median_i64(&mut [9, 1, 5]), Some(5));
        assert_eq!(median_i64(&mut [4, 1, 3, 2]), Some(2));
    }

    #[test]
    fn window_excludes_old_sessions_and_includes_those_inside() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-new", "codex", "code", None, "exited");
            insert_session(c, "hs-old", "codex", "code", None, "exited");
            c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-31 days') WHERE id = 'hs-old'",
                [],
            )?;
            let rows = rollup(c, 30, None)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].total_runs, 1);
            let wide = rollup(c, 60, None)?;
            assert_eq!(wide[0].total_runs, 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn desktop_origin_sessions_are_excluded_everywhere() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-desk", "codex", "code", None, "exited");
            c.execute(
                "UPDATE harness_sessions SET origin = 'desktop' WHERE id = 'hs-desk'",
                [],
            )?;
            registry::record_event(
                c,
                "hs-desk",
                "exited",
                "supervisor",
                Some(r#"{"exit_code":1}"#),
            )?;
            insert_usage(c, "hs-desk", 100, 100, 1.0);
            assert!(rollup(c, 30, None)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn purpose_filter_keeps_only_that_purpose() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-a", "codex", "code", None, "exited");
            insert_session(c, "hs-b", "codex", "research", None, "exited");
            let rows = rollup(c, 30, Some("research"))?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].purpose, "research");
            assert_eq!(rows[0].total_runs, 1);
            assert_eq!(rollup(c, 30, Some(" "))?.len(), 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn only_code_sessions_count_as_zero_diff_exits() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for (id, purpose) in [
                ("hs-code", "code"),
                ("hs-res", "research"),
                ("hs-mon", "monitor"),
            ] {
                insert_session(c, id, "codex", purpose, None, "exited");
            }
            let rows = rollup(c, 30, None)?;
            assert_eq!(rows.len(), 3);
            for r in rows {
                let want = u64::from(r.purpose == "code");
                assert_eq!(r.zero_diff_exit_runs, want, "{}", r.purpose);
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn crash_rules_exit_code_orphaned_and_zero_exit() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-ok", "codex", "code", None, "exited");
            registry::record_event(
                c,
                "hs-ok",
                "exited",
                "supervisor",
                Some(r#"{"exit_code":0}"#),
            )?;
            insert_session(c, "hs-bad", "codex", "code", None, "exited");
            registry::record_event(
                c,
                "hs-bad",
                "exited",
                "supervisor",
                Some(r#"{"exit_code":2}"#),
            )?;
            insert_session(c, "hs-orph", "codex", "code", None, "orphaned");
            let rows = rollup(c, 30, None)?;
            assert_eq!(rows[0].total_runs, 3);
            assert_eq!(rows[0].crashed_runs, 2);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn first_verdict_per_task_wins_and_canary_is_ignored() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            setup_initiative(c);
            insert_task(c, "task-1");
            insert_session(c, "hs-1", "codex", "code", Some("task-1"), "exited");
            insert_verdict(c, "v-late-pass", "task-1", "pass", "2026-12-11 10:00:00");
            insert_verdict(c, "v-first-fail", "task-1", "fail", "2026-12-10 10:00:00");
            c.execute(
                "INSERT INTO task_verdicts (id, task_id, tier, verdict, level, verifier, created_at, canary)
                 VALUES ('v-canary', 'task-1', 1, 'pass', 'peer', 'reviewer', '2026-12-01 10:00:00', 1)",
                [],
            )?;
            let rows = rollup(c, 30, None)?;
            assert_eq!(rows[0].reviewed_tasks, 1);
            assert_eq!(rows[0].first_pass_review_passes, 0);
            assert_eq!(rows[0].first_pass_review_pass_rate, Some(0.0));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn empty_window_returns_empty_vec() {
        let db = Database::open_memory().unwrap();
        let rows = db.with_conn(|c| rollup(c, 30, None)).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn an_alias_and_its_harness_share_one_row() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-a", "agy", "code", None, "exited");
            insert_session(c, "hs-b", "antigravity", "code", None, "exited");
            registry::record_event(c, "hs-a", "commit", "supervisor", None)?;
            let rows = rollup(c, 30, None)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].harness, "antigravity");
            assert_eq!((rows[0].total_runs, rows[0].total_commits), (2, 1));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_run_that_opened_a_pull_request_is_not_a_zero_diff_exit() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-old", "hq-edge", "code", None, "exited");
            registry::record_event(c, "hs-old", "pr", "hq-edge", None)?;
            registry::record_event(c, "hs-old", "pr", "hq-edge", None)?;
            insert_session(c, "hs-new", "hq-edge", "code", None, "exited");
            registry::record_event(c, "hs-new", "commit", "hq-edge", None)?;
            registry::record_event(c, "hs-new", "commit", "hq-edge", None)?;
            registry::record_event(c, "hs-new", "pr", "hq-edge", None)?;
            insert_session(c, "hs-empty", "hq-edge", "code", None, "exited");
            let row = &rollup(c, 7, Some("code"))?[0];
            assert_eq!((row.total_runs, row.total_commits), (3, 3));
            assert_eq!(row.zero_diff_exit_runs, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_report_still_counts_after_the_helper_was_given_more_work() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert_session(c, "hs-r", "codex", "code", None, "stopped");
            let report = registry::settle::DoneReport::default();
            registry::settle::store_done_report(c, "hs-r", &report)?;
            registry::settle::clear(c, "hs-r")?;
            let row = &rollup(c, 7, Some("code"))?[0];
            assert_eq!(row.report_done_count, 1);
            assert_eq!(row.zero_diff_exit_runs, 0);
            Ok(())
        })
        .unwrap();
    }
}
