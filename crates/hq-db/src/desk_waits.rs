//! Items about an agent in the owner's own terminals that has waited on them
//! ([`hq_core::types::DESK_WAIT_SOURCE`]). One item per waiting pane, keyed by computer and pane;
//! when the pane stops waiting (answered, closed, the agent gone) the item leaves Needs you, and
//! that includes one the owner dismissed, so the next wait on the same pane can be raised again.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::DESK_WAIT_SOURCE;
use rusqlite::params;
use std::collections::HashSet;

use crate::Database;

/// The dedup key of the item about `pane` on `host`.
pub fn key(host: &str, pane: &str) -> String {
    format!("desk-wait:{host}:{pane}")
}

/// Expires every item of the source whose key is not in `live`, restricted to the keys of the
/// hosts in `answered` (a host that did not answer says nothing about its panes). Returns how many.
/// The reason reads `desk_wait_over`; the row stays and shows in Activity as no longer waiting.
pub fn settle(
    db: &Database,
    answered: &HashSet<String>,
    live: &HashSet<String>,
    now: DateTime<Utc>,
) -> Result<usize> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, dedup_key FROM value_items WHERE source_task = ?1 \
             AND state IN ('pending','routed','delivered','dismissed') AND dedup_key IS NOT NULL",
        )?;
        let open: Vec<(String, String)> = stmt
            .query_map(params![DESK_WAIT_SOURCE], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut n = 0;
        for (id, dedup) in open {
            let of_answered_host = answered
                .iter()
                .any(|h| dedup.starts_with(&format!("desk-wait:{h}:")));
            if !of_answered_host || live.contains(&dedup) {
                continue;
            }
            n += c.execute(
                "UPDATE value_items SET state = 'expired', expired_reason = 'desk_wait_over', \
                 expired_at = ?2 WHERE id = ?1 \
                 AND state IN ('pending','routed','delivered','dismissed')",
                params![id, now.to_rfc3339()],
            )?;
        }
        Ok(n)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value_items;
    use hq_core::types::{ValueItem, ValueKind};

    fn item(host: &str, pane: &str) -> ValueItem {
        let mut i = ValueItem::new(DESK_WAIT_SOURCE, ValueKind::Fyi, "t", "b");
        i.dedup_key = Some(key(host, pane));
        i
    }

    fn state_of(db: &Database, host: &str, pane: &str) -> String {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT state FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC",
                params![key(host, pane)],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn a_wait_that_ended_leaves_and_one_that_continues_stays() {
        let db = Database::open_memory().unwrap();
        value_items::emit(&db, &item("mac", "p1")).unwrap();
        value_items::emit(&db, &item("mac", "p2")).unwrap();
        let answered: HashSet<String> = ["mac".to_string()].into();
        let live: HashSet<String> = [key("mac", "p2")].into();
        assert_eq!(settle(&db, &answered, &live, Utc::now()).unwrap(), 1);
        assert_eq!(state_of(&db, "mac", "p1"), "expired");
        assert_ne!(state_of(&db, "mac", "p2"), "expired");
    }

    #[test]
    fn a_host_that_did_not_answer_changes_nothing() {
        let db = Database::open_memory().unwrap();
        value_items::emit(&db, &item("mac", "p1")).unwrap();
        let answered: HashSet<String> = ["other".to_string()].into();
        assert_eq!(
            settle(&db, &answered, &HashSet::new(), Utc::now()).unwrap(),
            0
        );
        assert_ne!(state_of(&db, "mac", "p1"), "expired");
    }

    #[test]
    fn a_dismissed_wait_that_ended_can_be_raised_again_by_the_next_one() {
        let db = Database::open_memory().unwrap();
        let first = item("mac", "p1");
        value_items::emit(&db, &first).unwrap();
        value_items::dismiss_by_id(&db, &first.id).unwrap();
        // Still dismissed while the pane waits: the same wait is not raised twice.
        value_items::emit(&db, &item("mac", "p1")).unwrap();
        assert_eq!(state_of(&db, "mac", "p1"), "dismissed");
        let answered: HashSet<String> = ["mac".to_string()].into();
        settle(&db, &answered, &HashSet::new(), Utc::now()).unwrap();
        assert_eq!(state_of(&db, "mac", "p1"), "expired");
        value_items::emit(&db, &item("mac", "p1")).unwrap();
        let waiting: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE dedup_key = ?1 AND state = 'pending'",
                    params![key("mac", "p1")],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(waiting, 1);
    }

    #[test]
    fn host_names_that_start_alike_do_not_settle_each_other() {
        let db = Database::open_memory().unwrap();
        value_items::emit(&db, &item("mac-mini", "p1")).unwrap();
        let answered: HashSet<String> = ["mac".to_string()].into();
        assert_eq!(
            settle(&db, &answered, &HashSet::new(), Utc::now()).unwrap(),
            0
        );
    }
}
