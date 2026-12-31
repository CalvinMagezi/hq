//! `ask_owner` in the Inbox: the card the apps draw (`metadata.ask`), the owner's answer and snooze
//! routes, and the words the resume turn gets (`docs/security/OWNER_APPROVAL.md`, "ask_owner").
//!
//! The owner's own device sends the answer; nothing a model can call reaches these routes. The
//! answer is checked against the questions as asked and stored with the card's signed approval, so
//! the parked call resumes through `owner_resume` exactly as an approved call does. An answer
//! approves no other call: no gate reads an `ask_owner` key.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::response::{IntoResponse, Response};
use hq_core::ask::{self, Answers, AskQuestion, DefaultAfter, Risk};
use hq_db::owner_asks::{self, Ask, AskState};
use hq_db::value_items::{self, Answered};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// What a waiting ask offers: pick, set aside until later, or dismiss without answering.
pub(crate) const WAITING_ACTIONS: [&str; 3] = ["ask_answer", "snooze", "dismiss"];
const DEFAULT_SNOOZE_MINUTES: i64 = 240;
const LONGEST_SNOOZE_MINUTES: i64 = 24 * 60;

fn parse<T: serde::de::DeserializeOwned + Default>(json: Option<&str>) -> T {
    json.and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default()
}

/// The status the apps show: `pending` (waiting inside a turn), `parked` (the turn ended and the
/// owner's answer will start a new one), `snoozed`, `answered`, `declined` or `expired`.
fn status_word(ask: &Ask, state: AskState, parked: bool, now: i64) -> &'static str {
    match state {
        AskState::Answered => "answered",
        AskState::Declined => "declined",
        AskState::Expired => "expired",
        AskState::Waiting if ask.snoozed_until.is_some_and(|at| at > now) => "snoozed",
        AskState::Waiting if parked => "parked",
        AskState::Waiting => "pending",
    }
}

/// A question as the apps get it: the sign-in facts are sent once, as `ask.sign_in`.
fn without_sign_in(q: &AskQuestion) -> AskQuestion {
    AskQuestion {
        sign_in: None,
        ..q.clone()
    }
}

/// `metadata.ask` of an Inbox item.
///
/// `nudge` is how often the pulse has put the waiting questions to the owner again (try 2 or 3, and
/// whether it was the last call): the phone's background notifier polls the list, so the card
/// carries the state and the phone posts its notice again when the try number rises.
pub(crate) fn card(
    ask: &Ask,
    state: AskState,
    parked: bool,
    now: i64,
    nudge: Option<(u32, bool)>,
) -> Value {
    let questions: Vec<AskQuestion> = parse(Some(&ask.questions_json));
    let risk = Risk::parse(&ask.risk).unwrap_or(Risk::R2);
    let mut v = json!({
        "ask_id": ask.id,
        "title": ask.title,
        "context": ask.context,
        "urgency": ask.urgency,
        "risk": ask.risk,
        "status": status_word(ask, state, parked, now),
        "questions": questions.iter().map(without_sign_in).collect::<Vec<_>>(),
    });
    let put = |v: &mut Value, key: &str, val: Option<Value>| {
        if let Some(val) = val {
            v[key] = val;
        }
    };
    put(&mut v, "task_id", ask.task_id.clone().map(Value::from));
    put(
        &mut v,
        "initiative_id",
        ask.initiative_id.clone().map(Value::from),
    );
    put(&mut v, "confidence", ask.confidence.map(Value::from));
    put(
        &mut v,
        "sign_in",
        questions
            .first()
            .and_then(|q| q.sign_in.as_ref())
            // A settled card has no use for the number.
            .map(|s| match state {
                AskState::Waiting => json!(s),
                _ => json!({ "site": s.site }),
            }),
    );
    put(
        &mut v,
        "default_after",
        ask.default_after_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<DefaultAfter>(j).ok())
            .map(|d| json!(d)),
    );
    if state == AskState::Waiting {
        put(
            &mut v,
            "snoozed_until",
            ask.snoozed_until.filter(|at| *at > now).map(Value::from),
        );
        put(&mut v, "quick", ask::quick(&questions, risk));
        if ask.snoozed_until.is_none_or(|at| at <= now) {
            put(
                &mut v,
                "nudge",
                nudge.map(|(try_n, last)| json!({ "try": try_n, "last": last })),
            );
        }
    }
    if state == AskState::Answered {
        let answers: Answers = parse(ask.answers_json.as_deref());
        v["answers"] = json!(answers);
    }
    v
}

/// The tier and fixed words of the watch and the notification line, from the ask's risk. Never the
/// ask's own text: a model wrote that.
pub(crate) fn notice(ask: &Ask) -> Value {
    let tier = Risk::parse(&ask.risk).unwrap_or(Risk::R2);
    json!({
        "label": "HQ has a question",
        "tier": tier.as_str(),
        "wrist": { "line": "HQ has a question. Open HQ to answer.", "approve": false },
    })
}

