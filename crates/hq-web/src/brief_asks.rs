//! What an answer to a brief's own question does (`hq_tools::briefs::asks`). The key tells the
//! kind, and nothing a model or a page wrote is read: the words are fixed, the ids are plain-id
//! checked and the work is checked again before anything moves.
//!
//! - `park` + "park": puts the idle in-progress tasks back to to do, the same call as the brief's
//!   Park all row. Reversible, and nothing is deleted.
//! - `night` + "go": checks the tasks are still ready, then returns the one sentence the app sends
//!   in the owner's own chat (like a brief's Kick off). It starts nothing: the charter card that
//!   sentence leads to is still the owner's to confirm.

use chrono::Utc;
use hq_core::ask::Answers;
use hq_core::briefs;
use hq_db::owner_asks::Ask;
use hq_tools::briefs::asks::{self, NIGHT, PARK};
use serde_json::{Value, json};

use crate::WsState;

fn picked<'a>(answers: &'a Answers, question: &str) -> Option<&'a str> {
    answers
        .get(question)
        .and_then(|a| a.options.first())
        .map(String::as_str)
}

/// The extra fields for the answer's response, or `None` when the ask is not a brief's.
pub(crate) async fn after_answer(state: &WsState, ask: &Ask, answers: &Answers) -> Option<Value> {
    let (kind, ids) = asks::parse_key(&ask.dedup_key)?;
    match (kind, picked(answers, kind)) {
        (PARK, Some("park")) => {
            let db = state.db.clone();
            let moved = tokio::task::spawn_blocking(move || hq_tools::briefs::park_stale(&db))
                .await
                .ok()
                .and_then(Result::ok)
                .map(|o| o.parked.len())
                .unwrap_or(0);
            state.announce_change("tasks");
            Some(json!({ "parked": moved }))
        }
        (NIGHT, Some("go")) => {
            let config = state.hq_config.as_deref().cloned().unwrap_or_default();
            let db = state.db.clone();
            let ids2 = ids.clone();
            let checked = tokio::task::spawn_blocking(move || {
                let now = Utc::now();
                let (_, minute) = hq_tools::briefs::local_clock(&db, now);
                let window = briefs::overnight_minutes(briefs::Slot::Evening, minute);
                hq_tools::briefs::recheck(&db, &config, now, &ids2).map(|()| window)
            })
            .await;
            match checked {
                Ok(Ok(Some(window))) => match briefs::charter_prompt(&ids, window) {
                    Some(prompt) => Some(json!({ "send": prompt })),
                    None => Some(json!({ "refused": "Those tasks cannot be started from here." })),
                },
                Ok(Ok(None)) => Some(json!({
                    "refused": "Too late tonight for a night run. Ask HQ in the chat."
                })),
                Ok(Err(why)) => Some(json!({ "refused": why })),
                Err(_) => Some(json!({ "refused": "HQ could not check the tasks just now." })),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
