//! The work board: who holds which task right now, and which work was left half done and is
//! waiting for someone to pick it up. One read over leases, task state and the latest
//! checkpoint, so an agent (or the owner) sees what every other agent is doing without
//! reading tasks one by one. Read only: it writes nothing but the lease expiry every read of
//! a lease already does.

use super::*;

/// Rows one section returns when the call names no limit, and the most it may ask for.
pub const BOARD_DEFAULT_LIMIT: usize = 25;
pub const BOARD_MAX_LIMIT: usize = 100;
/// How far back an ended lease still counts as work left to pick up, and the longest a call may ask.
pub const BOARD_DEFAULT_SINCE_HOURS: i64 = 72;
pub const BOARD_MAX_SINCE_HOURS: i64 = 24 * 30;
/// Holders shown per row, newest first, so a hand-over reads as two names, not a lease dump.
const RECENT_HOLDERS: usize = 4;

/// Statuses where unfinished work can wait for someone: not `to_do` (never started) and not
/// `complete`.
const WAITING_STATUSES: [&str; 3] = [STATUS_IN_PROGRESS, STATUS_BLOCKED, STATUS_READY_FOR_REVIEW];

#[derive(Debug, Clone, Copy)]
pub struct BoardQuery<'a> {
    /// Only tasks this actor holds, or last held.
    pub actor: Option<&'a str>,
    pub since_hours: i64,
    pub limit: usize,
    /// The lease time of the caller's configuration, so a silent lease is not shown as held.
    pub ttl_secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoardRow {
    pub task: Task,
    /// The live lease, when someone holds the task.
    pub holder: Option<WorkSession>,
    /// Seconds since the holder last showed a sign of life.
    pub quiet_secs: Option<i64>,
    /// Newest first, the live lease included. Two names here is a hand-over.
    pub recent_holders: Vec<WorkSession>,
    /// What the last session said about where the work stands.
    pub checkpoint: Option<TaskCheckpoint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    /// Tasks someone holds right now, most recently seen first.
    pub holding: Vec<BoardRow>,
    /// Open work nobody holds whose last lease ended inside the window, newest first.
    pub waiting: Vec<BoardRow>,
}

fn seconds_since(conn: &Connection, stamp: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT MAX(0, CAST(strftime('%s','now') AS INTEGER) - CAST(strftime('%s', ?1) AS INTEGER))",
        params![stamp],
        |r| r.get(0),
    )?)
}

fn row_for(conn: &Connection, task_id: &str, live: bool) -> Result<Option<BoardRow>> {
    let Some(task) = get_task(conn, task_id)? else {
        return Ok(None);
    };
    let recent_holders = list_work_sessions(conn, task_id, RECENT_HOLDERS)?;
    let holder = if live {
        recent_holders
            .iter()
            .find(|w| w.ended_at.is_none())
            .cloned()
    } else {
        None
    };
    let quiet_secs = match &holder {
        Some(h) => Some(seconds_since(conn, &h.last_heartbeat_at)?),
        None => None,
    };
    Ok(Some(BoardRow {
        task,
        holder,
        quiet_secs,
        recent_holders,
        checkpoint: latest_checkpoint(conn, task_id)?,
    }))
}

/// The board as of now. A launched helper's task is on it like any other, held under its
/// session. Parked and proposed tasks never are: they are not work anyone may pick up.
pub fn work_board(conn: &Connection, q: &BoardQuery) -> Result<Board> {
    expire_stale_leases(conn, q.ttl_secs)?;
    let limit = q.limit.clamp(1, BOARD_MAX_LIMIT) as i64;
    let since = q.since_hours.clamp(1, BOARD_MAX_SINCE_HOURS);

    let mut stmt = conn.prepare(
        "SELECT w.task_id FROM task_work_sessions w JOIN tasks t ON t.id = w.task_id \
         WHERE w.ended_at IS NULL AND t.archived_at IS NULL AND (?1 IS NULL OR w.actor = ?1) \
         GROUP BY w.task_id ORDER BY MAX(w.last_heartbeat_at) DESC, w.task_id LIMIT ?2",
    )?;
    let held: Vec<String> = stmt
        .query_map(params![q.actor, limit], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;

    let mut stmt = conn.prepare(
        "SELECT w.task_id FROM task_work_sessions w JOIN tasks t ON t.id = w.task_id \
         WHERE w.ended_at IS NOT NULL AND w.ended_at >= datetime('now', ?1) \
           AND t.status IN (?2, ?3, ?4) AND t.archived_at IS NULL AND t.hold IS NULL \
           AND (?5 IS NULL OR w.actor = ?5) \
           AND NOT EXISTS (SELECT 1 FROM task_work_sessions l \
                           WHERE l.task_id = w.task_id AND l.ended_at IS NULL) \
         GROUP BY w.task_id ORDER BY MAX(w.ended_at) DESC, w.task_id LIMIT ?6",
    )?;
    let waiting: Vec<String> = stmt
        .query_map(
            params![
                format!("-{since} hours"),
                WAITING_STATUSES[0],
                WAITING_STATUSES[1],
                WAITING_STATUSES[2],
                q.actor,
                limit
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;

    let rows = |ids: Vec<String>, live: bool| -> Result<Vec<BoardRow>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.extend(row_for(conn, &id, live)?);
        }
        Ok(out)
    };
    Ok(Board {
        holding: rows(held, true)?,
        waiting: rows(waiting, false)?,
    })
}
