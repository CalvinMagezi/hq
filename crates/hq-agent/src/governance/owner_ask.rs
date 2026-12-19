//! `owner_ask`: the yes/no question HQ asked before `ask_owner` (`ask_owner.rs`) existed, kept for
//! a release as an alias. It builds a one-question ask with the options `yes` and `no` and hands it
//! to the new tool, so it parks and resumes like any ask; the reply keeps its old shape (`answer`
//! yes, no, waiting or expired, plus an `id`) for the model prompts and skills that still name it.
//! Dismissing the card reads as no, as it always did. New work uses `ask_owner`.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::ask::{Answers, AskSpec};
use hq_core::types::ToolResult;
use hq_db::owner_asks::{Ask, AskState};
use serde_json::{Value, json};

use super::TaintTracker;
use super::ask_owner::{AskOwnerTool, valid_id};
use super::owner_approval::OwnerApproval;
use crate::tools::AgentTool;

pub const OWNER_ASK_TOOL: &str = "owner_ask";
const MAX_QUESTION_CHARS: usize = 300;
const MAX_WHY_CHARS: usize = 600;

const DESCRIPTION: &str = "The older yes or no form of `ask_owner`: ask the owner one yes or no question on a card, \
and wait a minute for the answer. Use ask_owner for anything with options. Use this only when something is truly the \
owner's call (their money, deleting their work, publishing in public); everything else, starting helpers and coding \
jobs included, you do without asking. Returns answer yes, no, or waiting with an id; an unanswered question is parked \
and a new turn starts with the answer. Call again with action check and that id to read it. A yes approves no other call.";

pub struct OwnerAskTool {
    inner: AskOwnerTool,
}

impl OwnerAskTool {
    pub fn new(approval: Arc<OwnerApproval>, taint: TaintTracker) -> Self {
        Self {
            inner: AskOwnerTool::new(approval, taint),
        }
    }

    /// The tool's work, with the reply as JSON. Public so the web routes' tests can drive it.
    pub async fn call(&self, args: &Value) -> Result<Value, String> {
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
            let said = self
                .inner
                .call(&json!({"action": "check", "ask_id": id}))
                .await?;
            return Ok(old_shape_of_check(id, &said));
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
        let spec = AskSpec::yes_no(question, why)?;
        let wait = args.get("wait_seconds").and_then(Value::as_u64);
        let (ask, state, body) = self.inner.ask(&spec, wait).await?;
        Ok(old_shape(&ask, state, &body))
    }
}

/// The old reply for an ask in `state`; `body` is what `ask_owner` told the model.
fn old_shape(ask: &Ask, state: AskState, body: &Value) -> Value {
    let (answer, next) = match state {
        AskState::Answered => match answered_word(ask) {
            Some("yes") => ("yes", "The owner said yes.".to_string()),
            Some("no") => (
                "no",
                "The owner said no. Do not do it, and do not ask again in other words.".into(),
            ),
            _ => (
                "other",
                format!(
                    "The owner answered in their own words: {}",
                    typed_words(ask).unwrap_or_default()
                ),
            ),
        },
        AskState::Declined => (
            "no",
            "The owner said no. Do not do it, and do not ask again in other words.".into(),
        ),
        AskState::Expired => (
            "expired",
            "The card lapsed with no answer. It is not a no: ask again when it matters, or leave it."
                .into(),
        ),
        AskState::Waiting => (
            "waiting",
            body["next"]
                .as_str()
                .unwrap_or("The owner has not answered yet.")
                .to_string(),
        ),
    };
    json!({ "answer": answer, "id": ask.id, "next": next })
}

fn old_shape_of_check(id: &str, said: &Value) -> Value {
    let status = said["status"].as_str().unwrap_or("expired");
    let answer = match status {
        "answered" => match said["answers"]["answer"]["options"][0].as_str() {
            Some("yes") => "yes",
            Some("no") => "no",
            _ => "other",
        },
        "declined" => "no",
        "waiting" | "parked" => "waiting",
        _ => "expired",
    };
    let next = match answer {
        "yes" => "The owner said yes.",
        "no" => "The owner said no. Do not do it, and do not ask again in other words.",
        "waiting" => {
            "The owner has not answered yet. Carry on with what does not depend on it, and check again later with action check."
        }
        "other" => {
            "The owner answered in their own words; read `ask_owner` with action check for them."
        }
        _ => {
            "The card lapsed with no answer. It is not a no: ask again when it matters, or leave it."
        }
    };
    json!({ "answer": answer, "id": id, "next": next })
}

fn answers_of(ask: &Ask) -> Answers {
    ask.answers_json
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default()
}

fn answered_word(ask: &Ask) -> Option<&'static str> {
    let answers = answers_of(ask);
    match answers.get("answer")?.options.first().map(String::as_str) {
        Some("yes") => Some("yes"),
        Some("no") => Some("no"),
        _ => None,
    }
}

fn typed_words(ask: &Ask) -> Option<String> {
    answers_of(ask).get("answer")?.other.clone()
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
#[path = "owner_ask_tests.rs"]
mod tests;
