//! MCP tasks: connector calls that wait on the owner, kept until the client fetches the result.
//! A task goes `waiting` to `running` to `done`, or `waiting` to `done` or `cancelled`. Every
//! change names the state it expects, so two requests cannot both move one task.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The owner has not answered, or the client has not asked since they did.
    Waiting,
    Running,
    /// Over, with an outcome.
    Done,
    Cancelled,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "done" => Self::Done,
            // An unknown state runs nothing.
            _ => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub grant_id: String,
    pub approval_key: String,
    /// The `tools/call` params as received. Cleared once the task is over.
    pub call: Option<String>,
    /// The stored text the approval showed, when the call works on one. Cleared with `call`.
    pub stored: Option<String>,
    pub tool: String,
    pub args_sha256: String,
    pub state: State,
    /// Which process is running it.
    pub runner: Option<String>,
    /// How it ended, as JSON: `{"result": ..}` or `{"error": ..}`.
    pub outcome: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: i64,
}

/// What a new task holds; it starts `waiting`.
pub struct NewTask<'a> {
    pub id: &'a str,
    pub grant_id: &'a str,
    pub approval_key: &'a str,
    pub call: &'a str,
    pub stored: Option<&'a str>,
    pub tool: &'a str,
    pub args_sha256: &'a str,
}

const COLUMNS: &str = "id, grant_id, approval_key, call, stored, tool, args_sha256, state, runner, \
                       outcome, created_at, updated_at, expires_at";

fn read(r: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        grant_id: r.get(1)?,
        approval_key: r.get(2)?,
        call: r.get(3)?,
        stored: r.get(4)?,
        tool: r.get(5)?,
        args_sha256: r.get(6)?,
        state: State::parse(&r.get::<_, String>(7)?),
        runner: r.get(8)?,
        outcome: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
        expires_at: r.get(12)?,
    })
}

pub fn insert(conn: &Connection, new: &NewTask<'_>, now: i64, expires_at: i64) -> Result<Task> {
    conn.execute(
        "INSERT INTO mcp_tasks (id, grant_id, approval_key, call, stored, tool, args_sha256,
                                state, created_at, updated_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)",
        params![
            new.id,
            new.grant_id,
            new.approval_key,
            new.call,
            new.stored,
            new.tool,
            new.args_sha256,
            State::Waiting.as_str(),
            now,
            expires_at
        ],
    )?;
    get(conn, new.grant_id, new.id, now)?.ok_or_else(|| anyhow::anyhow!("task was not kept"))
}

/// A live task of this grant. Another grant's, or an expired one, does not exist.
pub fn get(conn: &Connection, grant_id: &str, id: &str, now: i64) -> Result<Option<Task>> {
    let mut stmt = conn.prepare_cached(
        &[
            "SELECT ",
            COLUMNS,
            " FROM mcp_tasks WHERE id = ?1 AND grant_id = ?2 AND expires_at > ?3",
        ]
        .concat(),
    )?;
    Ok(stmt
        .query_row(params![id, grant_id, now], read)
        .optional()?)
}

/// The task already waiting on this exact approval, so a call sent twice is one task.
pub fn waiting_for_key(
    conn: &Connection,
    grant_id: &str,
    approval_key: &str,
    now: i64,
) -> Result<Option<Task>> {
    let mut stmt = conn.prepare_cached(
        &[
            "SELECT ",
            COLUMNS,
            " FROM mcp_tasks WHERE grant_id = ?1 AND approval_key = ?2 AND state = ?3 \
         AND expires_at > ?4 ORDER BY created_at DESC, rowid DESC LIMIT 1",
        ]
        .concat(),
    )?;
    Ok(stmt
        .query_row(
            params![grant_id, approval_key, State::Waiting.as_str(), now],
            read,
        )
        .optional()?)
}

/// Keeps a task at least until `expires_at`.
pub fn keep_until(conn: &Connection, id: &str, expires_at: i64, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE mcp_tasks SET expires_at = MAX(expires_at, ?2), updated_at = ?3 WHERE id = ?1",
        params![id, expires_at, now],
    )?;
    Ok(())
}

/// Moves a waiting task to running. False when it was not waiting.
pub fn start(conn: &Connection, id: &str, runner: &str, now: i64) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE mcp_tasks SET state = 'running', runner = ?2, updated_at = ?3
         WHERE id = ?1 AND state = 'waiting'",
        params![id, runner, now],
    )?;
    Ok(changed > 0)
}

/// Ends a waiting or running task with its outcome and drops the call. False when it was over.
pub fn finish(
    conn: &Connection,
    id: &str,
    outcome: &str,
    now: i64,
    expires_at: i64,
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE mcp_tasks SET state = 'done', outcome = ?2, call = NULL, stored = NULL,
                updated_at = ?3, expires_at = MAX(expires_at, ?4)
         WHERE id = ?1 AND state IN ('waiting', 'running')",
        params![id, outcome, now, expires_at],
    )?;
    Ok(changed > 0)
}

/// Cancels this grant's waiting tasks on one approval, when its card is taken back.
pub fn cancel_for_key(
    conn: &Connection,
    grant_id: &str,
    approval_key: &str,
    now: i64,
) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE mcp_tasks SET state = 'cancelled', call = NULL, stored = NULL, updated_at = ?3
         WHERE grant_id = ?1 AND approval_key = ?2 AND state = 'waiting'",
        params![grant_id, approval_key, now],
    )?)
}

/// Cancels a waiting task and drops the call. A running one cannot be stopped: false.
pub fn cancel(conn: &Connection, id: &str, now: i64) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE mcp_tasks SET state = 'cancelled', call = NULL, stored = NULL, updated_at = ?2
         WHERE id = ?1 AND state = 'waiting'",
        params![id, now],
    )?;
    Ok(changed > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn new<'a>(id: &'a str, grant: &'a str) -> NewTask<'a> {
        NewTask {
            id,
            grant_id: grant,
            approval_key: "key",
            call: "{}",
            stored: None,
            tool: "vault_delete",
            args_sha256: "abc",
        }
    }

    #[test]
    fn a_task_belongs_to_its_grant_and_ends_once() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let task = insert(c, &new("task_1", "g1"), 100, 200)?;
            assert_eq!(task.state, State::Waiting);
            assert!(get(c, "g2", "task_1", 100)?.is_none(), "another grant");
            assert!(get(c, "g1", "task_1", 200)?.is_none(), "expired");
            assert!(waiting_for_key(c, "g1", "key", 100)?.is_some());

            assert!(start(c, "task_1", "boot", 101)?);
            assert!(!start(c, "task_1", "boot", 101)?, "only one start");
            assert!(!cancel(c, "task_1", 102)?, "a running task goes on");
            assert!(waiting_for_key(c, "g1", "key", 102)?.is_none());

            assert!(finish(c, "task_1", r#"{"result":{}}"#, 190, 500)?);
            assert!(!finish(c, "task_1", r#"{"error":{}}"#, 191, 500)?);
            let done = get(c, "g1", "task_1", 300)?.expect("kept past its first expiry");
            assert_eq!(done.state, State::Done);
            assert_eq!(done.call, None);
            assert_eq!(done.outcome.as_deref(), Some(r#"{"result":{}}"#));

            insert(c, &new("task_2", "g1"), 100, 200)?;
            assert!(cancel(c, "task_2", 101)?);
            assert!(!start(c, "task_2", "boot", 102)?);
            assert!(!finish(c, "task_2", "{}", 102, 500)?);
            Ok(())
        })
        .unwrap();
    }
}
