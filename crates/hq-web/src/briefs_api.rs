//! The owner's side of the daily briefs (`docs/BRIEFS.md`): the live card, and what Got it, Snooze,
//! Skip today, Undo, Start and Tomorrow morning do.
//!
//! Owner-only. A brief is made by the daemon from device facts; nothing here or in a tool lets a
//! model write one, and `kickoff` only hands the app a fixed sentence naming task ids, which the
//! app sends as the owner's own chat message, so the job card and its Allow still appear. A test
//! below fails if a tool, the agent or the MCP gateway names this module.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, Utc};
use hq_core::briefs::{self, Brief};
use hq_db::briefs::{self as store, Stored};
use hq_db::value_items::answer_by_id;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// A snooze with no time given, and the longest one.
const DEFAULT_SNOOZE_HOURS: i64 = 3;
const LONGEST_SNOOZE_HOURS: i64 = 24;

/// The card as the apps draw it: a row the owner already moved to tomorrow or crossed off is gone
/// at once, and a card left with nothing is no card.
fn shown(mut s: Stored, hidden: &BTreeSet<String>, parkable_now: usize) -> Option<Stored> {
    let brief = s.brief.as_mut()?;
    for g in &mut brief.groups {
        g.rows.retain(|r| {
            r.start.as_ref().is_none_or(|t| !hidden.contains(t))
                // A cleanup row is gone once its tasks are, however the owner got them out of the way.
                && !(r.act.as_deref() == Some(briefs::ACT_PARK_STALE)
                    && parkable_now < briefs::STALE_PARK_MIN)
        });
    }
    brief.groups.retain(|g| !g.rows.is_empty());
    brief.suggestions = brief
        .groups
        .iter()
        .flat_map(|g| g.rows.iter())
        .filter(|r| r.start.is_some())
        .count();
    (!brief.groups.is_empty()).then_some(s)
}

fn view(s: &Stored) -> Value {
    json!({
        "id": s.id,
        "slot": s.slot.as_str(),
        "title": s.slot.title(),
        "day": s.day,
        "state": s.state,
        "built_at": s.built_at,
        "snooze_until": s.snooze_until,
        "brief": s.brief,
    })
}

/// `GET /api/briefs/current`: the card to show now, or `null`.
pub(crate) async fn current_handler(State(state): State<Arc<WsState>>) -> Response {
    let now = Utc::now();
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        let (today, _) = hq_tools::briefs::local_clock(&db, now);
        // The day's summary is a chat message then, so there is no card to show.
        if hq_db::owner_prefs::three_moments(&db) {
            return Ok(None);
        }
        let today = today.format("%Y-%m-%d").to_string();
        let found = store::current(&db, &today, now.timestamp())?;
        let mut hidden = store::dismissed(&db, now.timestamp())?;
        hidden.extend(store::carried_past(&db, &today)?);
        // Read only when the card carries the park row, so a card without one costs no query.
        let has_park = found
            .as_ref()
            .and_then(|s| s.brief.as_ref())
            .is_some_and(|b| {
                b.groups
                    .iter()
                    .flat_map(|g| &g.rows)
                    .any(|r| r.act.as_deref() == Some(briefs::ACT_PARK_STALE))
            });
        let parkable_now = if has_park {
            hq_tools::briefs::parkable_count(&db)
        } else {
            usize::MAX
        };
        Ok(found.and_then(|s| shown(s, &hidden, parkable_now)))
    })
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))
    .and_then(|r| r);
    match res {
        Ok(found) => Json(json!({ "brief": found.as_ref().map(view) })).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// The brief behind `id`, or the error the route should return.
async fn open(state: &Arc<WsState>, id: &str) -> Result<Stored, ApiError> {
    let db = state.db.clone();
    let id = id.to_string();
    let found = tokio::task::spawn_blocking(move || store::get(&db, &id))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::from)?;
    match found {
        Some(s) if s.brief.is_some() => Ok(s),
        _ => Err(ApiError::not_found()),
    }
}

/// The inbox item beside a brief is only a pointer: answering the card answers it too, so the two
/// never disagree. A failure here changes nothing the owner sees on the card.
fn answer_item(state: &WsState, s: &Stored, outcome: &str) {
    if let Some(item) = &s.item_id
        && let Err(e) = answer_by_id(&state.db, item, outcome)
    {
        tracing::debug!(brief = %s.id, error = %e, "briefs: the inbox item was not answered");
    }
}

