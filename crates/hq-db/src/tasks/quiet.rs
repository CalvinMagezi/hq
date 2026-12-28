//! The quiet time a claim may ask for. A long build or a long read says nothing to HQ, and the
//! agent doing it should not lose its task for that.

use anyhow::Result;
use rusqlite::{Connection, params};

use super::{WorkSession, lease_by_id};

/// The longest silence a claim can ask for.
pub const MAX_QUIET_MINUTES: i64 = 240;

/// Sets how long lease `id` may be silent, in minutes, up to [`MAX_QUIET_MINUTES`]. Only a longer
/// time than the usual lease time has any effect.
pub fn set_quiet(conn: &Connection, id: &str, minutes: i64) -> Result<WorkSession> {
    conn.execute(
        "UPDATE task_work_sessions SET quiet_secs = ?2 WHERE id = ?1 AND ended_at IS NULL",
        params![id, minutes.clamp(1, MAX_QUIET_MINUTES) * 60],
    )?;
    lease_by_id(conn, id)?.ok_or_else(|| anyhow::anyhow!("lease vanished while setting quiet time"))
}
