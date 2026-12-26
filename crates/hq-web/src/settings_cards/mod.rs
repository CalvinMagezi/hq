//! Settings cards: `GET /api/settings/cards/{id}` describes a card with the value in force right
//! now, and `POST /api/settings/cards/{id}` makes one change from it (`docs/SETTINGS_CARDS.md`).
//!
//! These are owner routes behind the same sign-in as the Settings pages, and no tool a model can
//! call reaches them: the owner's tap on a card is the approval, so the change needs no second
//! card. Each card is one module here that builds its rows from HQ's own state (never from
//! anything a model said) and applies one row to one value it checked itself.
//!
//! A change may carry `expect`, what the card believed the row held. If the row has moved on, the
//! answer is 409 with the card read again, and nothing was written. That is what keeps an old
//! card, or an Undo from long ago, from overwriting a newer choice.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hq_core::settings_cards::{Applied, Card, CardView, Change, Home, Undo};
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

mod briefs;
mod changes;
mod memory;
mod model;
mod notifications;
mod rows;
mod rules;
mod spending;
mod switches;
#[cfg(test)]
mod tests;
mod topics;

/// Two changes at once would each edit the same file or table from the same starting point.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Why a change was not made.
pub(super) enum Refusal {
    /// The row is not on this card.
    UnknownRow,
    /// The value is not one the row accepts.
    BadValue(String),
    /// The row no longer holds what the card said; here is the card as it is now.
    Changed(Box<CardView>),
    /// The change was tried and failed.
    Failed(String),
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self {
            Refusal::UnknownRow => {
                ApiError::bad_request("that is not a row of this card").into_response()
            }
            Refusal::BadValue(why) => ApiError::bad_request(why).into_response(),
            Refusal::Failed(why) => ApiError::bad_request(why).into_response(),
            Refusal::Changed(card) => (
                StatusCode::CONFLICT,
                Json(json!({ "error": "changed", "card": card })),
            )
                .into_response(),
        }
    }
}

/// The server's side of a card: `None` for a card the phone holds itself.
async fn view_of(state: &WsState, card: Card) -> Option<CardView> {
    match card {
        Card::Model => Some(model::view(state).await),
        Card::Switches => Some(switches::view(state)),
        Card::Memory => Some(memory::view(state)),
        Card::Topics => Some(topics::view(state)),
        Card::Notifications => Some(notifications::view(state)),
        Card::Briefs => Some(briefs::view(state)),
        Card::Spending => Some(spending::view(state)),
        // The app draws these (`Home::Device`); the card routes have no side of them.
        Card::Calendar | Card::Signature => None,
    }
}

async fn apply_to(state: &WsState, card: Card, change: Change) -> Result<Applied, Refusal> {
    let _one = ONE_AT_A_TIME.lock().await;
    let write: fn(&WsState, &str, &Value) -> Result<(), String> = match card {
        Card::Model => return model::apply(state, change).await,
        Card::Switches => switches::write,
        Card::Memory => memory::write,
        Card::Topics => topics::write,
        Card::Notifications => notifications::write,
        Card::Briefs => briefs::write,
        Card::Spending => spending::write,
        Card::Calendar | Card::Signature => return Err(Refusal::UnknownRow),
    };
    apply_row(state, card, change, write).await
}

/// One row, one value: the engine every card but the model shares. The row must be on the card, the
/// value one its control accepts and `expect` (when sent) what the row holds now. After the write
/// the card is read again, and a value that did not take is an error, not a success: a switch the
/// config file forces on says so instead of looking off.
async fn apply_row(
    state: &WsState,
    card: Card,
    change: Change,
    write: fn(&WsState, &str, &Value) -> Result<(), String>,
) -> Result<Applied, Refusal> {
    let before = view_of(state, card).await.ok_or(Refusal::UnknownRow)?;
    let row = before.row(&change.key).ok_or(Refusal::UnknownRow)?.clone();
    if !row.control.accepts(&change.value) {
        return Err(Refusal::BadValue(format!(
            "that is not a choice for {}",
            row.label
        )));
    }
    if change.expect.as_ref().is_some_and(|e| *e != row.value) {
        return Err(Refusal::Changed(Box::new(before)));
    }
    if row.value == change.value {
        return Ok(Applied {
            summary: rows::summary(&row, &row.value),
            card: before,
            undo: None,
        });
    }
    write(state, &change.key, &change.value).map_err(Refusal::Failed)?;
    state.announce_change(crate::CHANGE_SETTINGS);
    let after = view_of(state, card).await.ok_or(Refusal::UnknownRow)?;
    let read = after.row(&change.key).map(|r| &r.value);
    if !read.is_some_and(|r| took(card, &change.key, &change.value, r)) {
        return Err(Refusal::Failed(format!(
            "{} did not change. It may be set in the config file, which wins.",
            row.label
        )));
    }
    // What the row reads now, which is what the Undo must find still there (a pause reads
    // "paused", whichever length was picked).
    let now = after
        .row(&change.key)
        .map(|r| r.value.clone())
        .unwrap_or_default();
    Ok(Applied {
        summary: rows::summary(&row, &change.value),
        card: after,
        // A lowered limit has no Undo: putting it back would be a raise (see `spending`).
        undo: undoable(&change.key, &row.value, now).filter(|_| card != Card::Spending),
    })
}

/// Whether a row that now reads `read` took the value asked for. Equal, except a pause: it is asked
/// for a length and reads "paused" while it runs.
fn took(card: Card, key: &str, wanted: &Value, read: &Value) -> bool {
    if card == Card::Notifications && key == "pause" && wanted.as_str() != Some("off") {
        return read.as_str() == Some("paused");
    }
    wanted == read
}

/// What puts a change back. A value that no row option can name again (a pause that was running)
/// has no Undo.
fn undoable(key: &str, old: &Value, now: Value) -> Option<Undo> {
    (old.as_str() != Some("paused")).then(|| Undo {
        key: key.to_string(),
        value: old.clone(),
        expect: now,
    })
}

fn server_card(id: &str) -> Result<Card, ApiError> {
    match Card::from_id(id) {
        Some(c) if c.home() == Home::Server => Ok(c),
        // A card the phone holds has no server side; to the server it does not exist.
        _ => Err(ApiError::not_found()),
    }
}

/// `GET /api/settings/cards/{id}`.
pub(crate) async fn view_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Result<Json<CardView>, ApiError> {
    let card = server_card(&id)?;
    view_of(&state, card)
        .await
        .map(Json)
        .ok_or_else(ApiError::not_found)
}

/// `POST /api/settings/cards/{id}` with `{ "key", "value", "expect"? }`.
pub(crate) async fn change_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(change): Json<Change>,
) -> Response {
    let card = match server_card(&id) {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match apply_to(&state, card, change).await {
        Ok(applied) => Json(applied).into_response(),
        Err(refusal) => refusal.into_response(),
    }
}
