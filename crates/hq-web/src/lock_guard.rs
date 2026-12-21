//! Answers that come from a locked phone (`"from": "lock"` on an answer); any other named place goes to `approval_reach`.
//!
//! A notice on a locked screen may carry Decline and Allow once for one narrow kind of ask: a tool
//! approval of the owner's that HQ itself called R0 or R1, with nothing to read first and no outside
//! text behind it (`notice_words`, `lock.allow`). The phone only decides which buttons to draw. This
//! guard decides again on the server, from the item as it stands now, so a stale notice, an edited
//! app or a button built under an older rule can never allow an R2 or R3 ask, or an old one, without
//! the owner looking at the phone. Declining is never held back.

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::error::ApiError;
use crate::notice_words::LOCK_ALLOW_MAX_AGE_SECS;
use crate::notifications_api::{NotificationItem, NotificationState, scan_value_rows};

/// The value of `from` that marks an answer given from a locked phone.
pub(crate) const FROM_LOCK: &str = "lock";

/// Whether `item` may be allowed from a locked phone at `now`: waiting, an approval (never a helper's
/// dialog), HQ's notice says `lock.allow`, and young enough.
pub(crate) fn may_allow(item: &NotificationItem, now: DateTime<Utc>) -> bool {
    let age = (now - item.created_at).num_seconds();
    item.state == NotificationState::Pending
        && item.metadata.approval.is_some()
        && item.metadata.dialog.is_none()
        && item
            .notice_words
            .as_ref()
            .and_then(|n| n.get("lock"))
            .and_then(|l| l.get("allow"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        // A little slack for clocks that disagree, none for an old ask.
        && (-60..=LOCK_ALLOW_MAX_AGE_SECS).contains(&age)
}

/// Checks an answer marked `from: "lock"`. Any other answer (no `from`) passes untouched. From the
/// lock screen only `approve` and `reject` exist: starters, snoozes and the rest are for the app.
pub(crate) fn guard(
    db: &hq_db::Database,
    val_id: &str,
    action: &str,
    from: Option<&str>,
) -> Result<(), ApiError> {
    let Some(from) = from else { return Ok(()) };
    let Some(surface) = crate::approval_reach::Surface::from_wire(from) else {
        return Err(ApiError::bad_request(format!("unknown source '{from}'")));
    };
    // Every other place is held to what `approval_reach` offers it; only the lock screen is limited to two answers.
    if from != FROM_LOCK {
        return crate::approval_reach::guard(db, val_id, action, surface);
    }
    match action {
        "reject" => Ok(()),
        "approve" => {
            let id = format!("val_{val_id}");
            let rows = scan_value_rows(db, Some("pending")).map_err(ApiError::internal)?;
            match rows.iter().find(|n| n.id == id) {
                Some(item) if may_allow(item, Utc::now()) => Ok(()),
                _ => Err(ApiError::Forbidden(
                    "this one needs a look at the phone: open HQ to allow it".to_string(),
                )),
            }
        }
        other => Err(ApiError::bad_request(format!(
            "{other} cannot be answered from a locked phone"
        ))),
    }
}

#[cfg(test)]
mod tests;
