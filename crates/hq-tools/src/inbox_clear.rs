//! `inbox_clear`: HQ moves requests that no longer need the owner out of Needs you.
//!
//! The owner never marks stale items one by one. HQ reviews what waits, clears what the rules in
//! [`hq_db::inbox_clear`] call stale, resolved or informational, and says why: the reason is stored
//! with each item and Activity shows it under "No longer waiting". Nothing is deleted and every
//! clear can be restored for 30 days. Whatever the owner has to decide (an approval, a sign-in, a
//! credential, a publish or merge, spending, a skill change, a helper's exit that left its task
//! blocked) is refused here whatever HQ says, so no argument can clear it.
//!
//! The tool is for the owner's own chat: a launched helper may not call it, and a background turn
//! never gets it (`requires_live_user_turn`). The daily `inbox-tidy` task applies the same rules
//! on its own, so this tool is for clearing at once and for the judgement call on a young item.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::Utc;
use hq_core::config::FleetInboxConfig;
use hq_db::{Database, inbox_clear as rules, inbox_tidy};
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "inbox_clear";
const MAX_NOTE_CHARS: usize = 160;
const DEFAULT_REVIEW: usize = 40;
const MAX_REVIEW: usize = 100;

pub fn create_inbox_clear_tools(
    db: Arc<Database>,
    config: Option<&hq_core::config::HqConfig>,
) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(InboxClearTool {
        db,
        fleet: config.map(|c| c.inbox.fleet.clone()).unwrap_or_default(),
    })]
}

pub struct InboxClearTool {
    db: Arc<Database>,
    fleet: FleetInboxConfig,
}

