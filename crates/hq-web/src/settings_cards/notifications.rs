//! The notifications card: a pause, and which kinds of update reach the phone.
//!
//! These are the same silences as the Notifications page (`/api/notifications/silences`). A kind
//! is on unless it is silenced; turning it off silences it until it is turned back on. What HQ
//! itself needs to ask the owner is not a kind and cannot be silenced here.

use chrono::{Duration, Utc};
use hq_core::settings_cards::{Card, CardView};
use hq_db::inbox_prefs::{self, ALL, Topic};
use serde_json::Value;

use super::rows;
use crate::WsState;

const PAUSE: &str = "pause";
const PREFIX: &str = "kind.";

/// What each silenceable kind is called.
fn label_of(topic: Topic) -> &'static str {
    match topic {
        Topic::Helpers => "Helper updates",
        Topic::Tasks => "Task and reminder updates",
        Topic::Tips => "Tips and weekly notes",
        Topic::Upkeep => "Backups and upkeep",
        Topic::Email => "Email",
        Topic::Hq => "HQ",
    }
}

pub(super) fn view(state: &WsState) -> CardView {
    let now = Utc::now();
    let active = inbox_prefs::silences(&state.db, now).unwrap_or_default();
    let paused = active.iter().find(|s| s.topic == ALL);
    let detail = paused.map(|s| match s.until {
        Some(until) => format!("Paused for {} more.", span((until - now).num_minutes())),
        None => "Paused until you turn it back on.".to_string(),
    });
    let mut list = vec![rows::choice(
        PAUSE,
        "Pause all",
        detail,
        &[("off", "Not paused"), ("1h", "1 hour"), ("8h", "8 hours")],
        if paused.is_some() { "paused" } else { "off" },
    )];
    for topic in Topic::SILENCEABLE {
        let silenced = active.iter().any(|s| s.topic == topic.as_str());
        list.push(rows::switch(
            &format!("{PREFIX}{}", topic.as_str()),
            label_of(topic),
            None,
            !silenced,
        ));
    }
    CardView {
        id: Card::Notifications.id().into(),
        title: Card::Notifications.title().into(),
        rows: list,
        note: None,
        more: Card::Notifications.more_link().into(),
    }
}

/// "35 minutes", "3 hours".
fn span(minutes: i64) -> String {
    let minutes = minutes.max(1);
    if minutes < 90 {
        format!("{minutes} minutes")
    } else {
        format!("{} hours", (minutes + 30) / 60)
    }
}

pub(super) fn write(state: &WsState, key: &str, value: &Value) -> Result<(), String> {
    let done = if key == PAUSE {
        match value.as_str() {
            Some("off") => inbox_prefs::unsilence(&state.db, ALL).map(|_| ()),
            Some("1h") => pause_for(state, 60),
            Some("8h") => pause_for(state, 8 * 60),
            _ => return Err("pick a pause from the card".into()),
        }
    } else if let Some(name) = key.strip_prefix(PREFIX) {
        let topic = Topic::silenceable(name).ok_or("that cannot be silenced")?;
        match value.as_bool() {
            Some(true) => inbox_prefs::unsilence(&state.db, topic.as_str()).map(|_| ()),
            Some(false) => inbox_prefs::silence(&state.db, topic.as_str(), None).map(|_| ()),
            None => return Err("that is on or off".into()),
        }
    } else {
        return Err("that is not a row of this card".into());
    };
    done.map_err(|e| e.to_string())?;
    crate::notifications_api::announce_inbox(state);
    Ok(())
}

fn pause_for(state: &WsState, minutes: i64) -> anyhow::Result<()> {
    inbox_prefs::silence(
        &state.db,
        ALL,
        Some(Utc::now() + Duration::minutes(minutes)),
    )
    .map(|_| ())
}
