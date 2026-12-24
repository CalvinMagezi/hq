//! The pulse and `ask_owner` cards: repeating a question that nobody has answered, and answering
//! it with its reversible default after three tries.
//!
//! The card's own push was try 1 (`hq_web::web_push`). Tries 2 and 3 are the same question again,
//! in fixed words: a socket frame the phone turns into its notice, and one web push. Nothing new
//! is written to the chat or the Inbox. A default is never a guess: only an R0 ask with one
//! single-choice question whose `default_after` option still exists (`hq_db::pulse::default_of`),
//! answered through the owner's own answer path, with a ledger row first so the resume turn is
//! told that HQ chose, not the owner.

use std::sync::Arc;

use hq_db::pulse as store;
use serde_json::json;

use crate::WsState;

/// Frame the phone and the web app read: the same waiting questions, once more. `last` marks the
/// third try, worded as the last call. `item_ids` are the Inbox items of the waiting cards.
pub(super) async fn nudge(state: &Arc<WsState>, thread: &str, try_n: u32, now: i64) {
    let waiting = state
        .db
        .with_conn(|c| hq_db::owner_asks::waiting(c, now))
        .unwrap_or_default();
    if waiting.is_empty() {
        return;
    }
    let item_ids: Vec<&str> = waiting.iter().map(|w| w.item_id.as_str()).collect();
    state.broadcast(
        &json!({
            "type": "ask_nudge",
            "thread_id": thread,
            "count": waiting.len(),
            "try": try_n,
            "last": try_n >= hq_core::pulse::MAX_TRIES,
            "item_ids": item_ids,
        })
        .to_string(),
    );
    if let Some(push) = state.web_push.clone() {
        match push.push_reply(&state.db, waiting.len(), true, None).await {
            Ok(n) => tracing::debug!(delivered = n, try_n, "pulse: a question was pushed again"),
            Err(e) => tracing::warn!("pulse: a repeated question was not pushed: {e:#}"),
        }
    }
}

/// Answers every waiting ask that has a reversible default with it. Returns how many were taken.
pub(super) async fn take_defaults(state: &Arc<WsState>, thread: &str, now: i64) -> usize {
    let waiting = state
        .db
        .with_conn(|c| hq_db::owner_asks::waiting(c, now))
        .unwrap_or_default();
    let mut taken = 0;
    for w in waiting {
        let Some((question, option)) = store::default_of(&w.ask) else {
            continue;
        };
        let answers = json!({ question: { "options": [option] } });
        // First, so the resume turn the answer starts already knows who chose.
        let noted = state
            .db
            .with_conn(|c| store::log(c, thread, now, store::KIND_DEFAULT_TAKEN, &w.ask.id));
        if noted.is_err() {
            continue;
        }
        match crate::ask_api::answer(state, &w.ask.id, &answers).await {
            Ok(_) => taken += 1,
            Err(_) => {
                // Answered, dismissed or lapsed in the meantime: not ours to claim.
                let _ = state.db.with_conn(|c| store::forget_default(c, &w.ask.id));
            }
        }
    }
    taken
}
