//! State of a native `hq-edge` session (`sql/213_edge_sessions.sql`): the phase of the Rust state
//! machine in `hq_tools::harness_session::edge`, the pull request, fix attempts, spend and the
//! exact reason it stopped. Written only by that machine and its stop path.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::tasks;

/// The longest steering note or reason kept.
pub const MAX_TEXT_CHARS: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EdgeRow {
    pub session_id: String,
    pub repo: String,
    pub branch: String,
    pub task_id: Option<String>,
    pub phase: String,
    pub checkout_path: Option<String>,
    pub pr_url: Option<String>,
    pub fix_attempts: i64,
    pub max_fixes: i64,
    pub model: Option<String>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cost_usd: f64,
    pub blocked_reason: Option<String>,
    pub stop_requested: bool,
    /// The commit of the branch this session took over from another helper (a handover).
    pub start_sha: Option<String>,
    /// Bytes pulled over the network by the repository clone and fetches.
    pub bytes_transferred: i64,
    /// JSON list of the repository paths the session may edit; `[]` when none was declared.
    pub scope: String,
    /// JSON of the latest scope-drift escalation, if any.
    pub scope_drift: Option<String>,
    /// JSON list of out-of-scope files HQ approved.
    pub approved_out_of_scope: String,
    /// JSON of the diff the last publish preview found.
    pub diff_stats: Option<String>,
    /// The branch, tag or commit the checkout starts from; `None` is the default branch.
    pub base_ref: Option<String>,
    /// The commit that checkout turned out to be.
    pub base_commit: Option<String>,
    /// What the coder said at the end of its last turn.
    pub report: Option<String>,
    /// The computer the coder runs on; `None` is HQ's own machine.
    pub computer: Option<String>,
    /// The checkout on that computer the coder works from.
    pub computer_folder: Option<String>,
}

const COLS: &str = "session_id, repo, branch, task_id, phase, checkout_path, pr_url, fix_attempts, max_fixes, model, tokens_in, tokens_out, cost_usd, blocked_reason, stop_requested, start_sha, bytes_transferred, scope, scope_drift, approved_out_of_scope, diff_stats, base_ref, base_commit, report, computer, computer_folder";

fn row(r: &rusqlite::Row) -> rusqlite::Result<EdgeRow> {
    Ok(EdgeRow {
        session_id: r.get(0)?,
        repo: r.get(1)?,
        branch: r.get(2)?,
        task_id: r.get(3)?,
        phase: r.get(4)?,
        checkout_path: r.get(5)?,
        pr_url: r.get(6)?,
        fix_attempts: r.get(7)?,
        max_fixes: r.get(8)?,
        model: r.get(9)?,
        tokens_in: r.get(10)?,
        tokens_out: r.get(11)?,
        cost_usd: r.get(12)?,
        blocked_reason: r.get(13)?,
        stop_requested: r.get::<_, i64>(14)? != 0,
        start_sha: r.get(15)?,
        bytes_transferred: r.get(16)?,
        scope: r.get(17)?,
        scope_drift: r.get(18)?,
        approved_out_of_scope: r.get(19)?,
        diff_stats: r.get(20)?,
        base_ref: r.get(21)?,
        base_commit: r.get(22)?,
        report: r.get(23)?,
        computer: r.get(24)?,
        computer_folder: r.get(25)?,
    })
}

pub fn insert(
    conn: &Connection,
    session_id: &str,
    repo: &str,
    branch: &str,
    task_id: Option<&str>,
    phase: &str,
    max_fixes: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO edge_sessions (session_id, repo, branch, task_id, phase, max_fixes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![session_id, repo, branch, task_id, phase, max_fixes],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, session_id: &str) -> Result<Option<EdgeRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM edge_sessions WHERE session_id = ?1"),
            params![session_id],
            row,
        )
        .optional()?)
}

/// Sends a session's coder to `computer`, to work from the checkout in `folder` there.
pub fn set_computer(
    conn: &Connection,
    session_id: &str,
    computer: &str,
    folder: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET computer = ?1, computer_folder = ?2,
             updated_at = datetime('now') WHERE session_id = ?3",
        params![computer, folder, session_id],
    )?;
    Ok(())
}

/// Counts `tokens` against today's runs on other computers and returns today's total. Counting
/// none reads it.
pub fn count_computer_tokens(conn: &Connection, tokens: i64) -> Result<i64> {
    conn.execute(
        "INSERT INTO computer_coder_usage (day, tokens) VALUES (date('now'), ?1)
         ON CONFLICT(day) DO UPDATE SET tokens = tokens + ?1",
        params![tokens],
    )?;
    Ok(conn.query_row(
        "SELECT tokens FROM computer_coder_usage WHERE day = date('now')",
        [],
        |r| r.get(0),
    )?)
}

