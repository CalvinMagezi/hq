//! Items about a computer whose host is older than HQ ([`hq_core::types::HOST_BEHIND_SOURCE`]).
//! One item per computer, keyed by its name. When the host runs a build that is no longer behind,
//! or does the thing it refused, the item leaves Needs you, and that includes one the owner
//! dismissed, so the next time that computer falls behind can be raised again.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::HOST_BEHIND_SOURCE;
use rusqlite::params;
use std::collections::HashSet;

use crate::Database;

/// The dedup key of the item about `host`.
pub fn key(host: &str) -> String {
    format!("host-behind:{host}")
}

/// Expires every open item of the source for a host in `settled` (a host that answered and is not
/// behind). A host that did not answer says nothing, so its item stays. Returns how many.
/// The reason reads `host_updated`; the row stays and shows in Activity as no longer waiting.
pub fn settle(db: &Database, settled: &HashSet<String>, now: DateTime<Utc>) -> Result<usize> {
    settle_source(db, HOST_BEHIND_SOURCE, &key, "host_updated", settled, now)
}

/// The same for any source whose items are one per computer, keyed by `key(host)`.
pub(crate) fn settle_source(
    db: &Database,
    source: &str,
    key: &dyn Fn(&str) -> String,
    reason: &str,
    settled: &HashSet<String>,
    now: DateTime<Utc>,
) -> Result<usize> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, dedup_key FROM value_items WHERE source_task = ?1 \
             AND state IN ('pending','routed','delivered','dismissed') AND dedup_key IS NOT NULL",
        )?;
        let open: Vec<(String, String)> = stmt
            .query_map(params![source], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut n = 0;
        for (id, dedup) in open {
            if !settled.iter().any(|h| dedup == key(h)) {
                continue;
            }
            n += c.execute(
                "UPDATE value_items SET state = 'expired', expired_reason = ?3, \
                 expired_at = ?2 WHERE id = ?1 \
                 AND state IN ('pending','routed','delivered','dismissed')",
                params![id, now.to_rfc3339(), reason],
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

    fn item(host: &str) -> ValueItem {
        let mut i = ValueItem::new(HOST_BEHIND_SOURCE, ValueKind::Fyi, "t", "b");
        i.dedup_key = Some(key(host));
        i
    }

    fn state_of(db: &Database, host: &str) -> String {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT state FROM value_items WHERE dedup_key = ?1 ORDER BY created_at DESC",
                params![key(host)],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn an_updated_host_leaves_and_one_that_did_not_answer_stays() {
        let db = Database::open_memory().unwrap();
        value_items::emit(&db, &item("mac")).unwrap();
        value_items::emit(&db, &item("office")).unwrap();
        let n = settle(&db, &HashSet::from(["mac".to_string()]), Utc::now()).unwrap();
        assert_eq!(n, 1);
        assert_eq!(state_of(&db, "mac"), "expired");
        assert_eq!(state_of(&db, "office"), "pending");
    }

    #[test]
    fn a_dismissed_item_also_leaves_so_the_next_lag_can_be_raised_again() {
        let db = Database::open_memory().unwrap();
        let first = item("mac");
        value_items::emit(&db, &first).unwrap();
        db.with_conn(|c| {
            c.execute("UPDATE value_items SET state = 'dismissed'", [])?;
            Ok(())
        })
        .unwrap();
        // Still claimed while dismissed: it is not raised again.
        value_items::emit(&db, &item("mac")).unwrap();
        let rows: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(rows, 1);
        settle(&db, &HashSet::from(["mac".to_string()]), Utc::now()).unwrap();
        value_items::emit(&db, &item("mac")).unwrap();
        let rows: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(rows, 2);
    }
}
