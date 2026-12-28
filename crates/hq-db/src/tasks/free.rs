//! The owner takes a task back from whoever holds it, without waiting for the claim to go quiet.

use anyhow::Result;
use rusqlite::Connection;

use super::{END_SUPERSEDED, add_comment, end_lease, in_write_tx, list_work_sessions};

/// More live leases than one task ever has.
const LIVE_SCAN: usize = 200;

/// Ends every live claim on a task. Its token stops working, and anyone may claim the task
/// again, the agent that held it included. A lease from outside ends at its last sign of life, so
/// a silent stretch is never counted as work. Returns how many claims it ended.
pub fn free_task(conn: &Connection, task_id: &str, by: &str) -> Result<usize> {
    in_write_tx(conn, |conn| {
        let live: Vec<_> = list_work_sessions(conn, task_id, LIVE_SCAN)?
            .into_iter()
            .filter(|lease| lease.ended_at.is_none())
            .collect();
        for lease in &live {
            let ended_at = match lease.harness_session_id {
                Some(_) => "datetime('now')",
                None => "last_heartbeat_at",
            };
            end_lease(conn, &lease.id, ended_at, END_SUPERSEDED)?;
            add_comment(
                conn,
                task_id,
                by,
                &format!("The owner freed this task from {}.", lease.actor),
                None,
            )?;
        }
        Ok(live.len())
    })
}
