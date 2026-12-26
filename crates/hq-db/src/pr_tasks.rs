//! Tasks whose pull request HQ opened and nobody has seen merge yet, and how much of an
//! initiative is still open. Read-only queries for the pipeline's merge step.

use crate::rows::RowsExt;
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
        .readable()?;
    Ok(rows)
}

/// Whether a merge alone settles this task when no chat is following its pull request: it still
/// waits for review, HQ wrote the link itself, and no commit on another branch came after it.
pub fn merge_settles(conn: &Connection, task_id: &str, pr_url: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM tasks t JOIN task_links l ON l.task_id = t.id
           WHERE t.id = ?1 AND t.status = 'ready_for_review' AND t.archived_at IS NULL
             AND l.kind = 'pr' AND l.direction = 'produced' AND l.ref = ?2
             AND l.created_by IN ('hq-finish-record', 'hq-edge')
             AND NOT EXISTS (SELECT 1 FROM task_links c
               WHERE c.task_id = t.id AND c.kind = 'commit' AND c.direction = 'produced'
                 AND c.id > l.id AND l.label LIKE 'branch %' AND c.label <> l.label))",
        params![task_id, pr_url],
        |r| r.get(0),
    )?)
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

/// One slice of an epic as the owner reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicRow {
    pub display_id: String,
    pub title: String,
    pub status: String,
    /// The newest pull request HQ produced for it, if any.
    pub pr_url: Option<String>,
    /// Display ids of the slices it waits on.
    pub waits_on: Vec<String>,
}

/// The slices of an initiative in the order they were filed (top-level and follow-up tasks alike),
/// archived ones excluded.
pub fn epic_rows(conn: &Connection, initiative: &str) -> Result<Vec<EpicRow>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.display_id, t.title, t.status,
           (SELECT l.ref FROM task_links l WHERE l.task_id = t.id AND l.kind = 'pr'
              AND l.direction = 'produced' ORDER BY l.id DESC LIMIT 1)
         FROM tasks t WHERE t.initiative_id = ?1 AND t.archived_at IS NULL ORDER BY t.rowid",
    )?;
    let base: Vec<(String, EpicRow)> = stmt
        .query_map(params![initiative], |r| {
            Ok((
                r.get::<_, String>(0)?,
                EpicRow {
                    display_id: r.get(1)?,
                    title: r.get(2)?,
                    status: r.get(3)?,
                    pr_url: r.get(4)?,
                    waits_on: Vec::new(),
                },
            ))
        })?
        .readable()?;
    let mut deps = conn.prepare(
        "SELECT b.display_id FROM task_dependencies d JOIN tasks b ON b.id = d.depends_on_task_id
         WHERE d.task_id = ?1 ORDER BY b.rowid",
    )?;
    let mut rows = Vec::with_capacity(base.len());
    for (id, mut row) in base {
        row.waits_on = deps
            .query_map(params![id], |r| r.get::<_, String>(0))?
            .readable()?;
        rows.push(row);
    }
    Ok(rows)
}

/// The table the owner reads: one line per slice, its state, its pull request and what it waits on.
pub fn epic_table(rows: &[EpicRow]) -> String {
    rows.iter()
        .map(|r| {
            let pr = r
                .pr_url
                .as_deref()
                .map(|u| format!(", {u}"))
                .unwrap_or_default();
            let waits = if r.waits_on.is_empty() {
                String::new()
            } else {
                format!(", waits on {}", r.waits_on.join(" "))
            };
            format!("- {} {} ({}{pr}{waits})", r.display_id, r.title, r.status)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
