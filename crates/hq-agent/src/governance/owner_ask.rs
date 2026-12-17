//! `owner_ask`: HQ asks the owner a yes or no question when it decides something is theirs to
//! decide. The card is an owner approval card in this chat, so it shows inline and in the
//! Inbox with no new screen. A yes is an answer for the model and nothing else: no gate reads
//! an `owner_ask` key, so it never lets another call run.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{ToolResult, ValueItem, ValueKind};
use hq_db::value_items::{self, RequestState};
use serde_json::{Value, json};

use super::TaintTracker;
use super::owner_approval::{
    APPROVAL_POLL, APPROVAL_TTL_HOURS, MAX_WAITING_APPROVALS, OwnerApproval, WAITING_COUNT_HOURS,
};
use crate::tools::AgentTool;

pub const OWNER_ASK_TOOL: &str = "owner_ask";
const SOURCE: &str = "owner-ask";
const MAX_QUESTION_CHARS: usize = 300;
const MAX_WHY_CHARS: usize = 600;
const DEFAULT_WAIT_SECS: u64 = 60;
const MAX_WAIT_SECS: u64 = 120;
const ID_CHARS: usize = 32;

const DESCRIPTION: &str = "Ask the owner a yes or no question on a card in this chat and their Inbox, \
and wait for the answer. Use it only when something is truly the owner's call: spending their money, \
deleting or overwriting their work, publishing something in public, or choosing between things only \
they can prefer. Everything else, starting helpers and coding jobs included, you do without asking. \
Returns answer yes, no, or waiting with an id; call again with action check and that id to read a \
later answer. A yes is only an answer: it approves no other call.";

/// What the owner said.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
    Waiting,
    /// The card lapsed with no answer: not a no, the owner may simply not have seen it.
    Expired,
}

impl Answer {
    fn word(&self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Waiting => "waiting",
            Self::Expired => "expired",
        }
    }
}

pub struct OwnerAskTool {
    approval: Arc<OwnerApproval>,
    taint: TaintTracker,
}

impl OwnerAskTool {
    pub fn new(approval: Arc<OwnerApproval>, taint: TaintTracker) -> Self {
        Self { approval, taint }
    }

    fn key(&self, id: &str) -> String {
        format!("{}{OWNER_ASK_TOOL}:{id}", self.approval.prefix())
    }

    fn raise(&self, question: &str, why: Option<&str>) -> Result<String, String> {
        let db = &self.approval.db;
        let since = chrono::Utc::now() - chrono::Duration::hours(WAITING_COUNT_HOURS);
        let waiting =
            value_items::count_waiting_since_with_prefix(db, &self.approval.prefix(), since)
                .map_err(|_| unreadable())?;
        if waiting >= MAX_WAITING_APPROVALS {
            return Err(format!(
                "{MAX_WAITING_APPROVALS} requests from this chat already wait for the owner. Wait \
                 for an answer before asking more."
            ));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let body = format!(
            "{}Approve means yes. Dismiss means no.",
            why.map(|w| format!("{w}\n\n")).unwrap_or_default()
        );
        let mut item = ValueItem::new(SOURCE, ValueKind::ActionNeeded, question.to_string(), body)
            .with_dedup_key(self.key(&id))
            .owner_only(true);
        item.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(APPROVAL_TTL_HOURS));
        let shown = json!({ "question": question, "why": why });
        hq_db::owner_approvals::record_why(
            db,
            &item.id,
            OWNER_ASK_TOOL,
            &shown,
            hq_db::owner_approvals::Why::Policy,
            self.taint.is_tainted(),
        )
        .map_err(|_| unreadable())?;
        hq_db::owner_approvals::record_taint_source(db, &item.id, self.taint.source().as_deref())
            .map_err(|_| unreadable())?;
        value_items::insert(db, &item).map_err(|_| unreadable())?;
        Ok(id)
    }