async fn act(
    state: &Arc<WsState>,
    id: &str,
    to: &'static str,
    until: Option<i64>,
    outcome: &'static str,
) -> Response {
    let s = match open(state, id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let (db, bid) = (state.db.clone(), s.id.clone());
    let now = Utc::now().timestamp();
    let done = tokio::task::spawn_blocking(move || store::act(&db, &bid, to, until, now)).await;
    match done {
        Ok(Ok(true)) => {
            answer_item(state, &s, outcome);
            state.announce_change("briefs");
            Json(json!({ "ok": true, "state": to, "undo": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::Conflict("This brief has ended.".to_string()).into_response(),
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/briefs/{id}/ack`: Got it.
pub(crate) async fn ack_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    act(&state, &id, store::ACKED, None, "approved").await
}

/// `POST /api/briefs/{id}/skip`: not today. Later briefs of the day stay quiet.
pub(crate) async fn skip_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    act(&state, &id, store::SKIPPED, None, "dismissed").await
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnoozeBody {
    /// Unix seconds. Default three hours on, at most a day.
    until: Option<i64>,
}

/// `POST /api/briefs/{id}/snooze`.
pub(crate) async fn snooze_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<SnoozeBody>>,
) -> Response {
    let now = Utc::now();
    let wanted = body.and_then(|b| b.0.until);
    let until = wanted
        .unwrap_or_else(|| (now + Duration::hours(DEFAULT_SNOOZE_HOURS)).timestamp())
        .clamp(
            now.timestamp() + 60,
            (now + Duration::hours(LONGEST_SNOOZE_HOURS)).timestamp(),
        );
    // The inbox item stays as it is while the brief is away; it answers when the card is handled.
    let s = match open(&state, &id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let (db, bid) = (state.db.clone(), s.id.clone());
    let done = tokio::task::spawn_blocking(move || {
        store::act(&db, &bid, store::SNOOZED, Some(until), now.timestamp())
    })
    .await;
    match done {
        Ok(Ok(true)) => {
            state.announce_change("briefs");
            Json(json!({ "ok": true, "state": store::SNOOZED, "until": until, "undo": true }))
                .into_response()
        }
        Ok(Ok(false)) => ApiError::Conflict("This brief has ended.".to_string()).into_response(),
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/briefs/{id}/undo`: back to how it was before the last tap.
pub(crate) async fn undo_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let s = match open(&state, &id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let (db, bid) = (state.db.clone(), s.id.clone());
    match tokio::task::spawn_blocking(move || store::undo(&db, &bid)).await {
        Ok(Ok(true)) => {
            state.announce_change("briefs");
            Json(json!({ "ok": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::Conflict("There is nothing to undo on this brief.".to_string())
            .into_response(),
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// The task ids a brief offers to start, in order.
fn offered(brief: &Brief) -> Vec<String> {
    brief
        .groups
        .iter()
        .flat_map(|g| g.rows.iter())
        .filter_map(|r| r.start.clone())
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KickoffBody {
    /// The tasks to start: one tapped row, or every offered one.
    ids: Vec<String>,
}

/// `POST /api/briefs/{id}/kickoff`: checks again that every task is still ready and a helper could
/// take it, then returns the one sentence the app sends in the owner's chat. Starts nothing: the
/// chat's job card, and the owner's Allow on it, do.
pub(crate) async fn kickoff_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<KickoffBody>,
) -> Response {
    let s = match open(&state, &id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let allowed = s.brief.as_ref().map(offered).unwrap_or_default();
    let mut ids = body.ids;
    ids.dedup();
    if ids.is_empty() || !ids.iter().all(|i| allowed.contains(i)) {
        return ApiError::bad_request("Those tasks are not on this brief.").into_response();
    }
    // An evening kickoff asks for a card that runs until 07:00 owner-local, so the night is not cut
    // short at about 02:30 by the 8 hour default. It is the same proposal: the card shows its time
    // and the owner taps Allow.
    let window = {
        let db = state.db.clone();
        let slot = s.slot;
        tokio::task::spawn_blocking(move || {
            let (_, minute) = hq_tools::briefs::local_clock(&db, Utc::now());
            briefs::overnight_minutes(slot, minute)
        })
        .await
        .unwrap_or(None)
    };
    let Some(prompt) = briefs::kickoff_prompt_until(&ids, window) else {
        return ApiError::bad_request("Those tasks cannot be started from a brief.")
            .into_response();
    };
    let config = state.hq_config.as_deref().cloned().unwrap_or_default();
    let db = state.db.clone();
    let check_ids = ids.clone();
    let checked = tokio::task::spawn_blocking(move || {
        hq_tools::briefs::recheck(&db, &config, Utc::now(), &check_ids)
    })
    .await;
    match checked {
        Ok(Ok(())) => {
            // Handled: the card is answered, and a task carried to this morning is no longer carried.
            let (db, bid) = (state.db.clone(), s.id.clone());
            let now = Utc::now().timestamp();
            let drop_ids = ids.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = store::act(&db, &bid, store::ACKED, None, now);
                for t in &drop_ids {
                    let _ = store::carry_remove(&db, t);
                }
            })
            .await;
            answer_item(&state, &s, "approved");
            state.announce_change("briefs");
            Json(json!({ "ok": true, "prompt": prompt, "ids": ids })).into_response()
        }
        Ok(Err(why)) => Json(json!({ "ok": false, "refused": why })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RowActBody {
    /// The row's own action name, one of [`briefs::ACTIONS`].
    act: String,
}

/// `POST /api/briefs/{id}/row-act`: the one tap a row offers besides opening it. Today only
/// `park_stale`, which puts the in-progress tasks nobody holds back to `to_do`. The brief must
/// carry a row with that action, so a stale card or a made-up name does nothing.
pub(crate) async fn row_act_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<RowActBody>,
) -> Response {
    let s = match open(&state, &id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let on_card = briefs::ACTIONS.contains(&body.act.as_str())
        && s.brief.as_ref().is_some_and(|b| {
            b.groups
                .iter()
                .flat_map(|g| &g.rows)
                .any(|r| r.act.as_deref() == Some(body.act.as_str()))
        });
    if !on_card {
        return ApiError::bad_request("That action is not on this brief.").into_response();
    }
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || hq_tools::briefs::park_stale(&db)).await {
        Ok(Ok(out)) => {
            state.announce_change("briefs");
            state.announce_change("tasks");
            Json(json!({ "ok": true, "parked": out.parked.len(), "failed": out.failed.len() }))
                .into_response()
        }
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SuggestionBody {
    task: String,
    /// `defer` (tomorrow morning), `dismiss` (keep it off for three days) or `restore` (undo
    /// either).
    action: String,
}

/// `POST /api/briefs/{id}/suggestion`: what the two small choices on an overnight row do.
pub(crate) async fn suggestion_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<SuggestionBody>,
) -> Response {
    let s = match open(&state, &id).await {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    if !s
        .brief
        .as_ref()
        .map(offered)
        .unwrap_or_default()
        .contains(&body.task)
    {
        return ApiError::bad_request("That task is not on this brief.").into_response();
    }
    let db = state.db.clone();
    let now = Utc::now();
    let (task, action) = (body.task, body.action);
    let done = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
        match action.as_str() {
            "defer" => {
                // A carry leads the brief of any later day, so today's date is enough.
                let (today, _) = hq_tools::briefs::local_clock(&db, now);
                store::carry_add(&db, &task, &today.format("%Y-%m-%d").to_string())?;
                Ok(true)
            }
            "dismiss" => {
                store::dismiss_suggestion(&db, &task, now.timestamp())?;
                Ok(true)
            }
            "restore" => {
                store::undismiss_suggestion(&db, &task)?;
                store::carry_remove(&db, &task)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    })
    .await;
    match done {
        Ok(Ok(true)) => {
            state.announce_change("briefs");
            Json(json!({ "ok": true, "undo": true })).into_response()
        }
        Ok(Ok(false)) => ApiError::bad_request("Unknown choice.").into_response(),
        Ok(Err(e)) => ApiError::from(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// Runs before an answer on an inbox item is recorded. If the item points at a brief, any answer
/// counts as handling it, so the card and the inbox never disagree.
pub(crate) async fn before_answer(state: &WsState, val_id: &str, action: &str) {
    if !matches!(action, "approve" | "engage" | "dismiss" | "reject") {
        return;
    }
    let (db, item) = (state.db.clone(), val_id.to_string());
    let now = Utc::now().timestamp();
    let changed = tokio::task::spawn_blocking(move || match store::by_item(&db, &item) {
        Ok(Some(s)) if s.state == store::NEW => {
            store::act(&db, &s.id, store::ACKED, None, now).unwrap_or(false)
        }
        _ => false,
    })
    .await
    .unwrap_or(false);
    if changed {
        state.announce_change("briefs");
    }
}

#[cfg(test)]
mod tests;
