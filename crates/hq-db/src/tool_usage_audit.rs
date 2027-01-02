//! Counts-only audit over the local tool and spend records: calls and failures per tool, tools
//! never called, calls by origin and model calls by day. It never reads arguments, message text,
//! stored error messages or paths, so its output is safe to read on the device and never enters
//! a model prompt.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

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
    pub owner: OwnerUse,
}

/// The tools of the owner's own chats, by what became of them in the window. The other lists in
/// [`AuditReport`] mix every caller, so a tool only helpers use looks used there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct OwnerUse {
    /// Days of the window the records cover.
    pub recorded_days: i64,
    pub calls: u64,
    /// Calls by sub-agents, helpers and MCP clients, left out of every list here.
    pub other_calls: u64,
    /// Worked on two or more days.
    pub repeated: Vec<String>,
    pub one_day: Vec<String>,
    /// Called, and never did its work: failed, held or refused. For a tool that only looks
    /// things up in some calls, a window of looking counts here too.
    pub no_result: Vec<String>,
    /// Chat tools with no call at all.
    pub not_called: Vec<String>,
}

fn owner_use(conn: &Connection, now: i64, days: i64, chat_tools: &[String]) -> Result<OwnerUse> {
    let coverage = crate::adoption::call_coverage(conn, now, days)?;
    let mut worked: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    for c in crate::adoption::owner_call_outcomes(conn, now - days * SECS_PER_DAY, now + 1)? {
        let on = worked.entry(c.tool).or_default();
        if c.success && c.operation.as_deref() != Some(crate::adoption::NO_OUTCOME) {
            on.insert(c.day);
        }
    }
    let mut out = OwnerUse {
        recorded_days: coverage.recorded_days,
        calls: coverage.owner_calls,
        other_calls: coverage.other_calls,
        not_called: chat_tools
            .iter()
            .filter(|t| !worked.contains_key(*t))
            .cloned()
            .collect(),
        ..OwnerUse::default()
    };
    for (tool, on) in worked {
        match on.len() {
            0 => out.no_result.push(tool),
            1 => out.one_day.push(tool),
            _ => out.repeated.push(tool),
        }
    }
    Ok(out)
}

/// Build the audit for the last `days` days ending at `now` (Unix seconds). `known_tools` are the
/// catalogue's tool names; any with no recorded call at all appear in `never_called`.
/// `chat_tools` are the ones the owner's chat can reach, for [`OwnerUse`].
pub fn audit_report(
    conn: &Connection,
    now: i64,
    days: i64,
    known_tools: &[String],
    chat_tools: &[String],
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
        owner: owner_use(conn, now, days, chat_tools)?,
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
            c.execute(
                "INSERT INTO tool_usage
                    (tool_name, agent_name, session_id, timestamp, success, operation)
                 VALUES ('web_search', 'hq', 's', ?1 - 90000, 1, NULL),
                        ('web_search', 'hq', 's', ?1, 1, NULL),
                        ('host_run', 'hq', 's', ?1, 1, 'none'),
                        ('books', 'helper', 's', ?1, 1, NULL)",
                params![now - 60],
            )?;
            let chat = vec!["books".to_string(), "web_search".to_string()];
            let r = audit_report(c, now, 7, &known, &chat)?;
            assert_eq!(r.owner.repeated, vec!["web_search"]);
            assert_eq!(r.owner.one_day, vec!["task_next", "vault_search"]);
            assert_eq!(r.owner.no_result, vec!["host_run"]);
            // A helper's call is not the owner's, so the tool still reads as not called.
            assert_eq!(r.owner.not_called, vec!["books"]);
            assert_eq!((r.owner.calls, r.owner.other_calls), (6, 1));
            assert_eq!(r.by_tool.len(), 5);
            let vault = r.by_tool.iter().find(|t| t.tool == "vault_search").unwrap();
            assert_eq!((vault.calls, vault.failures), (2, 1));
            assert_eq!(
                r.by_origin
                    .iter()
                    .map(|o| (o.origin.as_str(), o.calls))
                    .collect::<Vec<_>>(),
                vec![
                    ("unknown", 4),
                    ("driver_wake", 1),
                    ("mcp", 1),
                    ("native_chat", 1)
                ]
            );
            assert_eq!(r.never_called, vec!["never_used"]);
            assert_eq!(r.model_calls_by_day.len(), 1);
            assert_eq!(r.model_calls_by_day[0].calls, 1);
            Ok(())
        })
    }
}