/// Marks a session as the continuation of work another helper left on `branch`: the commit it
/// starts from, and the pull request that already exists (so there stays one per task).
pub fn set_takeover(
    conn: &Connection,
    session_id: &str,
    start_sha: Option<&str>,
    pr_url: Option<&str>,
) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET start_sha = ?1, pr_url = COALESCE(?2, pr_url),
             updated_at = datetime('now') WHERE session_id = ?3",
        params![start_sha, pr_url, session_id],
    )?;
    Ok(())
}

/// Stores the paths the session may edit, as a JSON list.
pub fn set_scope(conn: &Connection, session_id: &str, scope_json: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET scope = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![scope_json, session_id],
    )?;
    Ok(())
}

/// Stores the latest publish preview's diff.
pub fn set_diff_stats(conn: &Connection, session_id: &str, stats_json: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET diff_stats = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![stats_json, session_id],
    )?;
    Ok(())
}

/// Stores a scope-drift escalation as it is raised.
pub fn set_scope_drift(conn: &Connection, session_id: &str, drift_json: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET scope_drift = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![drift_json, session_id],
    )?;
    Ok(())
}

/// Records HQ's decision on the pending escalation. Only a `pending` one is decided, so two
/// answers cannot both win; an approval also widens the list of approved files in the same
/// transaction. Returns whether this call made the decision.
pub fn decide_scope_drift(
    conn: &Connection,
    session_id: &str,
    drift_json: &str,
    approved_json: Option<&str>,
) -> Result<bool> {
    tasks::in_write_tx(conn, |conn| {
        let changed = conn.execute(
            "UPDATE edge_sessions SET scope_drift = ?1, updated_at = datetime('now')
             WHERE session_id = ?2 AND json_extract(scope_drift, '$.status') = 'pending'",
            params![drift_json, session_id],
        )?;
        if changed > 0
            && let Some(approved) = approved_json
        {
            conn.execute(
                "UPDATE edge_sessions SET approved_out_of_scope = ?1 WHERE session_id = ?2",
                params![approved, session_id],
            )?;
        }
        Ok(changed > 0)
    })
}

pub fn set_phase(conn: &Connection, session_id: &str, phase: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET phase = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![phase, session_id],
    )?;
    Ok(())
}

pub fn set_checkout(conn: &Connection, session_id: &str, path: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET checkout_path = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![path, session_id],
    )?;
    Ok(())
}

pub fn set_base_ref(conn: &Connection, session_id: &str, base_ref: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET base_ref = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![base_ref, session_id],
    )?;
    Ok(())
}

pub fn set_base_commit(conn: &Connection, session_id: &str, commit: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET base_commit = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![commit, session_id],
    )?;
    Ok(())
}

pub fn set_report(conn: &Connection, session_id: &str, report: &str) -> Result<()> {
    let report: String = report.chars().take(MAX_TEXT_CHARS).collect();
    conn.execute(
        "UPDATE edge_sessions SET report = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![report, session_id],
    )?;
    Ok(())
}

pub fn set_model(conn: &Connection, session_id: &str, model: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET model = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![model, session_id],
    )?;
    Ok(())
}

pub fn count_fix(conn: &Connection, session_id: &str) -> Result<i64> {
    conn.execute(
        "UPDATE edge_sessions SET fix_attempts = fix_attempts + 1, updated_at = datetime('now')
         WHERE session_id = ?1",
        params![session_id],
    )?;
    Ok(conn.query_row(
        "SELECT fix_attempts FROM edge_sessions WHERE session_id = ?1",
        params![session_id],
        |r| r.get(0),
    )?)
}

/// Adds what one coder run cost. Called after every run, so a session that blocks later still
/// shows what it spent.
pub fn add_spend(
    conn: &Connection,
    session_id: &str,
    tokens_in: i64,
    tokens_out: i64,
    cost_usd: f64,
) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET tokens_in = tokens_in + ?1, tokens_out = tokens_out + ?2,
             cost_usd = cost_usd + ?3, updated_at = datetime('now') WHERE session_id = ?4",
        params![
            tokens_in.max(0),
            tokens_out.max(0),
            cost_usd.max(0.0),
            session_id
        ],
    )?;
    Ok(())
}

