//! The phone's buzz and the owner's quiet hours.
//!
//! Web push holds everything in quiet hours (`web_push::gate`). The phone does not get web push:
//! it asks its own HQ for the list and posts a notice for each new item. So the list says which
//! items to hold back (`held`), and the phone posts them when the hours end. Nothing is lost: a
//! held item is in Needs you the whole time and counts as it did.
//!
//! Two things still reach the owner at night: a reminder they set for a time, and an urgent ask
//! (`urgency: now` with a risk HQ itself rated R2 or R3: money, security, data loss, access, or a
//! sign-in waiting on their phone), once.

use chrono::{DateTime, Utc};

use crate::notifications_api::NotificationItem;

/// The quiet window the config file names (UTC), which the owner's own answer overrides.
pub(crate) fn configured(state: &crate::WsState) -> Option<String> {
    let config = state.hq_config.as_ref()?;
    config.web_push.quiet_hours_utc.clone()
}

/// `res` with its items marked for now.
pub(crate) fn held(
    mut res: crate::notifications_api::NotificationsResponse,
    db: &hq_db::Database,
    configured: Option<&str>,
) -> crate::notifications_api::NotificationsResponse {
    mark(db, configured, Utc::now(), &mut res.notifications);
    res
}

/// Marks the items of `list` the phone must not buzz for right now.
pub(crate) fn mark(
    db: &hq_db::Database,
    configured: Option<&str>,
    now: DateTime<Utc>,
    list: &mut [NotificationItem],
) {
    let quiet = crate::web_push::in_quiet_hours(db, configured, now);
    let now = now.timestamp();
    let away = hq_db::charters::last_walk_away(db)
        .inspect_err(|e| tracing::warn!(%e, "quiet hold: reading the walk-away failed"))
        .ok()
        .flatten()
        .map(|(row, end)| (row.created_at, end));
    let skipping = hq_db::skip_permissions::last(db)
        .inspect_err(|e| tracing::warn!(%e, "quiet hold: reading skip permissions failed"))
        .ok()
        .flatten();
    if !quiet && away.is_none() && skipping.is_none() {
        return;
    }
    for item in list.iter_mut().filter(|n| n.alert) {
        // Walking away holds everything but a message HQ chose to send (`notify_owner`) and a
        // reminder. What was raised in that time stays quiet afterwards too: the one summary at the
        // end speaks for all of it.
        let raised = item.created_at.timestamp();
        let walk_holds = away
            .is_some_and(|(from, end)| now < end || (from..=end).contains(&raised))
            && !walk_away_rings(item);
        // Skip permissions holds only the approvals raised while it was on: the one line at the end
        // of the reply speaks for them. A question HQ really has still buzzes.
        let skip_holds = source(item) == hq_db::owner_approvals::SOURCE
            && skipping
                .is_some_and(|(from, end)| raised >= from && end.is_none_or(|end| raised <= end));
        item.held = (quiet && !gets_through(item)) || walk_holds || skip_holds;
    }
}

fn source(item: &NotificationItem) -> &str {
    item.metadata
        .extra
        .get("source_task")
        .map_or("", String::as_str)
}

fn walk_away_rings(item: &NotificationItem) -> bool {
    crate::web_push::walk_away_rings(source(item))
}

/// What may buzz inside quiet hours.
fn gets_through(item: &NotificationItem) -> bool {
    if matches!(
        source(item),
        hq_core::types::DUE_REMINDER_SOURCE | hq_core::types::REMINDER_SOURCE
    ) {
        return true;
    }
    urgent_ask(item.metadata.ask.as_ref())
}

/// An ask HQ marked `now` whose own risk reading is R2 or R3.
fn urgent_ask(ask: Option<&serde_json::Value>) -> bool {
    let Some(ask) = ask else { return false };
    let text = |key: &str| ask.get(key).and_then(|v| v.as_str()).unwrap_or("");
    // A sign-in waiting on the phone was started for the owner just now and runs out in minutes.
    text("urgency") == "now"
        && (matches!(text("risk"), "R2" | "R3") || ask.get("sign_in").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_now_ask_with_a_serious_risk_gets_through() {
        assert!(urgent_ask(Some(&json!({"urgency": "now", "risk": "R2"}))));
        assert!(urgent_ask(Some(&json!({"urgency": "now", "risk": "R3"}))));
        assert!(!urgent_ask(Some(&json!({"urgency": "now", "risk": "R1"}))));
        assert!(!urgent_ask(Some(
            &json!({"urgency": "today", "risk": "R3"})
        )));
        assert!(!urgent_ask(None));
        assert!(urgent_ask(Some(
            &json!({"urgency": "now", "risk": "R1", "sign_in": {"site": "Microsoft"}})
        )));
    }
}
