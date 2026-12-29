//! What waits for the owner, in a talk (`docs/LIVE_TALK.md`, "What a spoken word may settle").
//!
//! The rules are here and not in an app or a model:
//!
//! - A saved line of the owner's can answer a question HQ asked in its own chats, when there is one
//!   thing to choose and it can be undone (R0 or R1). Which option it is, is read from that line.
//! - Any request the owner decides on can be turned down.
//! - Nothing here says yes to a request. That is a tap on the card itself, on its own route.

use super::{cut, going_on};
use crate::WsState;
use crate::error::ApiError;
use crate::notifications_api::{
    NotificationActionRequest, NotificationItem, aggregate_notifications,
    notification_action_handler, sections,
};
use crate::waiting::Kind;
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use hq_core::ask::{AskQuestion, Risk};
use hq_db::owner_asks::{self, Ask};
use hq_db::talks;
use hq_talk::cards::{Card, Choice, Question, pick};
use serde::Deserialize;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

/// More than anybody would go through in a talk.
const MOST_CARDS: usize = 20;
const ABOUT_CHARS: usize = 160;
/// The chats of HQ itself. A question from anywhere else (a work brief, a desk) may start work that
/// goes on without asking, so it is answered on its card.
const OWN_CHATS: &str = "web:";

/// The question of `ask`, when a spoken answer to it counts.
fn spoken_question(ask: &Ask) -> Option<AskQuestion> {
    let questions: Vec<AskQuestion> = serde_json::from_str(&ask.questions_json).ok()?;
    let [question] = questions.as_slice() else {
        return None;
    };
    let harmless = Risk::parse(&ask.risk).is_some_and(|r| r <= Risk::R1);
    let plain = !question.multi && question.sign_in.is_none() && !question.options.is_empty();
    (harmless && plain && ask.scope.starts_with(OWN_CHATS)).then(|| question.clone())
}

fn choices(question: &AskQuestion) -> Vec<Choice> {
    question
        .options
        .iter()
        .map(|o| Choice {
            id: o.id.clone(),
            label: o.label.clone(),
            recommended: o.recommended,
        })
        .collect()
}

/// What a card is called aloud: its kind of request, and never a word from it.
fn title(item: &NotificationItem, kind: Kind) -> &str {
    let label = item
        .notice_words
        .as_ref()
        .and_then(|words| words["label"].as_str());
    match (kind, label) {
        (Kind::Approval, Some("A tool call") | None) => "Something HQ wants to do",
        (Kind::Approval, Some(label)) => label,
        (Kind::Connector, _) => "A request from a connected app",
        (Kind::Ask, _) => "A question to answer",
        (Kind::HelperPrompt, _) => "A helper's question",
        (Kind::SandboxGrant, _) => "More access for a helper",
        (Kind::DeskCap, _) => "A desk that reached its limit",
        (Kind::PausedHelper, _) => "A paused helper",
        (Kind::Secret, _) => "A password or key to type in",
        (Kind::SignIn, _) => "A new sign-in to check",
        (Kind::Pairing, _) => "A device that wants to pair",
        _ => "Something in HQ",
    }
}

/// The word that turns a card down, when a talk may do that.
fn turns_down(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Ask => Some("dismiss"),
        Kind::Approval | Kind::Connector => Some("reject"),
        _ => None,
    }
}

/// Everything that holds work up until the owner decides, newest first: what the badge counts.
fn waiting_items(state: &WsState) -> Result<Vec<(NotificationItem, Kind)>, ApiError> {
    let list = aggregate_notifications(&state.db, Some("pending"), None, 50, false)?;
    Ok(list
        .notifications
        .into_iter()
        .filter(|n| n.section == Some(sections::NEEDS_YOU))
        .filter_map(|n| {
            let kind = n.waiting.as_ref().filter(|w| w.blocks)?.kind;
            Some((n, kind))
        })
        .collect())
}

fn ask_of(state: &WsState, item: &str) -> Result<Option<Ask>, ApiError> {
    match item.strip_prefix("val_") {
        Some(id) => Ok(owner_asks::get_by_item(&state.db, id)?),
        None => Ok(None),
    }
}

fn cards(state: &WsState, since: i64) -> Result<Vec<Card>, ApiError> {
    let now = chrono::Utc::now().timestamp();
    let mut out = Vec::new();
    for (item, kind) in waiting_items(state)? {
        let ask = match kind {
            Kind::Ask => ask_of(state, &item.id)?,
            _ => None,
        };
        // Set aside by the owner until later.
        if ask
            .as_ref()
            .is_some_and(|a| a.snoozed_until.is_some_and(|at| at > now))
        {
            continue;
        }
        let question = ask.as_ref().and_then(spoken_question).map(|q| Question {
            options: choices(&q),
            text: q.question,
        });
        out.push(Card {
            title: title(&item, kind).to_string(),
            about: cut(&item.title, ABOUT_CHARS),
            question,
            declines: turns_down(kind).is_some(),
            new: item.created_at.timestamp() >= since,
            id: item.id,
        });
        if out.len() == MOST_CARDS {
            break;
        }
    }
    Ok(out)
}

