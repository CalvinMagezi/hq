//! The topics card: on or off, tidying while away, the router, and how long a quiet topic waits
//! before it folds or settles. Tidying sends read messages to the fold model's provider (as chat
//! folds already do), so it has its own plain switch here; the summaries stay on the Settings page.

use hq_core::settings_cards::{Card, CardView};
use serde_json::Value;

use super::rows;
use crate::WsState;

const ENABLED: &str = "topics.enabled";
const CLASSIFY: &str = "topics.classify";
const ROUTE: &str = "topics.route";
const FOLD: &str = "topics.fold_after_minutes";
const SETTLE: &str = "topics.settle_after_days";

pub(super) fn view(state: &WsState) -> CardView {
    let mut list = vec![rows::switch(
        ENABLED,
        "Topics",
        Some("Group the one long chat by what it is about.".into()),
        crate::topics_api::enabled(state),
    )];
    list.extend(rows::config_switch(CLASSIFY, "Tidy while I'm away"));
    list.extend(rows::config_choice(
        ROUTE,
        "Work out the topic",
        &[
            ("off", "Off"),
            ("shadow", "Learn quietly"),
            ("card", "Tell HQ too"),
        ],
    ));
    list.extend(rows::config_stepper(FOLD, "Fold after", 15, "minutes"));
    list.extend(rows::config_stepper(SETTLE, "Settle after", 1, "days"));
    CardView {
        id: Card::Topics.id().into(),
        title: Card::Topics.title().into(),
        rows: list,
        note: None,
        more: Card::Topics.more_link().into(),
    }
}

pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    match key {
        ENABLED => {
            let on = value.as_bool().ok_or("that is on or off")?;
            crate::topics_api::set_enabled(state, on).map_err(|e| e.to_string())
        }
        CLASSIFY | ROUTE | FOLD | SETTLE => super::switches::write_config(key, value),
        _ => Err("that is not a row of this card".into()),
    }
}
