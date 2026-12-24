//! The topics card: on or off, tidying while away, the router, and how long a quiet topic waits
//! before it folds or settles. Tidying sends read messages to the fold model's provider (as chat
//! folds already do), so it has its own plain switch here; the summaries stay on the Settings page.

use hq_core::settings_cards::{Card, CardView, Row};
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
        Some("HQ sorts the chat by subject. No message moves or is deleted.".into()),
        crate::topics_api::enabled(state),
    )];
    let tidy = rows::config_switch(CLASSIFY, "Tidy while I'm away");
    list.extend(said(tidy, "HQ sorts what you have read into topics and puts it behind cards, with Undo. The messages go to your AI service, as chat summaries do."));
    let route = rows::config_choice(
        ROUTE,
        "Work out the topic",
        &[
            ("off", "Off"),
            ("shadow", "Learn quietly"),
            ("card", "Tell HQ too"),
        ],
    );
    list.extend(said(route, "This device guesses which topic each message is about. \"Tell HQ too\" also reminds HQ of what belongs to that topic before it answers."));
    let fold = rows::config_stepper(FOLD, "Fold after", 15, "minutes");
    list.extend(said(
        fold,
        "How long you are away before a topic's messages go behind one card in the chat.",
    ));
    let settle = rows::config_stepper(SETTLE, "Settle after", 1, "days");
    list.extend(said(settle, "A topic this long without a message moves to Settled, at the end of the Topics list. A new message brings it back."));
    CardView {
        id: Card::Topics.id().into(),
        title: Card::Topics.title().into(),
        rows: list,
        note: Some("Your topics are on the Topics tab, beside Chat. Tap one to see where it stands and carry on.".into()),
        more: Card::Topics.more_link().into(),
    }
}

/// The row with words for the owner under its label. The key's own line in `config_edit` is written
/// for the model that changes settings, and says how a thing works rather than what it does for them.
fn said(row: Option<Row>, words: &str) -> Option<Row> {
    row.map(|r| Row {
        detail: Some(words.into()),
        ..r
    })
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
