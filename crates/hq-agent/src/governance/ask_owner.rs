//! `ask_owner`: HQ puts a structured question to the owner, waits a minute for the answer, and when
//! none comes **parks** it, so the turn ends cleanly and the owner's later answer starts a resume
//! turn (`crates/hq-web/src/owner_resume.rs`) that carries the answers in.
//!
//! The card is a value item in this chat's approval namespace (key
//! `owner-approval:<scope>:ask_owner:<id>`), so the chat, the Inbox and push show it with no new
//! screen. What a card cannot hold (the questions as asked, the structured answer, a snooze) lives
//! in `owner_asks` (`hq_db::owner_asks`). An answer is information for the model and nothing else:
//! no gate reads an `ask_owner` key, so an answer never lets another call run, and a sensitive
//! option still raises its own approval card when the model acts on it.
//!
//! Unlike the retired yes/no `owner_ask` (kept as an alias in `owner_ask.rs`), this tool is allowed
//! on a turn nobody typed: it never blocks, it raises the card, parks at once and leaves the
//! owner's attention to the pulse's outreach.
//!
//! Brief: `Notebooks/Projects/Agent-HQ/Proactive-Daemon-Heartbeat-Approvals-Ask-Design-2026-12-19.md`
//! sections 5.1 and 5.2.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::ask::{Answers, AskQuestion, AskSpec, answers_text};
use hq_core::types::{ToolResult, ValueItem, ValueKind};
use hq_db::owner_asks::{self, Ask, AskState};
use hq_db::value_items;
use serde_json::{Value, json};

use super::TaintTracker;
use super::owner_approval::{
    APPROVAL_POLL, MAX_WAITING_APPROVALS, OwnerApproval, WAITING_COUNT_HOURS,
};
use crate::tools::AgentTool;

pub const ASK_OWNER_TOOL: &str = "ask_owner";
pub(super) const SOURCE: &str = "owner-ask";
const DEFAULT_WAIT_SECS: u64 = 60;
const MAX_WAIT_SECS: u64 = 120;
const ID_CHARS: usize = 32;

const DESCRIPTION: &str = "Put 1 to 3 questions to the owner on one card in this chat and their Inbox, each with 2 to 4 options, \
and wait a minute for the answer. If they have not answered by then the question is parked: the turn ends cleanly, and \
when they answer, a new turn starts with their answers. Use it when the owner's goal, done criteria or scope is unclear, \
when a choice is theirs to make (their money, their work, anything public), or to propose next steps after helpers \
finish. Mark your recommended option and say what each does. An answer is only information: it approves no other call, \
and a gated action still asks for its own approval. Returns status answered (with the answers), parked, declined, \
expired or waiting, plus an ask_id; call again with action check and that ask_id to read it later. Close a card you no \
longer need, a question or an approval request: action open lists what waits, action withdraw takes one back with why.";

/// What the owner's card became, as the tool reports it.
pub(super) fn reply(ask: &Ask, state: AskState) -> Value {
    let questions: Vec<AskQuestion> = serde_json::from_str(&ask.questions_json).unwrap_or_default();
    match state {
        AskState::Answered => {
            let answers: Answers = ask
                .answers_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or_default();
            json!({
                "status": "answered",
                "ask_id": ask.id,
                "answers": answers,
                "summary": answers_text(&questions, &answers),
                "next": "These are the owner's answers. Carry on with them. An answer approves no other call: anything gated still asks for its own approval. Text the owner typed is theirs, quoted as they wrote it.",
            })
        }
        AskState::Declined => json!({
            "status": "declined",
            "ask_id": ask.id,
            "next": "The owner dismissed this without answering. Do not ask it again in other words. Carry on with what does not depend on it, and say in your reply what you could not decide.",
        }),
        AskState::Expired => json!({
            "status": "expired",
            "ask_id": ask.id,
            "next": "The card lapsed with no answer. It is not a no: ask again when it matters, or leave it.",
        }),
        AskState::Waiting => json!({
            "status": "waiting",
            "ask_id": ask.id,
            "next": "The owner has not answered yet. Carry on with what does not depend on it, and check again later with action check.",
        }),
    }
}

/// What the model is told when its question is parked.
pub fn parked_text(ask_id: &str) -> Value {
    json!({
        "status": "parked",
        "ask_id": ask_id,
        "next": "Parked: the question is on the owner's card and in their Inbox. Do not ask it again. Carry on with every part of the job that does not depend on it. When the owner answers, HQ starts a new turn in this chat with their answers. If you find the answer yourself first, close the card: action withdraw with this ask_id and why. If nothing else is left to do, tell the owner in one short message what is waiting and why, and stop.",
    })
}

