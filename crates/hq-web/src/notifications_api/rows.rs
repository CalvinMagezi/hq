//! Reading the inbox's rows: which items a list needs, newest first, and the facts looked up only
//! for the cards it returns.

use super::{NotificationItem, notification_from_row};

/// Each item with the dialog it is about, when it is a blocked session's alert (`dialog_alerts`).
pub(super) const VALUE_ITEM_COLUMNS: &str = "SELECT v.id, v.source_task, v.kind, v.title, v.body, v.artifact_path, v.score, v.state, v.created_at, v.link, \
     d.session_id, d.pending_seq, d.kind, d.question, d.command, d.options, d.approve_option, d.answered_at IS NOT NULL, \
     v.dedup_key, o.tool, o.args, v.read_at IS NOT NULL, v.owner_only, v.expired_reason, o.tainted, \
     c.project, c.destination, c.offered AND c.countable, c.shape, v.expires_at, o.taint_source, \
     v.notice_line, v.notice_may_allow, v.held_call, v.run_outcome, v.run_detail, v.answer_note \
     FROM value_items v LEFT JOIN dialog_alerts d ON d.item_id = v.id \
     LEFT JOIN owner_approvals o ON o.item_id = v.id \
     LEFT JOIN approval_rule_candidates c ON c.item_id = v.id";

/// The open items a list shows. Empty when it shows none.
pub(super) fn open_where(state_filter: Option<&str>) -> &'static str {
    match state_filter {
        Some("pending") => " WHERE v.state IN ('pending', 'delivered')",
        Some("approved") | Some("dismissed") | Some("resolved") | Some("history") => "",
        _ => " WHERE v.state IN ('pending', 'routed', 'delivered')",
    }
}

/// The settled items a list shows. Empty when it shows none. The `+` keeps SQLite on the index by
/// time, so a reader that wants the newest few stops at the last one it takes.
pub(super) fn settled_where(state_filter: Option<&str>) -> &'static str {
    match state_filter {
        Some("pending") => "",
        Some("approved") => " WHERE +v.state = 'engaged'",
        Some("dismissed") => " WHERE +v.state = 'dismissed'",
        _ => " WHERE +v.state IN ('engaged', 'dismissed', 'expired')",
    }
}

/// Collect value-bus items from the SQLite database, each with the extra facts its card shows.
#[cfg(test)]
pub(crate) fn scan_value_items(
    db: &hq_db::Database,
    state_filter: Option<&str>,
) -> Result<Vec<NotificationItem>, anyhow::Error> {
    enrich_items(db, scan_value_rows(db, state_filter)?)
}

/// The item with the topic its chat belongs to.
fn with_chat_topic(conn: &rusqlite::Connection, mut item: NotificationItem) -> NotificationItem {
    item.chat_topic = item.chat.as_deref().and_then(|chat| {
        hq_db::topics::chat::topic_of(conn, chat)
            .inspect_err(|e| tracing::debug!("inbox: a card's topic was not read: {e:#}"))
            .ok()
            .flatten()
            .map(|t| t.as_ref())
    });
    item
}

/// Adds the per-card lookups (`with_site_approvals`, `with_folder_nudge`, `with_chat_topic`) to `items`. Each is one
/// or two queries, so a list that will be cut down does it after the cut.
pub(super) fn enrich_items(
    db: &hq_db::Database,
    items: Vec<NotificationItem>,
) -> Result<Vec<NotificationItem>, anyhow::Error> {
    db.with_conn(|conn| {
        Ok(items
            .into_iter()
            .map(|item| {
                let item = with_folder_nudge(conn, with_site_approvals(conn, item));
                with_chat_topic(conn, item)
            })
            .collect())
    })
}

/// The value-bus rows as stored: no per-card lookups.
pub(crate) fn scan_value_rows(
    db: &hq_db::Database,
    state_filter: Option<&str>,
) -> Result<Vec<NotificationItem>, anyhow::Error> {
    scan_for_list(db, state_filter, usize::MAX, |_| true)
}

/// The rows a list of `limit` items can show, of those `keep` accepts: every open item, since the
/// counts need them all, and the newest `limit` settled ones. Settled items are kept for good, so
/// reading all of them made every look slower than the last.
pub(super) fn scan_for_list(
    db: &hq_db::Database,
    state_filter: Option<&str>,
    limit: usize,
    keep: impl Fn(&NotificationItem) -> bool,
) -> Result<Vec<NotificationItem>, anyhow::Error> {
    let open = open_where(state_filter);
    let settled = settled_where(state_filter);
    db.with_conn(|conn| {
        let mut out = Vec::new();
        // An item cleared off the Done list is on no list.
        if !open.is_empty() {
            let sql = format!("{VALUE_ITEM_COLUMNS}{open} AND v.cleared_at IS NULL");
            let mut stmt = conn.prepare(&sql)?;
            for item in stmt.query_map([], |row| notification_from_row(conn, row))? {
                out.push(item?);
            }
            out.retain(&keep);
        }
        if !settled.is_empty() {
            let sql = format!(
                "{VALUE_ITEM_COLUMNS}{settled} AND v.cleared_at IS NULL ORDER BY v.created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            let mut left = limit;
            while left > 0
                && let Some(row) = rows.next()?
            {
                let item = notification_from_row(conn, row)?;
                if keep(&item) {
                    out.push(item);
                    left -= 1;
                }
            }
        }
        Ok(out)
    })
}

/// Adds `recent_requests` to an approval item a folder allow could cover: how many approvals for
/// commands and edits its chat has raised lately, so the card can offer the folder allow or a
/// helper from the third one on. A read that fails leaves the item without the field.
fn with_folder_nudge(conn: &rusqlite::Connection, mut item: NotificationItem) -> NotificationItem {
    let Some(approval) = item.metadata.approval.as_mut() else {
        return item;
    };
    let (Some(scope), Some(tool)) = (
        approval["scope"].as_str().map(str::to_string),
        approval["tool"].as_str().map(str::to_string),
    ) else {
        return item;
    };
    if !hq_tool_api::traits::has(tool.as_str(), hq_tool_api::traits::Trait::Streak) {
        return item;
    }
    let prefix = hq_agent::governance::owner_approval_prefix(&scope);
    if let Ok(n) = hq_db::owner_folder_grants::recent_requests_in(
        conn,
        &prefix,
        hq_tool_api::traits::names(hq_tool_api::traits::Trait::Streak),
        hq_agent::governance::STREAK_WINDOW_SECS,
    ) {
        approval["recent_requests"] = n.into();
        approval["nudge_at"] = hq_agent::governance::STREAK_NUDGE_AT.into();
    }
    item
}

/// Adds `site_approvals` to an approval item that names a site: how many times the owner
/// answered "Allow once" for that site (display only: `approve_site` works at any count). A read that fails leaves the item without the field.
fn with_site_approvals(
    conn: &rusqlite::Connection,
    mut item: NotificationItem,
) -> NotificationItem {
    let Some(approval) = item.metadata.approval.as_mut() else {
        return item;
    };
    let Some(site) = approval["site"].as_str().map(str::to_string) else {
        return item;
    };
    if let Ok(n) = hq_db::fetch_sites::allowed_once_for_host(conn, &site) {
        approval["site_approvals"] = n.into();
    }
    item
}
