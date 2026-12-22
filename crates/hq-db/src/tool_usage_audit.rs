//! Counts-only audit over the local tool and spend records: calls and failures per tool, tools
//! never called, calls by origin and model calls by day. It never reads arguments, message text,
//! stored error messages or paths, so its output is safe to read on the device and never enters
//! a model prompt.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::BTreeSet;

const SECS_PER_DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolCount {
    pub tool: String,
    pub calls: i64,
    pub failures: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OriginCount {
    pub origin: String,
    pub calls: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayCount {
    pub day: String,
    pub calls: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct AuditReport {
    pub days: i64,
    pub by_tool: Vec<ToolCount>,
    pub never_called: Vec<String>,
    pub by_origin: Vec<OriginCount>,
    pub model_calls_by_day: Vec<DayCount>,
}

/// Build the audit for the last `days` days ending at `now` (Unix seconds). `known_tools` are the
/// catalogue's tool names; any with no recorded call at all appear in `never_called`.
pub fn audit_report(
    conn: &Connection,
    now: i64,
    days: i64,
    known_tools: &[String],
) -> Result<AuditReport> {
    let days = days.max(1);
    let since = now - days * SECS_PER_DAY;

    let mut stmt = conn.prepare(
        "SELECT tool_name, COUNT(*), SUM(success = 0) FROM tool_usage
          WHERE timestamp >= ?1
          GROUP BY tool_name
          ORDER BY COUNT(*) DESC, tool_name",
    )?;
    let by_tool = stmt
        .query_map(params![since], |r| {
            Ok(ToolCount {
                tool: r.get(0)?,
                calls: r.get(1)?,
                failures: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut stmt = conn.prepare(
        "SELECT origin, COUNT(*) FROM tool_usage
          WHERE timestamp >= ?1
          GROUP BY origin
          ORDER BY COUNT(*) DESC, origin",
    )?;
    let by_origin = stmt
        .query_map(params![since], |r| {
            Ok(OriginCount {
                origin: r.get(0)?,
                calls: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut stmt = conn.prepare(
        "SELECT day, SUM(calls) FROM (
            SELECT date(recorded_at, 'unixepoch') AS day, 1 AS calls
              FROM task_outcomes WHERE recorded_at >= ?1
            UNION ALL
            SELECT day, calls FROM usage_daily WHERE day >= date(?1, 'unixepoch')
         )
         GROUP BY day
          ORDER BY day",
    )?;
    let model_calls_by_day = stmt
        .query_map(params![since], |r| {
            Ok(DayCount {
                day: r.get(0)?,
                calls: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut stmt = conn.prepare("SELECT DISTINCT tool_name FROM tool_usage")?;
    let ever_called: BTreeSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut known: BTreeSet<String> = known_tools.iter().cloned().collect();
    known.retain(|name| !ever_called.contains(name));
    let never_called: Vec<String> = known.into_iter().collect();

    Ok(AuditReport {
        days,
        by_tool,
        never_called,
        by_origin,
        model_calls_by_day,
    })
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
    fn the_report_counts_tools_origins_never_called_and_model_calls_by_day() -> Result<()> {
        let (_dir, db) = temp_db();
        let now = 1_800_000_000;
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO tool_usage
                    (tool_name, agent_name, session_id, timestamp, success, origin)
                 VALUES ('vault_search', 'hq', 's', ?1, 1, 'native_chat'),
                        ('vault_search', 'hq', 's', ?1, 0, 'mcp'),
                        ('task_next', 'hq', 's', ?1, 1, 'driver_wake')",
                params![now - 60],
            )?;
            c.execute(
                "INSERT INTO task_outcomes
                    (session_id, turn_idx, model, provider, task_hint, latency_ms,
                     cost_usd, success, recorded_at)
                 VALUES ('s', 0, 'm', 'p', 'chat', 1, 0.1, 1, ?1)",
                params![now - 30],
            )?;
            let known = vec![
                "vault_search".to_string(),
                "task_next".to_string(),
                "never_used".to_string(),
            ];
            let r = audit_report(c, now, 7, &known)?;
            assert_eq!(r.by_tool.len(), 2);
            let vault = r.by_tool.iter().find(|t| t.tool == "vault_search").unwrap();
            assert_eq!((vault.calls, vault.failures), (2, 1));
            assert_eq!(
                r.by_origin
                    .iter()
                    .map(|o| (o.origin.as_str(), o.calls))
                    .collect::<Vec<_>>(),
                vec![("driver_wake", 1), ("mcp", 1), ("native_chat", 1)]
            );
            assert_eq!(r.never_called, vec!["never_used"]);
            assert_eq!(r.model_calls_by_day.len(), 1);
            assert_eq!(r.model_calls_by_day[0].calls, 1);
            Ok(())
        })
    }
}
