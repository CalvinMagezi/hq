//! Builders that ended with committed work nobody took forward. The wake that would have carried
//! such a builder into review and publish is gone (a chat turn stopped the helper first, a restart
//! ate it, the computer was out of reach), but what is left is durable: a closed session on an
//! `hq/*` branch with a commit it made. This is the query for finding them again.

use super::{HarnessSessionRow, STATUS_EXITED, STATUS_STOPPED, row_to_session};
use anyhow::Result;
use rusqlite::{Connection, params};

/// Builders closed at least `grace_secs` ago and at most `window_hours` ago that did a task's own
/// work on an `hq/*` branch and recorded a commit, are not already waiting on a wake, and are the
/// newest builder on their branch (a later one, a fix round or a retry, supersedes them). The
/// caller still checks the events and the repository: this only narrows the list.
pub fn closed_builders(
    conn: &Connection,
    grace_secs: u64,
    window_hours: u64,
    limit: usize,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {cols} FROM harness_sessions
         WHERE id IN (
           SELECT s.id FROM harness_sessions s
           JOIN session_checkouts c ON c.session_id = s.id
           WHERE s.status IN (?1, ?2)
             AND s.owner_thread IS NOT NULL AND s.mission_id IS NOT NULL
             AND s.parent_session_id IS NULL
             AND s.origin <> 'desktop' AND s.pm_wake IS NULL
             AND s.purpose NOT IN ('review', 'monitor', 'research')
             AND s.updated_at <= datetime('now', ?3)
             AND s.updated_at >= datetime('now', ?4)
             AND c.branch LIKE 'hq/%' AND COALESCE(c.last_head, '') <> ''
             AND NOT EXISTS (
               SELECT 1 FROM harness_sessions n
               JOIN session_checkouts nc ON nc.session_id = n.id
               WHERE nc.branch = c.branch AND n.id <> s.id AND n.created_at > s.created_at
                 AND n.purpose NOT IN ('review', 'monitor', 'research'))
         )
         ORDER BY updated_at LIMIT ?5",
        cols = super::COLS
    ))?;
    let rows = stmt
        .query_map(
            params![
                STATUS_STOPPED,
                STATUS_EXITED,
                format!("-{grace_secs} seconds"),
                format!("-{window_hours} hours"),
                limit as i64
            ],
            row_to_session,
        )?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Helpers HQ itself closed (`driver_close_clean` or `settle_auto_close`) in the last
/// `window_minutes` that no chain wake has covered. A helper HQ stops after it finishes never
/// reaches the wake that would ask "what next", because a stopped row is not a clean close to the
/// chain; this finds them so the chain can follow the close. Builders on an `hq/*` branch with a
/// commit are left to the pipeline's own sweep (`closed_builders`), and a session with a pending
/// wake is still on its way through the driver.
pub fn closed_by_hq(
    conn: &Connection,
    window_minutes: u64,
    limit: usize,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {cols} FROM harness_sessions
         WHERE id IN (
           SELECT s.id FROM harness_sessions s
           WHERE s.status = ?1
             AND s.owner_thread IS NOT NULL AND s.pm_wake IS NULL
             AND s.parent_session_id IS NULL AND s.origin <> 'desktop'
             AND s.purpose NOT IN ('review', 'monitor', 'research')
             AND s.updated_at >= datetime('now', ?2)
             AND EXISTS (
               SELECT 1 FROM harness_session_events e
               WHERE e.session_id = s.id AND e.kind = 'stopped' AND e.detail IN (?3, ?4))
             AND NOT EXISTS (
               SELECT 1 FROM harness_session_events w
               WHERE w.session_id = s.id AND w.kind = 'chain_wake')
             AND NOT EXISTS (
               SELECT 1 FROM session_checkouts c
               WHERE c.session_id = s.id AND c.branch LIKE 'hq/%' AND COALESCE(c.last_head, '') <> '')
         )
         ORDER BY updated_at LIMIT ?5",
        cols = super::COLS
    ))?;
    let rows = stmt
        .query_map(
            params![
                STATUS_STOPPED,
                format!("-{window_minutes} minutes"),
                super::STOP_DRIVER_CLOSE,
                super::STOP_SETTLE_AUTO_CLOSE,
                limit as i64
            ],
            row_to_session,
        )?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}
