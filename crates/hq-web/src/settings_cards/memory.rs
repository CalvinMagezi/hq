//! The memory card: whether HQ saves new notes, whether it may send them to a model to be
//! tidied, how what it remembers reaches a message, the newer notes that may replace older ones
//! (`changes`), and the standing rules HQ suggests from what the owner typed (`rules`).
//!
//! "Tidy with a model" sends saved notes to the provider the `dream` model uses, so the row says
//! so and starts off. It is the owner's tap that turns it on, the same as on the Memory page.

use hq_core::config::HqConfig;
use hq_core::settings_cards::{Card, CardView};
use hq_db::owner_prefs::{self, MEMORY_CONSOLIDATION, MEMORY_LEARNING};
use serde_json::Value;

use super::{changes, rows, rules};
use crate::WsState;

const RECALL: &str = "daemon.memory_recall";

pub(super) fn view(state: &WsState) -> CardView {
    let config_default = HqConfig::load_cached()
        .map(|c| c.daemon.memory_consolidation)
        .unwrap_or(false);
    let mut list = vec![
        rows::switch(
            MEMORY_LEARNING,
            "Save new notes",
            Some("HQ writes down what it learns from your messages. Off pauses new notes; saved ones are still used.".into()),
            owner_prefs::memory_learning_on(&state.db),
        ),
        rows::switch(
            MEMORY_CONSOLIDATION,
            "Tidy saved notes with a model",
            Some("Sends saved notes to a model to be summarised in the background. Off unless you turn it on.".into()),
            owner_prefs::memory_consolidation_on(&state.db, config_default),
        ),
    ];
    let recall = rows::config_choice(
        RECALL,
        "Bring up",
        &[
            ("query", "What fits the message"),
            ("recent", "Most important"),
            ("shadow", "Most important (checking)"),
            ("off", "Nothing from chats"),
        ],
    );
    list.extend(rows::said(recall, "Which saved notes HQ reads before it answers. \"Checking\" also records which ones would have fitted, without using them."));
    list.extend(changes::rows(state));
    list.extend(rules::rows(state));
    CardView {
        id: Card::Memory.id().into(),
        title: Card::Memory.title().into(),
        rows: list,
        note: rules::unread_note(state),
        more: Card::Memory.more_link().into(),
    }
}

pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    match key {
        MEMORY_LEARNING | MEMORY_CONSOLIDATION => {
            let on = value.as_bool().ok_or("that is on or off")?;
            owner_prefs::set(&state.db, key, if on { "true" } else { "false" })
                .map_err(|e| e.to_string())
        }
        RECALL => super::switches::write_config(key, value),
        k if k.starts_with(changes::PREFIX) => changes::write(state, k, value),
        k if k.starts_with(rules::PREFIX) => rules::write(state, k, value),
        _ => Err("that is not a row of this card".into()),
    }
}
