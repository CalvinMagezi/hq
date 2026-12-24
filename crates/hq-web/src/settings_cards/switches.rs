//! The switches card: the weekly digests, tips and nudges HQ sends by itself. Each is a boolean
//! `config_edit` key, so the card offers exactly what the chat tool may change and nothing else.

use hq_core::settings_cards::{Card, CardView, Row};
use hq_tools::config_edit;
use serde_json::Value;

use super::rows;
use crate::WsState;

/// The key and the name the card gives it.
pub(super) const SWITCHES: &[(&str, &str)] = &[
    ("daemon.daily_brief", "Daily briefs"),
    ("daemon.reminders", "Reminders ring"),
    ("daemon.collection_tip", "Weekly note tip"),
    ("daemon.tool_failure_digest", "Weekly tool failures"),
    ("daemon.adoption_digest", "Weekly use digest"),
    ("daemon.backup_digest", "Backup reminder"),
    ("daemon.finance_nudge", "Finance review reminder"),
    ("daemon.helper_setup_offer", "Helper setup offer"),
    ("daemon.inbox_tidy", "Daily inbox tidy"),
    ("context_fold.stable_prompt", "Steady prompt"),
    ("context_fold.stable_tools", "Steady tool list"),
];

pub(super) fn view(_state: &WsState) -> CardView {
    let rows: Vec<Row> = SWITCHES
        .iter()
        .filter_map(|(key, label)| rows::config_switch(key, label))
        .collect();
    CardView {
        id: Card::Switches.id().into(),
        title: Card::Switches.title().into(),
        rows,
        note: None,
        more: Card::Switches.more_link().into(),
    }
}

pub(super) fn write(_state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    write_config(key, value)
}

/// Change one listed config key from the owner's tap.
pub(super) fn write_config(key: &str, value: &Value) -> Result<(), String> {
    let Some(listed) = config_edit::key(key) else {
        return Err("that setting is not one a card may change".into());
    };
    config_edit::write_key(
        &hq_core::config::HqConfig::config_file_path(),
        listed,
        value,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}