/// A launched helper has `_hq_caller_session`, set by the gateway only after the session proved
/// itself; it may not clear the owner's inbox.
fn from_helper_session(args: &Value) -> bool {
    args.get("_hq_caller_session")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

/// The reason, as one plain line: what Activity shows the owner.
fn note_of(args: &Value) -> Result<String> {
    let raw = args.get("note").and_then(Value::as_str).unwrap_or_default();
    let note = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if note.is_empty() {
        bail!("note is required: say in one line why these no longer need the owner");
    }
    if note.chars().count() > MAX_NOTE_CHARS {
        bail!("note is longer than {MAX_NOTE_CHARS} characters; keep it to one line");
    }
    Ok(note)
}

fn ids_of(args: &Value) -> Result<Vec<String>> {
    let ids: Vec<String> = args
        .get("ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().trim_start_matches("val_").to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        bail!("ids is required: the item ids from action=review");
    }
    if ids.len() > rules::MAX_IDS {
        bail!("at most {} ids at a time", rules::MAX_IDS);
    }
    Ok(ids)
}

#[async_trait]
impl HqTool for InboxClearTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Clear requests from the owner's Needs you that no longer need them, so they never mark \
         them one by one. action=review lists what waits with a verdict for each: clears:<rule> \
         (stale, resolved or informational), fresh (young, not the owner's: clear it only if you \
         know it is resolved) or needs_you (the owner decides it, never cleared). action=clear \
         clears the ids you name, with a one-line note that Activity shows. action=sweep clears \
         everything the rules call stale in one step (a dry run unless dry_run=false). \
         action=restore brings ids back. Nothing is deleted; clears can be restored for 30 days. \
         Approvals, sign-ins, credentials, publishes and merges, spending and skill changes are \
         refused whatever you say."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["review", "clear", "sweep", "restore"] },
                "ids": { "type": "array", "items": { "type": "string" }, "description": "Item ids from review, at most 100 (clear, restore)" },
                "note": { "type": "string", "description": "One line on why they no longer need the owner (clear, sweep); Activity shows it" },
                "dry_run": { "type": "boolean", "default": true, "description": "sweep only: count without clearing" },
                "limit": { "type": "integer", "minimum": 1, "maximum": MAX_REVIEW, "description": "review only: how many to list, newest first" }
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> &str {
        "notifications"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("clear needs you, resolve stale inbox items, tidy notifications, 99+ need you")
    }

    fn is_destructive(&self) -> bool {
        false
    }

    fn requires_live_user_turn(&self) -> bool {
        true
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if from_helper_session(&args) {
            bail!("only the owner's chat clears the owner's Needs you; a helper may not");
        }
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let now = Utc::now();
        let swept = inbox_tidy::supervisor_swept();
        match action {
            "review" => {
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map_or(DEFAULT_REVIEW, |n| (n as usize).clamp(1, MAX_REVIEW));
                let (items, waiting) = rules::review(&self.db, now, swept, limit)?;
                Ok(json!({ "waiting": waiting, "shown": items.len(), "items": items }))
            }
            "clear" => {
                let (ids, note) = (ids_of(&args)?, note_of(&args)?);
                let out = rules::clear_items(&self.db, &ids, &note, now, swept)?;
                // Remember each clear against the turn that made it, so that reply's Undo can bring
                // the items back. The session is the runtime's own argument, never the model's.
                let _ = self.db.with_conn(|conn| {
                    for c in &out.cleared {
                        hq_db::turn_actions::record_for_call(
                            conn,
                            &args,
                            hq_db::turn_actions::KIND_CLEAR,
                            &c.id,
                        )?;
                    }
                    Ok(())
                });
                Ok(json!({
                    "cleared": out.cleared,
                    "kept": out.kept,
                    "undo": "action=restore with the cleared ids, or Restore in Activity, for 30 days",
                }))
            }
            "sweep" => {
                let note = note_of(&args)?;
                let dry = args.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
                let report = inbox_tidy::sweep(&self.db, now, &self.fleet, dry, &note)?;
                Ok(json!({ "dry_run": dry, "total": report.total, "groups": report.groups }))
            }
            "restore" => {
                let back = rules::restore_items(&self.db, &ids_of(&args)?)?;
                Ok(json!({ "restored": back }))
            }
            _ => bail!("action must be review, clear, sweep or restore"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ValueItem, ValueKind};

    fn tool() -> (InboxClearTool, Arc<Database>) {
        let db = Arc::new(Database::open_memory().unwrap());
        (
            InboxClearTool {
                db: db.clone(),
                fleet: FleetInboxConfig::default(),
            },
            db,
        )
    }

    fn put(db: &Database, source: &str, key: &str, age_days: i64, owner_only: bool) -> String {
        let mut item = ValueItem::new(source, ValueKind::ActionNeeded, "Check this", "b")
            .with_dedup_key(key)
            .owner_only(owner_only);
        item.created_at = Utc::now() - chrono::Duration::days(age_days);
        hq_db::value_items::insert(db, &item).unwrap();
        item.id
    }

    fn waiting(db: &Database, id: &str) -> bool {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT state IN ('pending','routed','delivered') FROM value_items WHERE id = ?1",
                [id],
                |r| r.get::<_, bool>(0),
            )?)
        })
        .unwrap()
    }

    #[tokio::test]
    async fn a_clear_in_a_chat_turn_is_remembered_for_that_replys_undo() {
        let (tool, db) = tool();
        let mail = put(&db, "email_triage", "mail-1", 1, false);
        let quiet = put(&db, "email_triage", "mail-2", 1, false);
        tool.execute(json!({
            "action": "clear", "ids": [mail.clone()], "note": "old",
            hq_db::turn_actions::SESSION_ARG: "s-turn",
        }))
        .await
        .unwrap();
        // A clear with no session (a background caller) leaves nothing to undo from a reply.
        tool.execute(json!({"action": "clear", "ids": [quiet], "note": "old"}))
            .await
            .unwrap();
        let rows: Vec<(String, String, String)> = db
            .with_conn(|c| {
                let mut s = c.prepare("SELECT session_id, kind, reference FROM turn_actions")?;
                let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap();
        assert_eq!(
            rows,
            vec![("s-turn".to_string(), "inbox_clear".to_string(), mail)]
        );
    }

    #[tokio::test]
    async fn review_clear_and_restore_round_trip_and_the_owners_decision_is_refused() {
        let (tool, db) = tool();
        let mail = put(&db, "email_triage", "mail-1", 1, false);
        let approval = put(&db, "owner-approval", "owner-approval-1", 1, true);

        let review = tool.execute(json!({ "action": "review" })).await.unwrap();
        assert_eq!(review["waiting"], 2);
        let verdicts: Vec<&str> = review["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["verdict"].as_str().unwrap())
            .collect();
        assert!(verdicts.contains(&"fresh") && verdicts.contains(&"needs_you"));

        // `val_` ids, as the apps show them, are accepted.
        let out = tool
            .execute(json!({
                "action": "clear",
                "ids": [format!("val_{mail}"), approval],
                "note": "answered by email",
            }))
            .await
            .unwrap();
        assert_eq!(out["cleared"].as_array().unwrap().len(), 1);
        assert_eq!(out["kept"][0]["why"], "it waits on the owner");
        assert!(!waiting(&db, &mail));
        assert!(waiting(&db, &approval));

        let back = tool
            .execute(json!({ "action": "restore", "ids": [mail] }))
            .await
            .unwrap();
        assert_eq!(back["restored"][0], mail);
        assert!(waiting(&db, &mail));
    }

    #[tokio::test]
    async fn a_sweep_is_a_dry_run_until_told_otherwise_and_needs_a_reason() {
        let (tool, db) = tool();
        let old = put(&db, "email_triage", "mail-2", 30, false);
        assert!(tool.execute(json!({ "action": "sweep" })).await.is_err());
        let dry = tool
            .execute(json!({ "action": "sweep", "note": "backlog" }))
            .await
            .unwrap();
        assert_eq!(
            (dry["dry_run"].as_bool(), dry["total"].as_u64()),
            (Some(true), Some(1))
        );
        assert!(waiting(&db, &old));
        tool.execute(json!({ "action": "sweep", "note": "backlog", "dry_run": false }))
            .await
            .unwrap();
        assert!(!waiting(&db, &old));
    }

    #[tokio::test]
    async fn a_helper_may_not_clear_and_a_note_is_one_short_line() {
        let (tool, db) = tool();
        let mail = put(&db, "email_triage", "mail-3", 30, false);
        let helper = tool
            .execute(json!({ "action": "clear", "ids": [mail], "note": "x", "_hq_caller_session": "hs-1" }))
            .await;
        assert!(helper.is_err());
        assert!(waiting(&db, &mail));
        let long = "x".repeat(MAX_NOTE_CHARS + 1);
        assert!(note_of(&json!({ "note": long })).is_err());
        assert_eq!(note_of(&json!({ "note": "a\nb\t c" })).unwrap(), "a b c");
        assert!(tool.requires_live_user_turn());
    }
}
