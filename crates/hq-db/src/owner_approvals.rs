//! The call behind an owner-approval inbox item (`sql/113_owner_approvals.sql`). Owner approval
//! writes it with the item; the notifications API reads it to quote the call verbatim.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;
use crate::approval_requests::HeldCall;

/// Rows older than this are dropped when a new one is written; their items expired long ago.
const KEEP_DAYS: i64 = 30;

/// Why a call asked the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The tool asks on its own: it changes something outside the vault and tasks.
    Policy,
    /// It would have run, but the chat had read untrusted text earlier.
    Taint,
    /// A row from before the reason was recorded.
    Unknown,
}

impl Why {
    fn stored(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Taint => "taint",
            Self::Unknown => "",
        }
    }

    fn from_stored(s: &str) -> Self {
        match s {
            "policy" => Self::Policy,
            "taint" => Self::Taint,
            _ => Self::Unknown,
        }
    }
}

/// The `source_task` of every approval request, written by the governance layer.
pub const SOURCE: &str = "owner-approval";

/// Records the call `item_id` asks about. `args` is the JSON the runtime holds. A producer files
/// the call and its card together with [`crate::approval_requests::file_call`].
pub fn record(db: &Database, item_id: &str, tool: &str, args: &serde_json::Value) -> Result<()> {
    record_why(db, item_id, tool, args, Why::Unknown, false)
}

/// [`record`], with why it asked and whether the chat had read untrusted text by then.
pub fn record_why(
    db: &Database,
    item_id: &str,
    tool: &str,
    args: &serde_json::Value,
    why: Why,
    tainted: bool,
) -> Result<()> {
    let call = HeldCall {
        tool,
        args,
        why,
        tainted,
        taint_source: None,
    };
    db.with_conn(|c| record_on(c, item_id, &call))
}

/// Writes the call on a connection the caller holds, with the taint source tool name when there
/// is one, and drops rows too old to matter.
pub(crate) fn record_on(
    c: &rusqlite::Connection,
    item_id: &str,
    call: &HeldCall<'_>,
) -> Result<()> {
    let args = serde_json::to_string(call.args)?;
    let taint_source = call.taint_source.map(str::trim).filter(|s| !s.is_empty());
    c.execute(
        "DELETE FROM owner_approvals WHERE created_at < datetime('now', ?1)",
        params![format!("-{KEEP_DAYS} days")],
    )?;
    c.execute(
        "INSERT OR IGNORE INTO owner_approvals (item_id, tool, args, why, tainted, taint_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            item_id,
            call.tool,
            args,
            call.why.stored(),
            call.tainted,
            taint_source
        ],
    )?;
    Ok(())
}

/// The tool, arguments and key of the approval behind `item_id`.
pub fn call_of(
    db: &Database,
    item_id: &str,
) -> Result<Option<(String, serde_json::Value, String)>> {
    db.with_conn(|c| {
        let row: Option<(String, String, Option<String>)> = c
            .query_row(
                "SELECT o.tool, o.args, v.dedup_key FROM owner_approvals o
                 JOIN value_items v ON v.id = o.item_id WHERE o.item_id = ?1",
                params![item_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.and_then(|(tool, args, key)| Some((tool, serde_json::from_str(&args).ok()?, key?))))
    })
}

/// Requests still waiting whose key starts with `prefix`, for one tool: their item ids and calls.
pub fn waiting_calls(
    db: &Database,
    prefix: &str,
    tool: &str,
) -> Result<Vec<(String, serde_json::Value)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT o.item_id, o.args FROM owner_approvals o
             JOIN value_items v ON v.id = o.item_id
             WHERE o.tool = ?1 AND substr(v.dedup_key, 1, length(?2)) = ?2
               AND v.state IN ('pending','routed','delivered')",
        )?;
        let rows = stmt.query_map(params![tool, prefix], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut calls = Vec::new();
        for row in rows {
            let (id, args) = row?;
            if let Ok(args) = serde_json::from_str(&args) {
                calls.push((id, args));
            }
        }
        Ok(calls)
    })
}

/// Calls of one tool whose key starts with `prefix` that the owner said yes to and that no one
/// has spent yet: their args and keys. The caller checks the signature before acting.
pub fn approved_calls(
    db: &Database,
    prefix: &str,
    tool: &str,
) -> Result<Vec<(serde_json::Value, String)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT o.args, v.dedup_key FROM owner_approvals o
             JOIN value_items v ON v.id = o.item_id
             WHERE o.tool = ?1 AND substr(v.dedup_key, 1, length(?2)) = ?2
               AND v.state = 'engaged' AND v.engagement = 'approved'
               AND (v.expires_at IS NULL OR v.expires_at > ?3)
             ORDER BY v.created_at",
        )?;
        let rows = stmt.query_map(
            params![tool, prefix, chrono::Utc::now().to_rfc3339()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        let mut calls = Vec::new();
        for row in rows {
            let (args, key) = row?;
            if let Ok(args) = serde_json::from_str(&args) {
                calls.push((args, key));
            }
        }
        Ok(calls)
    })
}

/// A held call that still waits for the owner.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitingCall {
    pub item_id: String,
    pub tool: String,
    pub args: serde_json::Value,
    /// The chat had read outside text when it asked.
    pub tainted: bool,
}

