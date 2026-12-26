//! Items about a computer that is under the free disk space it keeps
//! ([`hq_core::types::HOST_DISK_SOURCE`]). One item per computer, keyed by its name. When the
//! computer is back above its target, or has nothing HQ may clean, the item leaves Needs you, and
//! that includes one the owner dismissed, so the next time it runs low can be raised again.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::types::HOST_DISK_SOURCE;
use std::collections::HashSet;

use crate::Database;

/// The dedup key of the item about `host`.
pub fn key(host: &str) -> String {
    format!("host-disk:{host}")
}

/// Expires every open item of the source for a host in `settled`. The reason reads `disk_ok`; the
/// row stays and shows in Activity as no longer waiting. Returns how many.
pub fn settle(db: &Database, settled: &HashSet<String>, now: DateTime<Utc>) -> Result<usize> {
    crate::host_behind::settle_source(db, HOST_DISK_SOURCE, &key, "disk_ok", settled, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value_items;
    use hq_core::types::{ValueItem, ValueKind};

    fn item(host: &str) -> ValueItem {
        let mut i = ValueItem::new(HOST_DISK_SOURCE, ValueKind::Fyi, "t", "b");
        i.dedup_key = Some(key(host));
        i
    }

    fn state_of(db: &Database, host: &str) -> String {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT state FROM value_items WHERE source_task = ?1 AND dedup_key = ?2",
                rusqlite::params![HOST_DISK_SOURCE, key(host)],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn an_item_leaves_when_its_computer_is_back_above_target_and_others_stay() {
        let db = Database::open_memory().unwrap();
        value_items::emit(&db, &item("mac")).unwrap();
        value_items::emit(&db, &item("office")).unwrap();
        let settled: HashSet<String> = ["mac".to_string()].into();
        assert_eq!(settle(&db, &settled, Utc::now()).unwrap(), 1);
        assert_eq!(state_of(&db, "mac"), "expired");
        assert_ne!(state_of(&db, "office"), "expired");
        // Settling again changes nothing.
        assert_eq!(settle(&db, &settled, Utc::now()).unwrap(), 0);
    }
}
