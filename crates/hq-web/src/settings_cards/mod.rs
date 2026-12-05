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
use hq_core::settings_cards::{Applied, Card, CardView, Change, Home};
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

mod model;
#[cfg(test)]
mod tests;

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
    }
}

async fn apply_to(state: &WsState, card: Card, change: Change) -> Result<Applied, Refusal> {
    match card {
        Card::Model => model::apply(state, change).await,
    }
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
) -> Result<Json<Applied>, Response> {
    let card = server_card(&id).map_err(IntoResponse::into_response)?;
    apply_to(&state, card, change)
        .await
        .map(Json)
        .map_err(IntoResponse::into_response)
}
