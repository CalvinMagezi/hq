//! Database operations for per-tool usage telemetry.
//!
//! One row per tool invocation records the tool, caller, origin, outcome, a fixed error class,
//! duration, result size and a fixed tag for what the call did. It never stores arguments or
//! message text. The weekly failure digest
//! (`crate::tool_failures`) still reads the legacy `error_msg` column; the audit (`crate::tool_usage_audit`)
//! reads counts only.

use anyhow::Result;
use rusqlite::{Connection, params};

/// The owner's native chat session (typed turn, relay message or CLI chat).
pub const ORIGIN_NATIVE_CHAT: &str = "native_chat";
/// A session turn started by the session driver or a follow-up wake.
pub const ORIGIN_DRIVER_WAKE: &str = "driver_wake";
/// A call through the MCP gateway (outside agents, helpers, connectors).
pub const ORIGIN_MCP: &str = "mcp";
/// A routine's scheduled turn.
pub const ORIGIN_ROUTINE: &str = "routine";
/// Rows from older builds, which carried no origin.
pub const ORIGIN_UNKNOWN: &str = "unknown";

/// One tool call to record. Times are Unix seconds.
#[derive(Debug, Clone, Copy)]
pub struct ToolCallRecord<'a> {
    pub tool_name: &'a str,
    pub agent_name: &'a str,
    pub session_id: &'a str,
    pub origin: &'a str,
    pub success: bool,
    pub error_class: Option<&'a str>,
    pub duration_ms: i64,
    pub result_bytes: i64,
    /// Legacy failure detail kept for the weekly failure digest; never printed by `hq audit`.
    pub error_msg: Option<&'a str>,
    /// A fixed tag for what the call did (`hq_tools::capabilities::operation`), never an argument.
    pub operation: Option<&'a str>,
    pub at: i64,
}

/// A fixed, short failure class: never an argument, path or message text.
pub fn classify_error(message: &str) -> &'static str {
    let lower = message.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    if has(&["timeout", "timed out", "deadline"]) {
        "timeout"
    } else if has(&["cancel", "abort", "interrupted"]) {
        "cancelled"
    } else if has(&[
        "denied",
        "refused",
        "forbidden",
        "not allowed",
        "permission",
        "unauthorized",
    ]) {
        "denied"
    } else if has(&["not found", "unknown tool", "no such"]) {
        "not_found"
    } else if has(&["invalid", "missing", "required", "expected", "malformed"]) {
        "invalid_arguments"
    } else if has(&["busy", "locked", "conflict"]) {
        "busy"
    } else if has(&[
        "unavailable",
        "connection",
        "network",
        "dns",
        "failed to fetch",
    ]) {
        "unavailable"
    } else {
        "error"
    }
}

/// [`classify_error`] for a tool's error. A refusal (`hq_core::refusal`, or completion that waits
/// for verification) is "refused": the tool did its job, so it does not count as failing.
pub fn classify_failure(error: &anyhow::Error) -> &'static str {
    if error.is::<hq_core::refusal::Refused>() || error.is::<crate::tasks::NeedsVerification>() {
        "refused"
    } else {
        classify_error(&error.to_string())
    }
}

/// Record one tool call.
pub fn record_call(conn: &Connection, call: &ToolCallRecord<'_>) -> Result<()> {
    let error_class = if call.success {
        None
    } else {
        Some(
            call.error_class
                .map(str::to_string)
                .unwrap_or_else(|| classify_error(call.error_msg.unwrap_or_default()).to_string()),
        )
    };
    conn.execute(
        "INSERT INTO tool_usage
            (tool_name, agent_name, session_id, timestamp, success, error_msg,
             origin, error_class, duration_ms, result_bytes, operation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            call.tool_name,
            call.agent_name,
            call.session_id,
            call.at,
            call.success as i64,
            call.error_msg,
            call.origin,
            error_class,
            call.duration_ms.max(0),
            call.result_bytes.max(0),
            call.operation,
        ],
    )?;
    Ok(())
}

/// One call that failed, for working out what is in the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub tool_name: String,
    pub agent_name: String,
    /// `agent` for HQ's own chat, `mcp` for a caller outside it.
    pub origin: String,
    pub error_msg: String,
    pub error_class: String,
    pub at: i64,
}

/// The most failures read at once. A loop that fails for hours must not be read whole.
const MAX_FAILURES: i64 = 500;