    /// Reads the answer without spending it, so asking again later gives the same answer.
    fn answer(&self, id: &str) -> Result<Answer, String> {
        let db = &self.approval.db;
        let key = self.key(id);
        if value_items::is_signed_approval(db, &key).map_err(|_| unreadable())? {
            return Ok(Answer::Yes);
        }
        let latest = value_items::latest_engagement_by_dedup(db, &key).map_err(|_| unreadable())?;
        Ok(
            match RequestState::from_latest(latest, chrono::Utc::now()) {
                RequestState::Declined => Answer::No,
                RequestState::Wait => Answer::Waiting,
                RequestState::Ask => Answer::Expired,
            },
        )
    }

    async fn wait(&self, id: &str, limit: Duration) -> Result<Answer, String> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let bell = super::owner_approval::answer_bell().notified();
            tokio::pin!(bell);
            bell.as_mut().enable();
            let answer = self.answer(id)?;
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if answer != Answer::Waiting || left.is_zero() {
                return Ok(answer);
            }
            tokio::select! {
                () = &mut bell => {}
                () = tokio::time::sleep(APPROVAL_POLL.min(left)) => {}
            }
        }
    }

    /// The tool's work, with the reply as JSON. Public so the web routes' tests can drive it.
    pub async fn call(&self, args: &Value) -> Result<Value, String> {
        if self.taint.is_unattended() {
            return Err(
                "Nobody is here to answer: this turn runs without the owner. Say what you need \
                 decided in your reply instead."
                    .into(),
            );
        }
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        if text("action") == Some("check") {
            let id = text("id")
                .filter(|id| valid_id(id))
                .ok_or("give the `id` owner_ask returned")?;
            return Ok(reply(id, &self.answer(id)?));
        }
        let question = text("question").ok_or("give `question`")?;
        if question.chars().count() > MAX_QUESTION_CHARS {
            return Err(format!(
                "keep `question` under {MAX_QUESTION_CHARS} characters"
            ));
        }
        let why = text("why");
        if why.is_some_and(|w| w.chars().count() > MAX_WHY_CHARS) {
            return Err(format!("keep `why` under {MAX_WHY_CHARS} characters"));
        }
        let wait = args
            .get("wait_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_WAIT_SECS)
            .min(MAX_WAIT_SECS);
        let id = self.raise(question, why)?;
        let answer = self.wait(&id, wait_for(wait)).await?;
        Ok(reply(&id, &answer))
    }
}

