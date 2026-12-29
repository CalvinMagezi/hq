//! Whether a task's text could have come from outside text a session read. Set when a tainted
//! session creates the task or edits its title or description; never cleared, so an injected page
//! cannot write a task and have a later clean session start a wide helper from it.

use anyhow::Result;
use rusqlite::{Connection, params};

pub fn mark_origin_tainted(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        // Only a first mark writes: any update of the row moves its version.
        "UPDATE tasks SET origin_tainted = 1 WHERE (id = ?1 OR display_id = ?1) AND origin_tainted = 0",
        params![task_id],
    )?;
    Ok(())
}

/// False for a task that is not found.
pub fn is_origin_tainted(conn: &Connection, task: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT origin_tainted FROM tasks WHERE id = ?1 OR display_id = ?1",
            params![task],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v != 0)
        .unwrap_or(false))
}

/// Whether `text` names, by id or display id, a task whose words could have come from outside text.
pub fn names_origin_tainted(conn: &Connection, text: &str) -> Result<bool> {
    let words: std::collections::HashSet<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .collect();
    let mut stmt =
        conn.prepare_cached("SELECT id, display_id FROM tasks WHERE origin_tainted = 1")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let (id, display): (String, Option<String>) = (row.get(0)?, row.get(1)?);
        if words.contains(id.as_str()) || display.is_some_and(|d| words.contains(d.as_str())) {
            return Ok(true);
        }
    }
    Ok(false)
}
