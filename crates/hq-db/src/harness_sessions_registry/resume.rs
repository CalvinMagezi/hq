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