/// In tests a wait is a few polls, not seconds.
fn wait_for(secs: u64) -> Duration {
    if cfg!(test) {
        APPROVAL_POLL * 3
    } else {
        Duration::from_secs(secs)
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == ID_CHARS && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn reply(id: &str, answer: &Answer) -> Value {
    let next = match answer {
        Answer::Waiting => {
            "The owner has not answered yet. Carry on with what does not depend on it, and check again later with action check."
        }
        Answer::Yes => "The owner said yes.",
        Answer::No => "The owner said no. Do not do it, and do not ask again in other words.",
        Answer::Expired => {
            "The card lapsed with no answer. It is not a no: ask again when it matters, or leave it."
        }
    };
    json!({ "answer": answer.word(), "id": id, "next": next })
}

fn unreadable() -> String {
    "The inbox could not be read, so nothing was asked.".into()
}

#[async_trait]
impl AgentTool for OwnerAskTool {
    fn name(&self) -> &str {
        OWNER_ASK_TOOL
    }

    fn description(&self) -> &str {
        DESCRIPTION
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["ask", "check"], "description": "ask (default) raises a card; check reads the answer to an earlier one"},
                "question": {"type": "string", "description": "A yes or no question, in the owner's words, under 300 characters"},
                "why": {"type": "string", "description": "What depends on the answer, under 600 characters"},
                "wait_seconds": {"type": "integer", "description": "How long to wait in this turn, at most 120 (default 60)"},
                "id": {"type": "string", "description": "For check: the id an earlier ask returned"}
            }
        })
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let text = match self.call(&args).await {
            Ok(v) => v.to_string(),
            Err(e) => e,
        };
        Ok(crate::coding::text_result(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool() -> (OwnerAskTool, Arc<hq_db::Database>) {
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let approval = OwnerApproval::new(db.clone(), "web:t1");
        (OwnerAskTool::new(approval, TaintTracker::new()), db)
    }

    fn card(db: &hq_db::Database) -> ValueItem {
        let mut cards =
            value_items::list_by_state(db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(cards.len(), 1);
        cards.remove(0)
    }

    #[tokio::test]
    async fn a_question_raises_one_card_in_this_chat_and_waits() {
        let (tool, db) = tool();
        let said = tool
            .call(&json!({"question": "Spend $5 on this?"}))
            .await
            .unwrap();
        assert_eq!(said["answer"], "waiting");
        let item = card(&db);
        assert_eq!(item.title, "Spend $5 on this?");
        let key = item.dedup_key.unwrap();
        assert!(key.starts_with("owner-approval:web:t1:owner_ask:"), "{key}");
        assert_eq!(super::super::approval_scope(&key), Some("web:t1"));
    }

    #[tokio::test]
    async fn yes_and_no_are_read_with_check_and_stay_the_same() {
        let (tool, db) = tool();
        let first = tool
            .call(&json!({"question": "Delete the old branch?"}))
            .await
            .unwrap();
        let id = first["id"].as_str().unwrap().to_string();
        assert!(value_items::approve_by_id(&db, &card(&db).id).unwrap());
        for _ in 0..2 {
            let said = tool
                .call(&json!({"action": "check", "id": id}))
                .await
                .unwrap();
            assert_eq!(said["answer"], "yes");
        }
        let second = tool
            .call(&json!({"question": "Publish it?"}))
            .await
            .unwrap();
        let id = second["id"].as_str().unwrap().to_string();
        let pending = value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert!(value_items::dismiss_by_id(&db, &pending[0].id).unwrap());
        let said = tool
            .call(&json!({"action": "check", "id": id}))
            .await
            .unwrap();
        assert_eq!(said["answer"], "no");
    }

    #[tokio::test]
    async fn nobody_is_asked_on_an_unattended_turn() {
        let (tool, db) = tool();
        tool.taint.set_unattended();
        let err = tool.call(&json!({"question": "x?"})).await.unwrap_err();
        assert!(err.contains("Nobody is here"), "{err}");
        assert!(
            value_items::list_by_state(&db, hq_core::types::ValueState::Pending)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_yes_never_lets_another_call_through() {
        let (tool, db) = tool();
        tool.call(&json!({"question": "Go ahead?"})).await.unwrap();
        assert!(value_items::approve_by_id(&db, &card(&db).id).unwrap());
        // The keys a gated call would spend are the chat prefix plus another tool's name.
        let prefix = super::super::owner_approval_prefix("web:t1");
        for tool_name in ["bash", "host_run", "config_edit", OWNER_ASK_TOOL] {
            let key = format!(
                "{prefix}{tool_name}:{}",
                hq_core::approval_key::args_digest(&json!({}))
            );
            assert_eq!(
                value_items::approval_gate(&db, &key).unwrap(),
                value_items::ApprovalGate::Pending(RequestState::Ask),
                "{tool_name}"
            );
        }
        assert!(!super::super::needs_owner(
            OWNER_ASK_TOOL,
            "",
            &json!({"question": "x"})
        ));
    }

    #[tokio::test]
    async fn an_unanswered_id_is_expired_not_no() {
        let (tool, _db) = tool();
        let id = "0".repeat(ID_CHARS);
        let said = tool
            .call(&json!({"action": "check", "id": id}))
            .await
            .unwrap();
        assert_eq!(said["answer"], "expired");
    }

    #[tokio::test]
    async fn a_check_needs_a_real_id() {
        let (tool, _db) = tool();
        assert!(
            tool.call(&json!({"action": "check", "id": "../x"}))
                .await
                .is_err()
        );
    }
}
