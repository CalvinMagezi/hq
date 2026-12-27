//! Which part of the Inbox an item belongs to. Decided once here and drawn by every screen.
//!
//! * [`NEEDS_YOU`]: something is stopped until the owner acts, or a draft or reminder waits for
//!   them. Only these are counted on the badge.
//! * [`AWAY`]: a result worth one line under "While you were away", until the owner has seen it.
//! * [`QUIET`]: still open and answerable, but it never asks for attention: a silenced topic, a
//!   held skill change, a helper's request its own session answers, a notice already seen.
//!
//! Work that is finished and waits for a check is in none of them. It is HQ's to check, on the
//! Tasks page.

use super::{NotificationItem, NotificationKind, NotificationState, fleet_handled, needs_a_human};

pub(crate) const NEEDS_YOU: &str = "needs";
pub(crate) const AWAY: &str = "away";
pub(crate) const QUIET: &str = "quiet";

/// The section of `n`, or `None` when the Inbox does not show it. Reads `silenced`, so that must
/// be set first.
pub(crate) fn of(n: &NotificationItem) -> Option<&'static str> {
    if n.state != NotificationState::Pending {
        return None;
    }
    let source = n
        .metadata
        .extra
        .get("source_task")
        .map_or("", String::as_str);
    if source == hq_tools::tasks::TASK_REVIEW_SOURCE {
        return None;
    }
    let request = n.kind == NotificationKind::ActionNeeded;
    let asks = request && needs_a_human(n) && !fleet_handled(n);
    // A reminder that rang is the owner's own ask: it waits until Done or put off.
    let reminder = source == hq_core::types::REMINDER_SOURCE;
    if !n.silenced && (asks || reminder) {
        return Some(NEEDS_YOU);
    }
    let news = !request || n.notice;
    if news
        && !n.silenced
        && !n.read
        && n.audience == "owner"
        && !fleet_handled(n)
        && hq_db::inbox_prefs::is_highlight(source)
    {
        return Some(AWAY);
    }
    request.then_some(QUIET)
}