/// Every held call raised at or after `since` that still waits, oldest first.
pub fn waiting_since(
    db: &Database,
    since: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<WaitingCall>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT o.item_id, o.tool, o.args, o.tainted FROM owner_approvals o
             JOIN value_items v ON v.id = o.item_id
             WHERE v.state IN ('pending','routed','delivered') AND v.created_at >= ?1
             ORDER BY v.created_at, v.id",
        )?;
        let rows = stmt.query_map(params![since.to_rfc3339()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?))
        })?;
        let mut calls = Vec::new();
        for row in rows {
            let (item_id, tool, args, tainted) = row?;
            if let Ok(args) = serde_json::from_str(&args) {
                calls.push(WaitingCall {
                    item_id,
                    tool,
                    args,
                    tainted,
                });
            }
        }
        Ok(calls)
    })
}

/// What became of an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The owner said yes (whether or not the call has run yet).
    Approved,
    /// The owner dismissed it.
    Declined,
    /// Nobody answered in time.
    Expired,
    /// Still waiting.
    Waiting,
}

/// One request, as the census reads it: no message text, only the call and what became of it.
#[derive(Debug, Clone)]
pub struct Request {
    pub tool: String,
    pub args: serde_json::Value,
    /// SQLite `datetime` text, UTC.
    pub asked_at: String,
    pub outcome: Outcome,
    pub why: Why,
    /// The chat had read untrusted text when it asked.
    pub tainted: bool,
}

/// Every request asked in the last `days` days, oldest first. The call rows are kept 30 days.
pub fn since(db: &Database, days: i64) -> Result<Vec<Request>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT o.tool, o.args, o.created_at, v.state, v.engagement, o.why, o.tainted
               FROM owner_approvals o JOIN value_items v ON v.id = o.item_id
              WHERE o.created_at >= datetime('now', ?1)
              ORDER BY o.created_at, o.rowid",
        )?;
        let rows = stmt.query_map(params![format!("-{} days", days.max(1))], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, bool>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (tool, args, asked_at, state, engagement, why, tainted) = row?;
            let outcome = match (state.as_str(), engagement.as_deref()) {
                ("engaged", Some("approved" | "used")) => Outcome::Approved,
                ("dismissed", _) => Outcome::Declined,
                ("expired", _) => Outcome::Expired,
                _ => Outcome::Waiting,
            };
            out.push(Request {
                tool,
                args: serde_json::from_str(&args).unwrap_or(serde_json::Value::Null),
                asked_at,
                outcome,
                why: Why::from_stored(&why),
                tainted,
            });
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_record_for_the_same_item_keeps_the_first() {
        let db = Database::open_memory().unwrap();
        record(&db, "i1", "task_delete", &serde_json::json!({"id": "a"})).unwrap();
        record(&db, "i1", "bash", &serde_json::json!({"command": "rm x"})).unwrap();
        let (tool, args): (String, String) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT tool, args FROM owner_approvals WHERE item_id = 'i1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(tool, "task_delete");
        assert_eq!(args, r#"{"id":"a"}"#);
    }

    #[test]
    fn the_census_reads_what_became_of_each_request() {
        let db = Database::open_memory().unwrap();
        for (id, state, engagement) in [
            ("a", "engaged", Some("approved")),
            ("b", "engaged", Some("used")),
            ("c", "dismissed", None),
            ("d", "expired", None),
            ("e", "pending", None),
        ] {
            db.with_conn(|c| {
                c.execute(
                    "INSERT INTO value_items (id, source_task, kind, title, body, state, engagement, created_at)
                     VALUES (?1, 'owner-approval', 'action_needed', 't', 'b', ?2, ?3, datetime('now'))",
                    params![id, state, engagement],
                )?;
                Ok(())
            })
            .unwrap();
            record(&db, id, "bash", &serde_json::json!({"command": id})).unwrap();
        }
        let got = since(&db, 7).unwrap();
        let outcomes: Vec<Outcome> = got.iter().map(|r| r.outcome).collect();
        assert_eq!(
            outcomes,
            [
                Outcome::Approved,
                Outcome::Approved,
                Outcome::Declined,
                Outcome::Expired,
                Outcome::Waiting
            ]
        );
        assert!(since(&db, 7).unwrap().iter().all(|r| r.tool == "bash"));
    }

    #[test]
    fn why_and_taint_are_kept_and_old_rows_read_as_unknown() {
        let db = Database::open_memory().unwrap();
        for id in ["p", "t", "o"] {
            db.with_conn(|c| {
                c.execute(
                    "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at)
                     VALUES (?1, 'owner-approval', 'action_needed', 't', 'b', 'pending', datetime('now'))",
                    params![id],
                )?;
                Ok(())
            })
            .unwrap();
        }
        let none = serde_json::json!({});
        record_why(&db, "p", "bash", &none, Why::Policy, false).unwrap();
        record_why(&db, "t", "web_fetch", &none, Why::Taint, true).unwrap();
        record(&db, "o", "bash", &none).unwrap();
        let got = since(&db, 7).unwrap();
        let by = |tool: &str, why: Why| got.iter().any(|r| r.tool == tool && r.why == why);
        assert!(by("web_fetch", Why::Taint) && by("bash", Why::Policy) && by("bash", Why::Unknown));
        assert!(got.iter().find(|r| r.why == Why::Taint).unwrap().tainted);
        assert!(
            got.iter()
                .filter(|r| r.why != Why::Taint)
                .all(|r| !r.tainted)
        );
    }
}
