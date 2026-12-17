//! Tasks whose pull request HQ opened and nobody has seen merge yet, and how much of an
//! initiative is still open. Read-only queries for the pipeline's merge step.

use anyhow::Result;
use rusqlite::{Connection, params};

/// One task awaiting the merge of its newest pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPrTask {
    pub task_id: String,
    pub pr_url: String,
}

/// Tasks still `ready_for_review` or `in_progress` whose newest `pr` link HQ produced in the last
/// `window_days` days, newest first. Archived tasks are skipped.
pub fn open_pr_tasks(conn: &Connection, window_days: u32, limit: usize) -> Result<Vec<OpenPrTask>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, l.ref FROM tasks t
         JOIN task_links l ON l.id = (
           SELECT MAX(id) FROM task_links WHERE task_id = t.id AND kind = 'pr' AND direction = 'produced')
         WHERE t.status IN ('ready_for_review', 'in_progress') AND t.archived_at IS NULL
           AND l.created_at >= datetime('now', ?1)
         ORDER BY l.id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![format!("-{window_days} days"), limit as i64], |r| {
            Ok(OpenPrTask {
                task_id: r.get(0)?,
                pr_url: r.get(1)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Tasks of an initiative that are not complete, and how many there are in all (archived ones
/// excluded).
pub fn initiative_progress(conn: &Connection, initiative: &str) -> Result<(i64, i64)> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(status <> 'complete'), 0), COUNT(*) FROM tasks
         WHERE initiative_id = ?1 AND archived_at IS NULL",
        params![initiative],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}