/// Calls that failed at or after `since` (epoch seconds), newest first.
pub fn failures_since(conn: &Connection, since: i64) -> Result<Vec<Failure>> {
    let mut stmt = conn.prepare(
        "SELECT tool_name, COALESCE(agent_name, ''), COALESCE(origin, ''),
                COALESCE(error_msg, ''), COALESCE(error_class, 'error'), timestamp
           FROM tool_usage WHERE timestamp >= ?1 AND success = 0
          ORDER BY timestamp DESC, rowid DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![since, MAX_FAILURES], |r| {
        Ok(Failure {
            tool_name: r.get(0)?,
            agent_name: r.get(1)?,
            origin: r.get(2)?,
            error_msg: r.get(3)?,
            error_class: r.get(4)?,
            at: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// When each tool last worked, for the ones that did at or after `since`.
pub fn last_worked_since(
    conn: &Connection,
    since: i64,
) -> Result<std::collections::HashMap<String, i64>> {
    let mut stmt = conn.prepare(
        "SELECT tool_name, MAX(timestamp) FROM tool_usage
          WHERE timestamp >= ?1 AND success = 1 GROUP BY tool_name",
    )?;
    let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Legacy helper kept for callers that only have the old six fields. New code calls [`record_call`].
pub fn record_tool_call(
    conn: &Connection,
    tool_name: &str,
    agent_name: &str,
    session_id: &str,
    success: bool,
    error_msg: Option<&str>,
) -> Result<()> {
    record_call(
        conn,
        &ToolCallRecord {
            tool_name,
            agent_name,
            session_id,
            origin: ORIGIN_UNKNOWN,
            success,
            error_class: None,
            duration_ms: 0,
            result_bytes: 0,
            error_msg,
            operation: None,
            at: now_epoch(),
        },
    )
}

/// The fewest days of calls that clearing may leave: the weekly digests, the scorecard and
/// `hq audit` read this far back.
pub const MIN_KEEP_DAYS: i64 = 90;

/// Deletes calls older than `keep_days` days before `now` (never fewer than [`MIN_KEEP_DAYS`]) and
/// returns how many went. The first and last call of each tool, caller, outcome and operation are
/// kept however old, so "has this ever been used", "when first" and "when last" answer as before.
pub fn clear_old_calls(conn: &Connection, now: i64, keep_days: i64) -> Result<usize> {
    let cutoff = now - keep_days.max(MIN_KEEP_DAYS) * 86_400;
    Ok(conn.execute(
        "DELETE FROM tool_usage WHERE timestamp < ?1 AND rowid NOT IN (
           SELECT rid FROM (
             SELECT rowid AS rid,
               ROW_NUMBER() OVER (PARTITION BY tool_name, agent_name, success, operation
                                  ORDER BY timestamp, rowid) AS from_first,
               ROW_NUMBER() OVER (PARTITION BY tool_name, agent_name, success, operation
                                  ORDER BY timestamp DESC, rowid DESC) AS from_last
             FROM tool_usage)
           WHERE from_first = 1 OR from_last = 1)",
        params![cutoff],
    )?)
}

/// Current Unix time in seconds.
pub fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use tempfile::tempdir;

    fn temp_db() -> (tempfile::TempDir, Database) {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("_data").join("vault.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn clearing_keeps_recent_calls_and_the_first_and_last_of_each_old_one() -> Result<()> {
        let (_dir, db) = temp_db();
        let now = 1_800_000_000;
        let ago = |days: i64| now - days * 86_400;
        db.with_conn(|conn| {
            for (tool, days, success) in [
                ("tool-a", 400, true),
                ("tool-a", 300, true),
                ("tool-a", 200, true),
                ("tool-a", 250, false),
                ("tool-a", 10, false),
                ("tool-b", 300, true),
                ("tool-b", 100, true),
                ("tool-b", 1, true),
            ] {
                conn.execute(
                    "INSERT INTO tool_usage (tool_name, agent_name, session_id, timestamp, success)
                     VALUES (?1, 'hq', 's', ?2, ?3)",
                    params![tool, ago(days), success],
                )?;
            }
            // Asking for one day still leaves the floor's worth.
            assert_eq!(clear_old_calls(conn, now, 1)?, 2);
            let mut stmt = conn.prepare(
                "SELECT tool_name, (?1 - timestamp) / 86400 FROM tool_usage
                  ORDER BY tool_name, timestamp",
            )?;
            let left = stmt
                .query_map(params![now], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let left: Vec<(&str, i64)> = left.iter().map(|(t, d)| (t.as_str(), *d)).collect();
            // Gone: tool-a's middle success and tool-b's middle one. Its failures are both edges.
            assert_eq!(
                left,
                [
                    ("tool-a", 400),
                    ("tool-a", 250),
                    ("tool-a", 200),
                    ("tool-a", 10),
                    ("tool-b", 300),
                    ("tool-b", 1),
                ]
            );
            Ok(())
        })
    }

    #[test]
    fn records_successes_and_failures_with_the_new_fields() -> Result<()> {
        let (_dir, db) = temp_db();
        db.with_conn(|conn| {
            let now = now_epoch();
            record_call(
                conn,
                &ToolCallRecord {
                    tool_name: "tool-a",
                    agent_name: "agent-1",
                    session_id: "sess-1",
                    origin: ORIGIN_NATIVE_CHAT,
                    success: true,
                    error_class: None,
                    duration_ms: 12,
                    result_bytes: 345,
                    error_msg: None,
                    operation: None,
                    at: now,
                },
            )?;
            record_call(
                conn,
                &ToolCallRecord {
                    tool_name: "tool-a",
                    agent_name: "agent-2",
                    session_id: "sess-2",
                    origin: ORIGIN_MCP,
                    success: false,
                    error_class: None,
                    duration_ms: 40,
                    result_bytes: 7,
                    error_msg: Some("permission denied for /secret/path"),
                    operation: None,
                    at: now,
                },
            )?;
            let (total, failed, origins): (i64, i64, String) = conn.query_row(
                "SELECT COUNT(*), SUM(success = 0), group_concat(origin, ',')
                   FROM tool_usage WHERE tool_name = 'tool-a'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!((total, failed), (2, 1));
            assert!(
                origins.contains("mcp") && origins.contains("native_chat"),
                "{origins}"
            );
            let (class, ms, bytes): (Option<String>, i64, i64) = conn.query_row(
                "SELECT error_class, duration_ms, result_bytes FROM tool_usage
                  WHERE tool_name = 'tool-a' AND success = 0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(class.as_deref(), Some("denied"));
            assert_eq!((ms, bytes), (40, 7));
            Ok(())
        })
    }

    #[test]
    fn a_refusal_is_told_apart_from_a_failure() {
        use anyhow::Context;
        let refused = hq_core::refusal::Refused::error("WRK-1 is held by builder");
        assert_eq!(classify_failure(&refused), "refused");
        let wrapped = Err::<(), _>(refused).context("claim it first").unwrap_err();
        assert_eq!(classify_failure(&wrapped), "refused");
        assert_eq!(
            classify_failure(&anyhow::anyhow!("database is locked")),
            "busy"
        );
    }

    #[test]
    fn error_classes_are_fixed_names_not_messages() {
        assert_eq!(classify_error("request timed out"), "timeout");
        assert_eq!(classify_error("permission denied: /etc/shadow"), "denied");
        assert_eq!(classify_error("unknown tool: vault_read"), "not_found");
        assert_eq!(
            classify_error("missing required argument path"),
            "invalid_arguments"
        );
        assert_eq!(classify_error("database is locked"), "busy");
        assert_eq!(classify_error("connection reset by peer"), "unavailable");
        assert_eq!(classify_error("something odd"), "error");
    }

    #[test]
    fn clearing_keeps_one_old_call_of_every_operation() {
        let (_dir, db) = temp_db();
        db.with_conn(|c| {
            for (i, operation) in ["sheet", "sheet", "sheet", "slides"].iter().enumerate() {
                c.execute(
                    "INSERT INTO tool_usage
                        (tool_name, agent_name, session_id, timestamp, success, operation)
                     VALUES ('office_create', 'hq', 's', ?1, 1, ?2)",
                    params![i as i64, operation],
                )?;
            }
            assert_eq!(clear_old_calls(c, 10_000 * 86_400, MIN_KEEP_DAYS)?, 1);
            let slides: i64 = c.query_row(
                "SELECT COUNT(*) FROM tool_usage WHERE operation = 'slides'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(slides, 1);
            Ok(())
        })
        .unwrap();
    }
}