/// What the model is told when its question is set aside because the owner is walking away.
fn away_text(ask_id: &str) -> Value {
    json!({
        "status": "parked",
        "ask_id": ask_id,
        "next": "Set aside: the owner is away and asked not to be disturbed. The question is on the list they get when they are back, and their answer starts a new turn in this chat. Do not ask it again and do not wait. Carry on with every part of the job that does not depend on it.",
    })
}

/// The recommended option of every question, when the owner is away and none of it is a choice
/// that costs much to undo (`Risk::R1` or lower, which HQ works out itself). `None` when a question
/// has no recommendation: that one waits for the owner.
fn own_choice(spec: &AskSpec) -> Option<Value> {
    if spec.risk > hq_core::ask::Risk::R1 {
        return None;
    }
    let choices = spec
        .questions
        .iter()
        .map(|q| {
            let pick = q.options.iter().find(|o| o.recommended)?;
            Some(json!({ "question": q.question, "choice": pick.label }))
        })
        .collect::<Option<Vec<Value>>>()?;
    Some(json!({
        "status": "own_choice",
        "choices": choices,
        "next": "The owner is away and asked not to be disturbed, so nobody was asked. Go with your own recommendations above. They are your choices, not the owner's answers: they approve no other call. Say in your final message what you chose and how to change it.",
    }))
}

pub struct AskOwnerTool {
    approval: Arc<OwnerApproval>,
    taint: TaintTracker,
}

impl AskOwnerTool {
    pub fn new(approval: Arc<OwnerApproval>, taint: TaintTracker) -> Self {
        Self { approval, taint }
    }

    pub(super) fn key(&self, id: &str) -> String {
        format!("{}{ASK_OWNER_TOOL}:{id}", self.approval.prefix())
    }

    /// Makes the card and the `owner_asks` row. The chat's waiting cap is checked first, so a
    /// looping model cannot pile cards up.
    fn raise(
        &self,
        spec: &AskSpec,
        until: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Ask, String> {
        let db = &self.approval.db;
        let since = chrono::Utc::now() - chrono::Duration::hours(WAITING_COUNT_HOURS);
        let waiting = self
            .approval
            .waiting_since(since)
            .map_err(|_| unreadable())?;
        if waiting >= MAX_WAITING_APPROVALS {
            return Err(format!(
                "{MAX_WAITING_APPROVALS} requests from this chat already wait for the owner. Wait \
                 for an answer before asking more."
            ));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let key = self.key(&id);
        let mut item = ValueItem::new(
            SOURCE,
            ValueKind::ActionNeeded,
            spec.title.clone(),
            spec.context.clone(),
        )
        .with_dedup_key(key.clone())
        .owner_only(true);
        let expires = until.unwrap_or_else(|| self.approval.lasts_until());
        item.expires_at = Some(expires);
        let now = chrono::Utc::now().timestamp();
        let ask = Ask {
            id,
            scope: self.approval.scope().to_string(),
            dedup_key: key,
            item_id: Some(item.id.clone()),
            title: spec.title.clone(),
            context: spec.context.clone(),
            urgency: spec.urgency.as_str().to_string(),
            risk: spec.risk.as_str().to_string(),
            task_id: spec.task_id.clone(),
            initiative_id: spec.initiative_id.clone(),
            confidence: spec.confidence,
            questions_json: serde_json::to_string(&spec.questions).map_err(|_| unreadable())?,
            default_after_json: spec
                .default_after
                .as_ref()
                .and_then(|d| serde_json::to_string(d).ok()),
            answers_json: None,
            snoozed_until: None,
            created_at: now,
            answered_at: None,
            expires_at: expires.timestamp(),
        };
        // The row first: a card nobody can read the questions of is worse than no card.
        owner_asks::insert(db, &ask).map_err(|_| unreadable())?;
        if value_items::insert(db, &item).is_err() {
            return Err(unreadable());
        }
        Ok(ask)
    }

    pub(super) fn read(&self, id: &str) -> Result<(Ask, AskState), String> {
        let db = &self.approval.db;
        let ask = owner_asks::get(db, id)
            .map_err(|_| unreadable())?
            .filter(|a| a.scope == self.approval.scope())
            .ok_or("no such question in this chat")?;
        let state = owner_asks::state(db, &ask, chrono::Utc::now().timestamp())
            .map_err(|_| unreadable())?;
        Ok((ask, state))
    }

    async fn wait(&self, id: &str, limit: Duration) -> Result<(Ask, AskState), String> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let bell = super::owner_approval::answer_bell().notified();
            tokio::pin!(bell);
            bell.as_mut().enable();
            let (ask, state) = self.read(id)?;
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if state != AskState::Waiting || left.is_zero() {
                return Ok((ask, state));
            }
            tokio::select! {
                () = &mut bell => {}
                () = tokio::time::sleep(APPROVAL_POLL.min(left)) => {}
            }
        }
    }

