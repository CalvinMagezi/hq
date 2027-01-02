//! Work streams (`docs/WORK_STREAMS.md`): a job the owner gave while the main chat was still
//! replying, answered in a chat of its own beside it. The row says where it came from and how far
//! it got. Its state is also written on the owner's message that started it (`meta.stream`), so
//! every app draws the same card from the chat it already loads.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::chat::STREAM_THREAD_TYPE;

/// A reply is running there, or a helper it started still is.
pub const RUNNING: &str = "running";
/// It left a request for the owner's OK.
pub const WAITING: &str = "waiting";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const STOPPED: &str = "stopped";

/// The message meta key, on the owner's message and on the answer that comes back.
pub const META_KEY: &str = "stream";

/// The most that run beside the main chat at once. HQ can be a phone: each one is a model call, its
/// tools and its memory, and more than a few answers at once are hard to follow anyway.
pub const MAX_RUNNING: i64 = 3;

/// How many of those places HQ may take when it splits work itself. One stays free, so the owner
/// can still give HQ the next job while it runs.
pub const MAX_SPLIT: i64 = 2;

/// Set in the mark of a job HQ started itself. Its mark sits on a line HQ wrote, not on the
/// owner's message, and the apps draw the job card there.
pub const STARTED_KEY: &str = "started";

/// The message meta key that ties together the jobs one split started.
pub const SPLIT_KEY: &str = "split";

/// One stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub thread_id: String,
    pub home_thread: String,
    pub fork_message_id: String,
    pub title: String,
    pub status: String,
    /// RFC 3339.
    pub created_at: String,
}

impl Stream {
    /// Whether the home chat still waits for its answer.
    pub fn open(&self) -> bool {
        matches!(self.status.as_str(), RUNNING | WAITING)
    }
}

/// The mark written on a message about a stream.
pub fn mark(thread_id: &str, title: &str, status: &str) -> Value {
    json!({ "thread_id": thread_id, "title": title, "status": status })
}

/// The mark on the line that starts a job HQ split off.
pub fn started_mark(thread_id: &str, title: &str) -> Value {
    let mut mark = mark(thread_id, title, RUNNING);
    mark[STARTED_KEY] = Value::Bool(true);
    mark
}

/// What one split leaves on each of its jobs: `then` is what to do with the results once every job
/// has ended, `taint` the outside source the splitting turn had read.
pub fn split_note(group: &str, then: Option<&str>, taint: Option<&str>) -> Value {
    json!({ "group": group, "then": then, "taint": taint })
}

/// A split whose jobs have all ended, with something still to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    pub then: String,
    pub taint: Option<String>,
    /// Title and state of each job, in the order they were started.
    pub parts: Vec<(String, String)>,
}

/// How many jobs HQ split off itself are at work.
pub fn split_running_count(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM work_streams w JOIN chat_messages m ON m.message_id = w.fork_message_id
          WHERE w.status = ?1 AND json_valid(m.meta) AND json_extract(m.meta, '$.split.group') IS NOT NULL",
        [RUNNING],
        |r| r.get(0),
    )?)
}

/// Called after `stream` ended: when it was the last job of a split that has something left to do,
/// says what, and marks the split so it is said once. None while a job of the split is unfinished,
/// and when no job of it finished.
pub fn join_split(conn: &Connection, stream: &Stream) -> Result<Option<Joined>> {
    let split: Option<(Option<String>, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT json_extract(meta, '$.split.group'), json_extract(meta, '$.split.then'),
                    json_extract(meta, '$.split.taint')
               FROM chat_messages WHERE message_id = ?1 AND json_valid(meta)",
            [&stream.fork_message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((Some(group), Some(then), taint)) = split else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT w.title, w.status, json_extract(m.meta, '$.split.joined')
           FROM work_streams w JOIN chat_messages m ON m.message_id = w.fork_message_id
          WHERE w.home_thread = ?1 AND json_valid(m.meta)
            AND json_extract(m.meta, '$.split.group') = ?2
          ORDER BY w.rowid",
    )?;
    let rows = stmt
        .query_map(params![stream.home_thread, group], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<bool>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let open = rows
        .iter()
        .any(|r| matches!(r.1.as_str(), RUNNING | WAITING));
    let done = rows.iter().any(|r| r.1 == DONE);
    if open || !done || rows.iter().any(|r| r.2 == Some(true)) {
        return Ok(None);
    }
    conn.execute(
        "UPDATE chat_messages SET meta = json_set(meta, '$.split.joined', json('true'))
          WHERE thread_id = ?1 AND json_valid(meta) AND json_extract(meta, '$.split.group') = ?2",
        params![stream.home_thread, group],
    )?;
    Ok(Some(Joined {
        then,
        taint,
        parts: rows.into_iter().map(|r| (r.0, r.1)).collect(),
    }))
}

/// Makes the chat a stream runs in. It becomes a stream with [`add`], once the message that
/// started it is saved.
pub fn create_chat(conn: &Connection, title: &str) -> Result<String> {
    Ok(crate::chat::create_thread(conn, title, "user", STREAM_THREAD_TYPE)?.thread_id)
}

/// Records a running stream.
pub fn add(
    conn: &Connection,
    thread_id: &str,
    home_thread: &str,
    fork_message_id: &str,
    title: &str,
    now: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO work_streams (thread_id, home_thread, fork_message_id, title, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![thread_id, home_thread, fork_message_id, title, RUNNING, now],
    )?;
    Ok(())
}

const COLUMNS: &str = "thread_id, home_thread, fork_message_id, title, status, created_at";

fn from_row(row: &Row) -> rusqlite::Result<Stream> {
    Ok(Stream {
        thread_id: row.get(0)?,
        home_thread: row.get(1)?,
        fork_message_id: row.get(2)?,
        title: row.get(3)?,
        status: row.get(4)?,
        created_at: row.get(5)?,
    })
}

/// The stream whose chat is `thread_id`, if it is one.
pub fn of(conn: &Connection, thread_id: &str) -> Result<Option<Stream>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM work_streams WHERE thread_id = ?1"),
            [thread_id],
            from_row,
        )
        .optional()?)
}

