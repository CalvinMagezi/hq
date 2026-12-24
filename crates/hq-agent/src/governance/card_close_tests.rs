//! A card HQ no longer needs leaves the owner's list, and nothing else does.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{ToolResult, ValueState};
use hq_db::{Database, value_items};
use serde_json::{Value, json};

use super::super::{AskOwnerTool, TaintTracker};
use super::super::{PermissionMode, SecurityProfile, ToolGuardian};
use super::*;
use crate::tools::AgentTool;

struct Echo(&'static str);

#[async_trait]
impl AgentTool for Echo {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "echo"
    }
    fn parameters(&self) -> Value {
        Value::Object(Default::default())
    }
    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        Ok(crate::coding::text_result(args.to_string()))
    }
}

fn new_db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn waiting(db: &Database) -> usize {
    value_items::list_by_state(db, ValueState::Pending)
        .unwrap()
        .len()
}

/// The same call in a turn that needs no yes for it.
async fn run_unasked(db: &Arc<Database>, scope: &str, tool: &'static str, args: Value) {
    let mut guardian = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::BypassPermissions,
    );
    guardian.set_owner_approval(Some(OwnerApproval::new(db.clone(), scope)));
    guardian
        .govern(Box::new(Echo(tool)))
        .execute("1", args)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_call_that_goes_ahead_closes_its_own_card_and_no_other() {
    let db = new_db();
    let approval = OwnerApproval::new(db.clone(), "web:t1");
    let args = json!({"id": "t-1"});
    let said = approval.check("task_delete", &args).await.unwrap();
    assert!(said.contains("Waiting for the owner"), "{said}");
    approval.check("task_delete", &json!({"id": "t-2"})).await;
    assert_eq!(waiting(&db), 2);

    run_unasked(&db, "web:t1", "task_delete", args.clone()).await;
    assert_eq!(waiting(&db), 1, "only the call that ran");
    let still = hq_db::parked_calls::list_parked(&db).unwrap();
    assert_eq!(still.len(), 1);
    assert!(still[0].args_json.contains("t-2"), "{}", still[0].args_json);
    // Nothing was approved: asked again in a chat that asks, it asks again.
    let again = approval.check("task_delete", &args).await.unwrap();
    assert!(again.contains("Waiting for the owner"), "{again}");
}

#[tokio::test]
async fn another_tool_running_closes_nothing() {
    let db = new_db();
    let approval = OwnerApproval::new(db.clone(), "web:t1");
    approval.check("task_delete", &json!({"id": "t-1"})).await;
    run_unasked(&db, "web:t1", "task_get", json!({"id": "t-1"})).await;
    assert_eq!(waiting(&db), 1);
}

fn question() -> Value {
    json!({
        "title": "Which repo",
        "questions": [{
            "question": "Which repo?",
            "options": [{"label": "One", "recommended": true}, {"label": "Two"}]
        }]
    })
}

#[tokio::test]
async fn hq_lists_and_withdraws_the_question_it_no_longer_needs() {
    let db = new_db();
    let approval = OwnerApproval::new(db.clone(), "web:t1");
    assert!(approval.open_cards_note().is_none(), "nothing waits");
    let tool = AskOwnerTool::new(approval.clone(), TaintTracker::new());
    let asked = tool.call(&question()).await.unwrap();
    let ask_id = asked["ask_id"].as_str().unwrap().to_string();

    let note = approval.open_cards_note().unwrap();
    assert!(note.contains("your question \"Which repo\""), "{note}");
    let open = tool.call(&json!({"action": "open"})).await.unwrap();
    assert_eq!(open["cards"][0]["kind"], "question");
    let card = open["cards"][0]["card_id"].as_str().unwrap().to_string();
    assert!(note.contains(&card), "{note}");

    let no_why = tool
        .call(&json!({"action": "withdraw", "card_id": card}))
        .await;
    assert!(no_why.unwrap_err().contains("why"));

    let done = tool
        .call(&json!({"action": "withdraw", "ask_id": ask_id, "why": "it is in the task"}))
        .await
        .unwrap();
    assert_eq!(done["status"], "withdrawn", "{done}");
    assert_eq!(waiting(&db), 0);
    assert!(hq_db::parked_calls::list_parked(&db).unwrap().is_empty());
    assert!(approval.open_cards_note().is_none());
    let checked = tool
        .call(&json!({"action": "check", "ask_id": ask_id}))
        .await
        .unwrap();
    assert_eq!(checked["status"], "withdrawn", "{checked}");
    let twice = tool
        .call(&json!({"action": "withdraw", "card_id": card, "why": "again"}))
        .await
        .unwrap();
    assert_eq!(twice["status"], "not_waiting", "{twice}");
}

#[tokio::test]
async fn a_chat_cannot_close_a_card_that_is_not_the_owners_chats() {
    let db = new_db();
    let relay = OwnerApproval::new(db.clone(), "relay:telegram:42");
    relay.check("task_delete", &json!({"id": "t-1"})).await;
    let theirs = relay.list_cards().unwrap()["cards"][0]["card_id"]
        .as_str()
        .unwrap()
        .to_string();
    let web = OwnerApproval::new(db.clone(), "web:t1");
    assert!(web.open_cards_note().is_none());
    let said = web
        .withdraw_card(&json!({"card_id": theirs, "why": "no"}))
        .unwrap();
    assert_eq!(said["status"], "not_waiting");
    assert_eq!(waiting(&db), 1);
}
