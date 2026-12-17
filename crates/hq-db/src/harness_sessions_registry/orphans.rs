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
