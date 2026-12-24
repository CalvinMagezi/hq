//! The look a watching chat owes a session: a wake left on its row, or a check-in that came due.

use super::*;

/// Mark that the owning thread owes the session a look, replacing an older
/// reason still pending. False for a session no thread watches.
pub fn set_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = ?1 WHERE id = ?2 AND owner_thread IS NOT NULL",
        params![reason, id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(n == 1)
}

/// Give back a wake that was taken and could not be used yet, for the next pass. Nothing about the
/// session changed, so no watcher is told: telling them would start that pass at once, and a wake
/// nobody can use would go round without end. A newer wake set meanwhile is kept.
pub fn hand_back_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = ?1
         WHERE id = ?2 AND owner_thread IS NOT NULL AND pm_wake IS NULL",
        params![reason, id],
    )?;
    Ok(n == 1)
}

/// Take a pending wake, returning whether this caller won it. The reason is
/// part of the test, so a newer wake set meanwhile is not swallowed.
pub fn claim_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = NULL, last_driven_at = datetime('now')
         WHERE id = ?1 AND pm_wake = ?2",
        params![id, reason],
    )?;
    Ok(n == 1)
}

/// A check-in only makes sense while the supervisor still reaches the host; a
/// laptop asleep overnight would otherwise get a useless turn every interval.
const CHECKIN_SEEN_WITHIN: &str = "-5 minutes";

/// Take a due check-in on a driven session with no wake pending.
pub fn claim_checkin(conn: &Connection, id: &str, every_minutes: u64) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET last_driven_at = datetime('now')
         WHERE id = ?1 AND drive = 1 AND pm_wake IS NULL AND status = 'running'
           AND origin <> 'desktop'
           AND last_seen_at >= datetime('now', ?3)
           AND (last_driven_at IS NULL OR last_driven_at <= datetime('now', ?2))",
        params![id, format!("-{every_minutes} minutes"), CHECKIN_SEEN_WITHIN],
    )?;
    Ok(n == 1)
}

/// Watched sessions the web driver owes a look: a pending wake, or a driven
/// running session whose check-in is due.
pub fn list_due_for_driver(
    conn: &Connection,
    every_minutes: u64,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE owner_thread IS NOT NULL AND origin <> 'desktop'
           AND (pm_wake IS NOT NULL OR (drive = 1 AND status = 'running'
           AND parent_session_id IS NULL
           AND last_seen_at >= datetime('now', ?2)
           AND (last_driven_at IS NULL OR last_driven_at <= datetime('now', ?1))))
         ORDER BY created_at"
    ))?;
    let rows = stmt
        .query_map(
            params![format!("-{every_minutes} minutes"), CHECKIN_SEEN_WITHIN],
            row_to_session,
        )?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}
