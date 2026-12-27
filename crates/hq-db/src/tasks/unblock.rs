//! Blocked tasks, and what was noticed about what they wait on. The notice is a comment on the
//! task, so it shows in its history, travels with it and is said once. Nothing here moves a task.

use super::*;

/// The author of the comment that says a wait is over.
pub const UNBLOCK_ACTOR: &str = "unblock-watch";

/// Blocked, in view and not held by the owner.
const WATCHED: &str = "t.status = 'blocked' AND t.hold IS NULL AND t.archived_at IS NULL \
     AND t.shelved_at IS NULL \
     AND (SELECT i.shelved_at FROM initiatives i WHERE i.id = t.initiative_id) IS NULL";

/// A blocked task, with the words that say what it waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedWait {
    pub task_id: String,
    pub waiting_on: String,
    pub blocked_reason: String,
    /// It depends on other tasks and every one of them is finished.
    pub dependencies_done: bool,
}

/// The blocked tasks to look at, the most recently blocked first.
pub fn blocked_waits(conn: &Connection) -> Result<Vec<BlockedWait>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, COALESCE(t.waiting_on, ''), COALESCE(t.blocked_reason, ''), \
                EXISTS (SELECT 1 FROM task_dependencies d WHERE d.task_id = t.id) \
                AND NOT EXISTS (SELECT 1 FROM task_dependencies d \
                                JOIN tasks x ON x.id = d.depends_on_task_id \
                                WHERE d.task_id = t.id AND x.status <> 'complete' \
                                  AND x.archived_at IS NULL) \
         FROM tasks t WHERE {WATCHED} \
         ORDER BY datetime(COALESCE(t.blocked_since, t.created_at)) DESC, t.id"
    ))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(BlockedWait {
                task_id: r.get(0)?,
                waiting_on: r.get(1)?,
                blocked_reason: r.get(2)?,
                dependencies_done: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Whether the task with this display id is finished; `None` when there is no such task.
pub fn task_finished(conn: &Connection, display_id: &str) -> Result<Option<bool>> {
    Ok(conn
        .query_row(
            "SELECT status = 'complete' OR archived_at IS NOT NULL FROM tasks WHERE display_id = ?1",
            params![display_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Puts `body` on the task unless it has been said since the task was last blocked. True when it
/// was added.
pub fn note_wait_over(conn: &Connection, task_id: &str, body: &str) -> Result<bool> {
    let said: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_comments c JOIN tasks t ON t.id = c.task_id \
         WHERE c.task_id = ?1 AND c.author = ?2 AND c.body = ?3 \
           AND datetime(c.created_at) >= datetime(COALESCE(t.blocked_since, t.created_at)))",
        params![task_id, UNBLOCK_ACTOR, body],
        |r| r.get(0),
    )?;
    if !said {
        add_comment(conn, task_id, UNBLOCK_ACTOR, body, None)?;
    }
    Ok(!said)
}

/// Display ids of tasks still blocked whose wait was noticed to be over in the last `days` days.
pub fn waits_over(conn: &Connection, days: i64, limit: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.display_id FROM tasks t JOIN task_comments c ON c.task_id = t.id \
         WHERE {WATCHED} AND c.author = ?1 AND datetime(c.created_at) >= datetime('now', ?2) \
           AND datetime(c.created_at) >= datetime(COALESCE(t.blocked_since, t.created_at)) \
         GROUP BY t.id ORDER BY MAX(c.id) DESC LIMIT ?3"
    ))?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = stmt
        .query_map(
            params![UNBLOCK_ACTOR, format!("-{days} days"), limit],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