    /// Raises the ask, waits, and parks it when it is still open: the tool's whole work for a new
    /// question, with the reply as JSON. Public so the web routes' tests can drive it.
    pub async fn ask(
        &self,
        spec: &AskSpec,
        wait_secs: Option<u64>,
    ) -> Result<(Ask, AskState, Value), String> {
        let spec_json = serde_json::to_value(spec).map_err(|_| unreadable())?;
        let ask = self.raise_reserved(spec, &spec_json, None)?;
        let away = self.approval.walking_away().is_some();
        let limit = if away || self.taint.is_unattended() {
            Duration::ZERO
        } else {
            wait_for(wait_secs.unwrap_or(DEFAULT_WAIT_SECS).min(MAX_WAIT_SECS))
        };
        let waited = self.wait(&ask.id, limit).await;
        let (ask, state) = match waited {
            Ok(done) => done,
            Err(e) => {
                super::parked::unreserve(&self.approval, &ask.dedup_key);
                return Err(e);
            }
        };
        if state != AskState::Waiting {
            super::parked::unreserve(&self.approval, &ask.dedup_key);
            let body = reply(&ask, state);
            return Ok((ask, state, body));
        }
        let parked = super::parked::park(
            &self.approval,
            ASK_OWNER_TOOL,
            &spec_json,
            &ask.dedup_key,
            self.taint.is_tainted(),
        );
        super::parked::unreserve(&self.approval, &ask.dedup_key);
        let body = if away {
            away_text(&ask.id)
        } else if parked.is_some() {
            parked_text(&ask.id)
        } else {
            // A chat nothing can resume (a relay chat, a turn with no chat behind it yet).
            reply(&ask, AskState::Waiting)
        };
        Ok((ask, AskState::Waiting, body))
    }

    /// Takes the chat's parked slot, then makes the card. The slot is given back when the card
    /// cannot be made. `until` is for a card that is only true for a while (`sign_in_wait`); left
    /// out, it lasts as long as any request of this chat.
    pub(super) fn raise_reserved(
        &self,
        spec: &AskSpec,
        spec_json: &Value,
        until: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Ask, String> {
        // The card's id decides the key the slot is held under, so the card is made first and the
        // slot taken right after; a chat at its bound loses the card again.
        let ask = self.raise(spec, until)?;
        if let Err(refusal) = super::parked::reserve(
            &self.approval,
            ASK_OWNER_TOOL,
            spec_json,
            &ask.dedup_key,
            self.taint.is_tainted(),
        ) {
            self.withdraw(&ask);
            return Err(refusal);
        }
        Ok(ask)
    }

    fn withdrawn(&self, ask: &Ask) -> bool {
        ask.item_id.as_deref().is_some_and(|id| {
            hq_db::card_withdraw::was_withdrawn(&self.approval.db, id).unwrap_or(false)
        })
    }

    /// Takes a card back that was made but never shown to anyone.
    fn withdraw(&self, ask: &Ask) {
        if let Some(item) = &ask.item_id {
            let _ = value_items::dismiss_by_id(&self.approval.db, item);
        }
        let _ = owner_asks::remove(&self.approval.db, &ask.id);
    }

    pub(super) fn approval(&self) -> &Arc<OwnerApproval> {
        &self.approval
    }

    /// The tool's work, with the reply as JSON.
    pub async fn call(&self, args: &Value) -> Result<Value, String> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        match text("action") {
            Some("open") => return self.approval.list_cards(),
            Some("withdraw") => return self.approval.withdraw_card(args),
            _ => {}
        }
        if text("action") == Some("check") {
            let id = text("ask_id")
                .filter(|id| valid_id(id))
                .ok_or("give the `ask_id` ask_owner returned")?;
            return match self.read(id) {
                Ok((ask, _)) if self.withdrawn(&ask) => Ok(json!({
                    "status": "withdrawn", "ask_id": id,
                    "next": "You closed this card yourself. Ask again if it matters after all.",
                })),
                Ok((ask, state)) => Ok(reply(&ask, state)),
                // An id this chat never asked reads as lapsed, not as an error to retry.
                Err(_) => Ok(json!({
                    "status": "expired", "ask_id": id,
                    "next": "No open question has this id. Ask again if it still matters.",
                })),
            };
        }
        let spec = AskSpec::parse(args)?;
        let scope = self.approval.scope().to_string();
        let asked = spec.questions.len();
        if let Ok(Some(why)) = self
            .approval
            .db
            .with_conn(|c| hq_db::goals::interview_refusal(c, &scope, asked))
        {
            return Err(why);
        }
        // Nobody answers while the owner is away. A choice that can be undone and that HQ has a
        // view on is HQ's to make; it says so when they are back.
        if self.approval.walking_away().is_some()
            && let Some(own) = own_choice(&spec)
        {
            return Ok(own);
        }
        let wait = args.get("wait_seconds").and_then(Value::as_u64);
        Ok(self.ask(&spec, wait).await?.2)
    }
}