/// Records the pull request on the session and, when it works a task, on the task's links, in one
/// transaction: a reader never sees one without the other.
pub fn record_pr(conn: &Connection, session_id: &str, pr_url: &str) -> Result<()> {
    tasks::in_write_tx(conn, |conn| {
        conn.execute(
            "UPDATE edge_sessions SET pr_url = ?1, updated_at = datetime('now') WHERE session_id = ?2",
            params![pr_url, session_id],
        )?;
        let task: Option<String> = conn
            .query_row(
                "SELECT task_id FROM edge_sessions WHERE session_id = ?1",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        if let Some(task) = task {
            tasks::add_task_link(
                conn,
                &task,
                tasks::LINK_PR,
                pr_url,
                "pull request",
                None,
                "hq-edge",
            )?;
        }
        Ok(())
    })
}

/// Sessions that stopped in `blocked` with a reason starting `prefix`, oldest first.
/// Excludes sessions that have already been handed over (`task_handovers.outcome = 'moved'`).
pub fn blocked_with_reason_prefix(conn: &Connection, prefix: &str) -> Result<Vec<EdgeRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM edge_sessions
         WHERE phase = 'blocked'
           AND substr(blocked_reason, 1, length(?1)) = ?1
           AND NOT EXISTS (
               SELECT 1 FROM task_handovers
               WHERE from_session = edge_sessions.session_id AND outcome = 'moved'
           )
         ORDER BY updated_at, session_id"
    ))?;
    Ok(stmt
        .query_map(params![prefix], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Forgets why a session blocked, when it is picked up again from its checkpoint.
pub fn clear_blocked(conn: &Connection, session_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE edge_sessions SET blocked_reason = NULL, updated_at = datetime('now')
         WHERE session_id = ?1",
        params![session_id],
    )?;
    Ok(())
}

/// Sessions the registry still calls running that have a checkpoint and are not over: what a
/// restart leaves behind. Whether this process drives one is for the caller to check.
pub fn interrupted(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT e.session_id FROM edge_sessions e
         JOIN edge_checkpoints k ON k.session_id = e.session_id
         JOIN harness_sessions h ON h.id = e.session_id
         WHERE h.status = 'running' AND e.stop_requested = 0
           AND e.phase NOT IN ('ready_for_review', 'blocked', 'handed_over', 'stopped')
         ORDER BY e.updated_at, e.session_id",
    )?;
    Ok(stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn set_blocked(conn: &Connection, session_id: &str, reason: &str) -> Result<()> {
    let reason: String = reason.chars().take(MAX_TEXT_CHARS).collect();
    conn.execute(
        "UPDATE edge_sessions SET blocked_reason = ?1, updated_at = datetime('now') WHERE session_id = ?2",
        params![reason, session_id],
    )?;
    Ok(())
}

/// Asks the machine to stop at its next step. Returns whether a row was found.
pub fn request_stop(conn: &Connection, session_id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE edge_sessions SET stop_requested = 1, updated_at = datetime('now') WHERE session_id = ?1",
        params![session_id],
    )? > 0)
}

pub fn queue_steering(conn: &Connection, session_id: &str, body: &str) -> Result<i64> {
    let body: String = body.chars().take(MAX_TEXT_CHARS).collect();
    conn.execute(
        "INSERT INTO edge_steering (session_id, body) VALUES (?1, ?2)",
        params![session_id, body],
    )?;
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM edge_steering WHERE session_id = ?1 AND taken = 0",
        params![session_id],
        |r| r.get(0),
    )?)
}

/// Every note not yet taken, oldest first, marked taken.
pub fn take_steering(conn: &Connection, session_id: &str) -> Result<Vec<String>> {
    tasks::in_write_tx(conn, |conn| {
        let mut stmt = conn.prepare(
            "SELECT body FROM edge_steering WHERE session_id = ?1 AND taken = 0 ORDER BY id",
        )?;
        let notes = stmt
            .query_map(params![session_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        conn.execute(
            "UPDATE edge_steering SET taken = 1 WHERE session_id = ?1 AND taken = 0",
            params![session_id],
        )?;
        Ok(notes)
    })
}

pub fn pending_steering(conn: &Connection, session_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM edge_steering WHERE session_id = ?1 AND taken = 0",
        params![session_id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn spend_adds_up_and_steering_is_taken_once_in_order() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert(c, "hs-e", "o/r", "hq/x", None, "cloning", 3)?;
            add_spend(c, "hs-e", 100, 20, 0.5)?;
            add_spend(c, "hs-e", 50, 5, 0.25)?;
            let r = get(c, "hs-e")?.unwrap();
            assert_eq!((r.tokens_in, r.tokens_out), (150, 25));
            assert!((r.cost_usd - 0.75).abs() < 1e-9);
            assert_eq!(queue_steering(c, "hs-e", "use tabs")?, 1);
            assert_eq!(queue_steering(c, "hs-e", "and a test")?, 2);
            assert_eq!(take_steering(c, "hs-e")?, vec!["use tabs", "and a test"]);
            assert!(take_steering(c, "hs-e")?.is_empty());
            assert_eq!(count_fix(c, "hs-e")?, 1);
            Ok(())
        })
        .unwrap();
    }
}
