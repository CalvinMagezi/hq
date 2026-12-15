//! Getting Drive back for a helper that was stopped and resumed.

use super::*;

/// Turns Drive back on for a running session that lost it only because it ended while HQ drove
/// it. `set_status` records [`SESSION_ENDED`] when it switches a driven session off, and nothing
/// else writes that reason: a switch the owner or a guard turned off carries no such reason, so
/// it stays off. Without this a stopped and resumed helper (a sandbox grant restart, a host
/// restart, a hand resume) kept working with nobody listening, and its finished turn became a
/// passive note instead of a turn of HQ's own. A goal that no longer passes the gate keeps it
/// off, with the gap as the reason, so the check does not repeat every sweep. True when Drive
/// came back on.
pub fn restore_drive_lost_to_exit(conn: &Connection, id: &str) -> Result<bool> {
    let Some(row) = get(conn, id)? else {
        return Ok(false);
    };
    if row.status != STATUS_RUNNING
        || row.drive
        || row.owner_thread.is_none()
        || row.drive_off_reason.as_deref() != Some(SESSION_ENDED)
    {
        return Ok(false);
    }
    let gaps = goal_gaps(&row);
    if !gaps.is_empty() {
        conn.execute(
            "UPDATE harness_sessions SET drive_off_reason = ?2 WHERE id = ?1",
            params![id, gaps.join("; ")],
        )?;
        changed(id);
        return Ok(false);
    }
    set_drive(conn, id, true)?;
    record_event(
        conn,
        id,
        EVENT_DRIVE_ON,
        ACTOR_HQ,
        Some("the session is running again, so HQ drives it again"),
    )?;
    Ok(true)
}

/// Heals running sessions that came back without their Drive (a row relaunched before
/// [`relaunch`] restored it, or any other route that marked one running). One pass per
/// supervisor sweep. Returns the sessions whose Drive came back.
pub fn restore_lost_drives(conn: &Connection) -> Result<Vec<String>> {
    let ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT id FROM harness_sessions
             WHERE status = 'running' AND drive = 0 AND owner_thread IS NOT NULL
               AND drive_off_reason = ?1",
        )?;
        stmt.query_map(params![SESSION_ENDED], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut back = Vec::new();
    for id in ids {
        if restore_drive_lost_to_exit(conn, &id)? {
            back.push(id);
        }
    }
    Ok(back)
}

/// The words a guard writes when it switches Drive off because the session's task is no longer in
/// progress (`session_driver::driver_guard`). Kept here so the writer and this reader agree.
pub const TASK_STOPPED_LIKE: &str = "Task % no longer in progress.";

/// Turns Drive back on for a running session whose guard stopped it only because its task had left
/// `in_progress` (blocked, in review) and has since come back: someone sent the session more work,
/// or a restart moved the task on. Drive stays off for a task that is complete, a session the owner
/// switched off, and every limit the driver enforces (budgets, no progress), none of which write
/// this reason. True when Drive came back on.
pub fn restore_drive_after_task_resumed(conn: &Connection, id: &str) -> Result<bool> {
    let Some(row) = get(conn, id)? else {
        return Ok(false);
    };
    let task_back = row
        .mission_id
        .as_deref()
        .map(|t| crate::tasks::get_task(conn, t))
        .transpose()?
        .flatten()
        .is_some_and(|t| t.status == crate::tasks::STATUS_IN_PROGRESS);
    if row.status != STATUS_RUNNING
        || row.drive
        || row.owner_thread.is_none()
        || !task_back
        || !goal_gaps(&row).is_empty()
    {
        return Ok(false);
    }
    // Only a stop by the guard, and only the one that names the task: see TASK_STOPPED_LIKE.
    let by_guard: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM harness_sessions WHERE id = ?1 AND drive_off_reason LIKE ?2)
            AND COALESCE((SELECT actor FROM harness_session_events
                          WHERE session_id = ?1 AND kind = ?3 ORDER BY id DESC LIMIT 1), '') = ?4",
        params![id, TASK_STOPPED_LIKE, EVENT_DRIVE_OFF, ACTOR_GUARD],
        |r| r.get(0),
    )?;
    if !by_guard {
        return Ok(false);
    }
    set_drive(conn, id, true)?;
    record_event(
        conn,
        id,
        EVENT_DRIVE_ON,
        ACTOR_HQ,
        Some("its task is in progress again, so HQ drives it again"),
    )?;
    Ok(true)
}

/// Heals running sessions whose Drive a guard switched off for their task's state and whose task
/// has since come back to in progress. One pass per supervisor sweep.
pub fn restore_drives_after_task_resumed(conn: &Connection) -> Result<Vec<String>> {
    let ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT id FROM harness_sessions
             WHERE status = 'running' AND drive = 0 AND owner_thread IS NOT NULL
               AND drive_off_reason LIKE ?1",
        )?;
        stmt.query_map(params![TASK_STOPPED_LIKE], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut back = Vec::new();
    for id in ids {
        if restore_drive_after_task_resumed(conn, &id)? {
            back.push(id);
        }
    }
    Ok(back)
}