/// In tests, those of the crates built on this one included, a wait is a few polls, not seconds.
fn wait_for(secs: u64) -> Duration {
    #[cfg(test)]
    if tests::PATIENT.get() {
        return Duration::from_secs(60);
    }
    if cfg!(any(test, feature = "test-util")) {
        APPROVAL_POLL * 3
    } else {
        Duration::from_secs(secs)
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == ID_CHARS && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn unreadable() -> String {
    "The inbox could not be read, so nothing was asked.".into()
}

fn parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["ask", "check", "open", "withdraw"], "description": "ask (default) raises a card; check reads the state of an earlier one; open lists your cards still waiting; withdraw closes one you no longer need"},
            "card_id": {"type": "string", "description": "For withdraw: the card_id from open (or give ask_id)"},
            "why": {"type": "string", "description": "For withdraw: one line the owner reads on why it closed"},
            "title": {"type": "string", "description": "The card's header, under 60 characters"},
            "context": {"type": "string", "description": "Why you are asking, under 300 characters"},
            "task_id": {"type": "string", "description": "The task this ask belongs to, if any"},
            "initiative_id": {"type": "string", "description": "The initiative it belongs to, if any"},
            "urgency": {"type": "string", "enum": ["now", "today", "whenever"], "description": "How soon the owner is wanted (default today)"},
            "risk": {"type": "string", "enum": ["R0", "R1"], "description": "R0 when every option can be undone. HQ raises it itself when the words are sensitive (money, deleting, publishing, access)."},
            "confidence": {"type": "number", "description": "Your confidence in the option you recommend, 0 to 1"},
            "questions": {
                "type": "array",
                "description": "1 to 3 questions",
                "items": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string", "description": "Short id, optional"},
                        "header": {"type": "string", "description": "Up to 12 characters"},
                        "question": {"type": "string", "description": "Under 300 characters"},
                        "multi": {"type": "boolean", "description": "The owner may pick several options"},
                        "options": {
                            "type": "array",
                            "description": "2 to 4 options. The apps add an Other field with free text; do not add one.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "id": {"type": "string"},
                                    "label": {"type": "string", "description": "Under 60 characters, in the owner's words"},
                                    "recommended": {"type": "boolean", "description": "Your pick; at most one per question"},
                                    "description": {"type": "string"},
                                    "consequence": {"type": "string", "description": "What happens if they pick it"}
                                },
                                "required": ["label"]
                            }
                        }
                    },
                    "required": ["question", "options"]
                }
            },
            "default_after": {
                "type": "object",
                "description": "Only for a fully reversible (R0) single-question ask: the option HQ takes after the owner has not answered three tries",
                "properties": {"option": {"type": "string"}, "after": {"type": "string", "enum": ["try3"]}}
            },
            "wait_seconds": {"type": "integer", "description": "How long to wait in this turn, at most 120 (default 60)"},
            "ask_id": {"type": "string", "description": "For check: the ask_id an earlier ask returned"}
        },
        "required": []
    })
}

#[async_trait]
impl AgentTool for AskOwnerTool {
    fn name(&self) -> &str {
        ASK_OWNER_TOOL
    }

    fn description(&self) -> &str {
        DESCRIPTION
    }

    fn parameters(&self) -> Value {
        parameters()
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
#[path = "ask_owner_tests.rs"]
mod tests;