/// The chat `thread_id` reports to: the main chat for a stream, itself for every other chat. What
/// outlives a job (a reminder, a routine) belongs there.
pub fn home_of(conn: &Connection, thread_id: &str) -> Result<String> {
    Ok(of(conn, thread_id)?.map_or_else(|| thread_id.to_string(), |s| s.home_thread))
}

/// How many streams are at work.
pub fn running_count(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM work_streams WHERE status = ?1",
        [RUNNING],
        |r| r.get(0),
    )?)
}

/// Whether a helper HQ drives from this chat has yet to say it is done: there is more to hear from
/// it, even while it sits at its prompt between two instructions.
pub fn helper_driven(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM harness_sessions
          WHERE owner_thread = ?1 AND status = 'running' AND drive = 1 AND origin <> 'desktop'
            AND done_reported_at IS NULL AND keep_open = 0)",
        [thread_id],
        |r| r.get(0),
    )?)
}

/// The job of `home` that more work on one of these tasks goes back to: the goal's own job, else
/// the newest one that holds a helper for the task or for another step of the same goal.
pub fn job_for_tasks(conn: &Connection, home: &str, task_ids: &[&str]) -> Result<Option<Stream>> {
    for task in task_ids {
        // A goal's own job first, then the job whose helpers are on the task or its goal.
        let thread: Option<String> = conn
            .query_row(
                "SELECT thread_id FROM (
                   SELECT w.thread_id, 0 AS rank, w.rowid AS made FROM work_streams w
                     JOIN goals g ON g.thread_id = w.thread_id
                     JOIN goal_tasks t ON t.goal_id = g.id
                    WHERE w.home_thread = ?1 AND t.task_id = ?2
                   UNION ALL
                   SELECT w.thread_id, 1, w.rowid FROM work_streams w
                     JOIN harness_sessions s ON s.owner_thread = w.thread_id
                    WHERE w.home_thread = ?1
                      AND (s.mission_id = ?2 OR s.mission_id IN (
                            SELECT other.task_id FROM goal_tasks mine
                              JOIN goal_tasks other ON other.goal_id = mine.goal_id
                             WHERE mine.task_id = ?2)))
                  ORDER BY rank, made DESC LIMIT 1",
                params![home, task],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(thread) = thread {
            return of(conn, &thread);
        }
    }
    Ok(None)
}

/// The streams whose answer the home chat still waits for, oldest first.
pub fn unfinished(conn: &Connection) -> Result<Vec<Stream>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM work_streams WHERE status IN (?1, ?2) ORDER BY created_at, rowid"
    ))?;
    let rows = stmt.query_map([RUNNING, WAITING], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Moves an unfinished stream to `status`. False when it was already over, so two callers cannot
/// both report its end.
pub fn settle(conn: &Connection, stream: &Stream, status: &str, now: &str) -> Result<bool> {
    let ended = (!matches!(status, RUNNING | WAITING)).then_some(now);
    let moved = conn.execute(
        "UPDATE work_streams SET status = ?2, ended_at = ?3
          WHERE thread_id = ?1 AND status IN (?4, ?5)",
        params![stream.thread_id, status, ended, RUNNING, WAITING],
    )? > 0;
    if moved {
        remark(conn, stream, status)?;
    }
    Ok(moved)
}

/// Puts a stream back to work: the owner added to it. False when it was running already.
pub fn reopen(conn: &Connection, stream: &Stream) -> Result<bool> {
    let moved = conn.execute(
        "UPDATE work_streams SET status = ?2, ended_at = NULL
          WHERE thread_id = ?1 AND status <> ?2",
        params![stream.thread_id, RUNNING],
    )? > 0;
    if moved {
        remark(conn, stream, RUNNING)?;
    }
    Ok(moved)
}

/// Writes the state on the message that started the stream.
fn remark(conn: &Connection, stream: &Stream, status: &str) -> Result<()> {
    conn.execute(
        "UPDATE chat_messages SET meta = json_set(meta, '$.stream.status', ?2)
          WHERE message_id = ?1 AND json_valid(meta)",
        params![stream.fork_message_id, status],
    )?;
    Ok(())
}

/// Whether nothing was written in the stream since `before` (RFC 3339).
pub fn quiet_since(conn: &Connection, thread_id: &str, before: &str) -> Result<bool> {
    crate::topics::dispatch::quiet_since(conn, thread_id, before)
}

#[cfg(test)]
mod tests;