/// What an Inbox row shows for an ask: `metadata.ask`, the watch's fixed words and the buttons.
pub(crate) struct RowView {
    pub(crate) card: Value,
    pub(crate) notice: Option<Value>,
    pub(crate) actions: Option<Vec<String>>,
}

/// The ask behind an Inbox row, from the row's own state. `None` for every other item, and for a
/// question from before `ask_owner`, which keeps the plain approve and reject buttons.
pub(crate) fn row_view(
    conn: &rusqlite::Connection,
    item_id: &str,
    item_state: &str,
) -> Option<RowView> {
    let (ask, parked) = owner_asks::view_by_item(conn, item_id).ok().flatten()?;
    let now = chrono::Utc::now().timestamp();
    let item_state = hq_core::types::ValueState::from_str(item_state)?;
    let engagement = (item_state == hq_core::types::ValueState::Engaged).then_some("approved");
    let state = owner_asks::state_of(&ask, item_state, engagement, None, now);
    let waiting = state == AskState::Waiting;
    Some(RowView {
        card: card(
            &ask,
            state,
            parked,
            now,
            waiting.then(|| hq_db::pulse::ask_nudge(conn)).flatten(),
        ),
        notice: waiting.then(|| notice(&ask)),
        actions: waiting.then(|| WAITING_ACTIONS.iter().map(|a| a.to_string()).collect()),
    })
}

