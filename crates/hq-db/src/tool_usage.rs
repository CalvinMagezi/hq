//! Database operations for per-tool usage telemetry.
//!
//! One row per tool invocation records the tool, caller, origin, outcome, a fixed error class,
//! duration and result size. It never stores arguments or message text. The weekly failure digest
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
             origin, error_class, duration_ms, result_bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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
        ],
    )?;
    Ok(())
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
            at: now_epoch(),
        },
    )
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
}
