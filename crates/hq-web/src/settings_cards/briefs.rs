//! The briefs card: which of the morning, midday and evening briefs come, and at what time, whether
//! the evening one may suggest overnight work, and whether HQ says "nothing today" on a quiet day.
//! The master switch is the same `daemon.daily_brief` key the switches card holds. Times are owner
//! preferences in the owner's own zone (`docs/BRIEFS.md`).

use hq_core::briefs::{Slot, valid_slot_pref};
use hq_core::settings_cards::{Card, CardView, Row};
use hq_db::owner_prefs;
use serde_json::Value;

use super::rows;
use crate::WsState;

const MASTER: &str = "daemon.daily_brief";

fn bool_pref(state: &WsState, key: &str, default: bool) -> bool {
    match owner_prefs::get(&state.db, key) {
        Ok(Some(v)) => v == "true",
        _ => default,
    }
}

fn slot_label(slot: Slot) -> &'static str {
    match slot {
        Slot::Morning => "Morning brief",
        Slot::Midday => "Midday brief",
        Slot::Evening => "Evening brief",
    }
}

fn slot_row(state: &WsState, slot: Slot) -> Row {
    let stored = owner_prefs::get(&state.db, slot.pref_key())
        .ok()
        .flatten()
        .filter(|v| valid_slot_pref(v));
    let value = stored.unwrap_or_else(|| slot.default_time().to_string());
    let mut options: Vec<(String, String)> = vec![("off".into(), "Off".into())];
    options.extend(slot.choices().iter().map(|t| ((*t).into(), (*t).into())));
    // A time set some other way is still shown, so it is never hidden by the card.
    if !options.iter().any(|(v, _)| *v == value) {
        options.push((value.clone(), value.clone()));
    }
    let zone = match owner_prefs::timezone(&state.db) {
        Some(tz) => format!("In {}.", tz.name()),
        None => "Your time zone is not set, so this follows the computer HQ runs on.".to_string(),
    };
    let refs: Vec<(&str, &str)> = options
        .iter()
        .map(|(v, l)| (v.as_str(), l.as_str()))
        .collect();
    rows::choice(slot.pref_key(), slot_label(slot), Some(zone), &refs, &value)
}

pub(super) fn view(state: &WsState) -> CardView {
    let mut list: Vec<Row> = Vec::new();
    list.extend(rows::config_switch(MASTER, "Daily briefs"));
    let as_message = owner_prefs::three_moments(&state.db);
    list.push(rows::choice(
        owner_prefs::BRIEFS_STYLE,
        "How HQ tells you",
        Some(
            "One message: HQ writes to you when work is done, when it is blocked, and once in the morning. Cards: a card three times a day, and HQ asks again when you have not answered."
                .into(),
        ),
        &[
            (owner_prefs::STYLE_MESSAGE, "One morning message"),
            (owner_prefs::STYLE_CARDS, "Three cards a day"),
        ],
        if as_message {
            owner_prefs::STYLE_MESSAGE
        } else {
            owner_prefs::STYLE_CARDS
        },
    ));
    if as_message {
        list.push(slot_row(state, Slot::Morning));
    } else {
        list.extend(Slot::ALL.map(|s| slot_row(state, s)));
        list.push(rows::switch(
            owner_prefs::BRIEFS_SUGGEST_WORK,
            "Suggest overnight work",
            Some("The evening brief may offer up to three tasks a helper could start.".into()),
            bool_pref(state, owner_prefs::BRIEFS_SUGGEST_WORK, true),
        ));
    }
    list.push(rows::switch(
        owner_prefs::BRIEFS_SAY_NOTHING,
        "Say so on a quiet day",
        Some(
            "One short line when there is nothing to report. Off keeps a quiet day silent.".into(),
        ),
        bool_pref(state, owner_prefs::BRIEFS_SAY_NOTHING, false),
    ));
    CardView {
        id: Card::Briefs.id().into(),
        title: Card::Briefs.title().into(),
        rows: list,
        note: Some(
            if as_message {
                "HQ writes the morning message with your usual model, from your tasks and helpers."
            } else {
                "A brief is built on this device from your tasks and helpers. No model reads it."
            }
            .into(),
        ),
        more: Card::Briefs.more_link().into(),
    }
}

pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    if key == MASTER {
        return super::switches::write_config(key, value);
    }
    if key == owner_prefs::BRIEFS_STYLE {
        let v = value.as_str().ok_or("pick one from the card")?;
        return owner_prefs::set(&state.db, key, v).map_err(|e| e.to_string());
    }
    if Slot::ALL.iter().any(|s| s.pref_key() == key) {
        let v = value.as_str().ok_or("pick a time from the card")?;
        if !valid_slot_pref(v) {
            return Err("that is not a time".into());
        }
        return owner_prefs::set(&state.db, key, v).map_err(|e| e.to_string());
    }
    if key == owner_prefs::BRIEFS_SUGGEST_WORK || key == owner_prefs::BRIEFS_SAY_NOTHING {
        let on = value.as_bool().ok_or("that is on or off")?;
        return owner_prefs::set(&state.db, key, if on { "true" } else { "false" })
            .map_err(|e| e.to_string());
    }
    Err("that is not a row of this card".into())
}