fn mark_of(cards: &[Card]) -> String {
    let mut hasher = DefaultHasher::new();
    json!(cards).to_string().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AskCards {
    /// The mark of the last answer, so the next one comes when something is different.
    #[serde(default)]
    mark: String,
    #[serde(default)]
    wait_secs: u64,
}

/// `POST /api/talk/{id}/cards`: what waits for the owner, once it is not what `mark` was given for.
pub(crate) async fn cards_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(ask): Json<AskCards>,
) -> Result<impl IntoResponse, ApiError> {
    let wait = Duration::from_secs(ask.wait_secs);
    let (cards, mark) = wait_for_cards(&state, &id, &ask.mark, wait).await?;
    Ok(Json(json!({ "cards": cards, "mark": mark })))
}

/// What waits and its mark, as soon as that is not `mark`, or after `wait`.
pub(super) async fn wait_for_cards(
    state: &WsState,
    id: &str,
    mark: &str,
    wait: Duration,
) -> Result<(Vec<Card>, String), ApiError> {
    let since = going_on(state, id)?.started_at;
    let mut changes = state.db.changes();
    let until = tokio::time::Instant::now() + wait.min(super::LONGEST_WAIT);
    loop {
        let cards = cards(state, since)?;
        let now = mark_of(&cards);
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        if now != mark || left.is_zero() {
            return Ok((cards, now));
        }
        changes.wait(left).await;
    }
}

/// The question behind `card`, still waiting, when a spoken answer to it counts.
fn open_question(state: &WsState, card: &str) -> Result<(Ask, AskQuestion), ApiError> {
    let ask = ask_of(state, card)?.ok_or_else(ApiError::not_found)?;
    let question = spoken_question(&ask)
        .ok_or_else(|| ApiError::Forbidden("that one is answered on its card".into()))?;
    Ok((ask, question))
}

async fn send_answer(
    state: &Arc<WsState>,
    ask: &Ask,
    question: &AskQuestion,
    entry: Value,
) -> Result<(), ApiError> {
    crate::owner_seen::note(state, "answer", hq_db::owner_presence::KIND_ANSWER);
    crate::ask_api::answer(state, &ask.id, &json!({ &question.id: entry })).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnswerCard {
    card: String,
    line: i64,
}

/// `POST /api/talk/{id}/answer`: answers a question with a line of the owner's.
pub(crate) async fn answer_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(sent): Json<AnswerCard>,
) -> Result<impl IntoResponse, ApiError> {
    answer(&state, &id, &sent.card, sent.line).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The option their words pick, or the words themselves when they say something else.
pub(super) async fn answer(
    state: &Arc<WsState>,
    id: &str,
    card: &str,
    line: i64,
) -> Result<(), ApiError> {
    going_on(state, id)?;
    let lines = state.db.with_conn(|c| talks::lines(c, id))?;
    let said = lines
        .into_iter()
        .find(|l| l.n == line && l.who == talks::OWNER)
        .ok_or_else(|| ApiError::bad_request("that is not a line of the owner's"))?
        .text;
    let (ask, question) = open_question(state, card)?;
    let entry = match pick(&said, &choices(&question)) {
        Some(at) => json!({ "options": [question.options[at].id] }),
        None => json!({ "other": said }),
    };
    send_answer(state, &ask, &question, entry).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PickOption {
    card: String,
    option: String,
}

/// `POST /api/talk/{id}/pick`: answers a question with the option the owner pressed.
pub(crate) async fn pick_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(sent): Json<PickOption>,
) -> Result<impl IntoResponse, ApiError> {
    pick_option(&state, &id, &sent.card, &sent.option).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn pick_option(
    state: &Arc<WsState>,
    id: &str,
    card: &str,
    option: &str,
) -> Result<(), ApiError> {
    going_on(state, id)?;
    let (ask, question) = open_question(state, card)?;
    send_answer(state, &ask, &question, json!({ "options": [option] })).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeclineCard {
    card: String,
}

/// `POST /api/talk/{id}/decline`: turns down something that waits.
pub(crate) async fn decline_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(sent): Json<DeclineCard>,
) -> Result<impl IntoResponse, ApiError> {
    decline(&state, &id, &sent.card).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Goes the way a tap on Decline goes, so whoever asked is told the same.
pub(super) async fn decline(state: &Arc<WsState>, id: &str, card: &str) -> Result<(), ApiError> {
    going_on(state, id)?;
    let (_, kind) = waiting_items(state)?
        .into_iter()
        .find(|(item, _)| item.id == card)
        .ok_or_else(ApiError::not_found)?;
    let action = turns_down(kind)
        .ok_or_else(|| ApiError::Forbidden("that one is answered on its card".into()))?;
    let no = NotificationActionRequest {
        action: action.to_string(),
        starter: None,
        minutes: None,
        until: None,
        from: None,
        note: None,
    };
    let done =
        notification_action_handler(State(state.clone()), AxumPath(card.to_string()), Json(no))
            .await;
    if !done.status().is_success() {
        return Err(ApiError::Conflict("HQ could not turn that down".into()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "cards_tests.rs"]
mod tests;