/// An ask's card is answered by its own route: approving or rejecting it as a plain request would
/// record an approval with no choice behind it. Dismissing stays allowed.
pub(crate) fn guard(db: &hq_db::Database, val_id: &str, action: &str) -> Result<(), ApiError> {
    if matches!(action, "dismiss" | "reject") {
        return Ok(());
    }
    let is_ask = db
        .with_conn(|c| owner_asks::view_by_item(c, val_id))
        .ok()
        .flatten()
        .is_some();
    if is_ask {
        return Err(ApiError::bad_request(
            "answer an ask with its own answer button; it needs a choice",
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(crate) struct AnswerBody {
    pub(crate) answers: Value,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SnoozeBody {
    #[serde(default)]
    pub(crate) minutes: Option<i64>,
}

fn settled(state: AskState) -> ApiError {
    ApiError::Conflict(
        match state {
            AskState::Answered => "This question was already answered.",
            AskState::Declined => "This question was dismissed.",
            AskState::Expired => "This question has lapsed.",
            AskState::Waiting => "This question could not be answered just now.",
        }
        .to_string(),
    )
}

fn open_ask(db: &hq_db::Database, ask_id: &str, now: i64) -> Result<Ask, ApiError> {
    let ask = owner_asks::get(db, ask_id)
        .map_err(ApiError::internal)?
        .ok_or_else(ApiError::not_found)?;
    match owner_asks::state(db, &ask, now).map_err(ApiError::internal)? {
        AskState::Waiting => Ok(ask),
        other => Err(settled(other)),
    }
}

fn told(state: &WsState, ask: &Ask, action: &str, new_state: &str) {
    if let Some(item) = &ask.item_id {
        state.broadcast(
            &json!({
                "type": "notification:resolved",
                "id": format!("val_{item}"),
                "action": action,
                "new_state": new_state,
            })
            .to_string(),
        );
    }
    crate::notifications_api::announce_inbox(state);
}

/// `POST /api/asks/{ask_id}/answer`: the owner's choices, one entry per question.
pub(crate) async fn answer_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(ask_id): AxumPath<String>,
    Json(body): Json<AnswerBody>,
) -> Response {
    crate::owner_seen::note(&state, "answer", hq_db::owner_presence::KIND_ANSWER);
    match answer(&state, &ask_id, &body.answers).await {
        Ok(extra) => {
            let mut v = json!({ "ok": true, "status": "answered" });
            // A brief's own question may hand back what it did or the one sentence to send.
            if let (Some(Value::Object(add)), Some(obj)) = (extra, v.as_object_mut()) {
                obj.extend(add);
            }
            Json(v).into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub(crate) async fn answer(
    state: &WsState,
    ask_id: &str,
    raw: &Value,
) -> Result<Option<Value>, ApiError> {
    let now = chrono::Utc::now().timestamp();
    let ask = open_ask(&state.db, ask_id, now)?;
    let questions: Vec<AskQuestion> = parse(Some(&ask.questions_json));
    let valid = ask::validate_answers(&questions, raw).map_err(ApiError::bad_request)?;
    let stored = serde_json::to_string(&valid).map_err(ApiError::internal)?;
    if !owner_asks::record_answers(&state.db, ask_id, &stored, now).map_err(ApiError::internal)? {
        return Err(settled(AskState::Answered));
    }
    let item = ask.item_id.clone().unwrap_or_default();
    let signed = value_items::answer_by_id(&state.db, &item, "approved");
    match signed {
        Ok(Answered::Recorded | Answered::AlreadySo) => {}
        Ok(Answered::Settled(_)) => {
            let _ = owner_asks::clear_answers(&state.db, ask_id);
            return Err(settled(AskState::Declined));
        }
        Ok(Answered::NotFound) => {
            let _ = owner_asks::clear_answers(&state.db, ask_id);
            return Err(ApiError::not_found());
        }
        Err(e) => {
            let _ = owner_asks::clear_answers(&state.db, ask_id);
            return Err(ApiError::internal(e));
        }
    }
    // A call waiting inside its turn goes on now; a parked one starts its resume turn now.
    hq_agent::governance::ring_answer_bell();
    crate::owner_resume::look_now();
    told(state, &ask, "ask_answer", "approved");
    if let Some(out) = crate::goal_asks::after_answer(state, &ask, &valid).await {
        return Ok(Some(out));
    }
    if let Some(out) = crate::helper_asks::after_answer(state, &ask, &valid).await {
        return Ok(Some(out));
    }
    Ok(crate::brief_asks::after_answer(state, &ask, &valid).await)
}

/// `POST /api/asks/{ask_id}/snooze`: sets the ask aside for a while. It stays open and unanswered.
pub(crate) async fn snooze_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(ask_id): AxumPath<String>,
    body: Option<Json<SnoozeBody>>,
) -> Response {
    crate::owner_seen::note(&state, "answer", hq_db::owner_presence::KIND_ANSWER);
    let minutes = body
        .and_then(|Json(b)| b.minutes)
        .unwrap_or(DEFAULT_SNOOZE_MINUTES)
        .clamp(1, LONGEST_SNOOZE_MINUTES);
    let now = chrono::Utc::now().timestamp();
    let until = now + minutes * 60;
    let result = open_ask(&state.db, &ask_id, now).and_then(|ask| {
        if owner_asks::snooze(&state.db, &ask_id, until).map_err(ApiError::internal)? {
            Ok(ask)
        } else {
            Err(settled(AskState::Answered))
        }
    });
    match result {
        Ok(ask) => {
            told(&state, &ask, "snooze", "pending");
            Json(json!({ "ok": true, "status": "snoozed", "snoozed_until": until })).into_response()
        }
        Err(e) => e.into_response(),
    }
}

/// What the resume turn is told about one ask, or `None` when the row is gone. `answered` is
/// whether the owner chose; the owner's typed words are quoted as theirs.
pub(crate) fn resume_text(db: &hq_db::Database, dedup_key: &str, answered: bool) -> Option<String> {
    let ask = owner_asks::get_by_key(db, dedup_key).ok().flatten()?;
    let head = format!("\"{}\" (ask {})", ask.title, ask.id);
    if !answered || ask.answers_json.is_none() {
        return Some(format!(
            "- {head}: dismissed without an answer. Do not ask it again in other words."
        ));
    }
    let questions: Vec<AskQuestion> = parse(Some(&ask.questions_json));
    let answers: Answers = parse(ask.answers_json.as_deref());
    let by_default = db
        .with_conn(|c| hq_db::pulse::default_taken(c, &ask.id))
        .unwrap_or(false);
    if by_default {
        return Some(format!(
            "- {head}: the owner did not answer after three tries, so HQ took the default it \
             had named (reversible by design). This is HQ's own choice, not the owner's:\n{}\n\
             Carry on with it, and say plainly in your next reply to the owner that you chose it \
             and how to change it.",
            ask::answers_text(&questions, &answers)
        ));
    }
    Some(format!(
        "- {head} was answered:\n{}",
        ask::answers_text(&questions, &answers)
    ))
}

/// Whether the owner answered a sign-in card with "Try again". Only HQ can mark a question as a
/// sign-in, so a question the model wrote never counts.
pub(crate) fn asks_for_a_new_sign_in(db: &hq_db::Database, dedup_key: &str) -> bool {
    let Ok(Some(ask)) = owner_asks::get_by_key(db, dedup_key) else {
        return false;
    };
    let questions: Vec<AskQuestion> = parse(Some(&ask.questions_json));
    let answers: Answers = parse(ask.answers_json.as_deref());
    questions.iter().any(|q| {
        q.sign_in.is_some()
            && answers
                .get(&q.id)
                .is_some_and(|a| a.options.iter().any(|o| o == ask::SIGN_IN_AGAIN))
    })
}

#[cfg(test)]
mod tests;
