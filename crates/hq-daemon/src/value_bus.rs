//! Value Bus delivery: new inbox items are marked delivered, which is all the web inbox, web
//! push and the phone app need. Chat relays (Telegram, Discord) carry chat only: never these
//! notifications, and never an answer to one.

use anyhow::Result;
use std::path::Path;

use hq_db::Database;

/// Marks every pending item delivered. Nothing is sent to a chat relay.
pub async fn run_value_bus_delivery(_vault_path: &Path, db: &Database) -> Result<()> {
    let _ = hq_db::value_items::gc_expired(db)?;
    // After the gc, so an approval that just expired gets its note.
    if let Err(e) = hq_db::approval_followup::run(db, chrono::Utc::now()) {
        tracing::warn!(error = %e, "approval follow-up failed");
    }
    hq_db::value_items::set_all_pending_delivered(db)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ValueItem, ValueKind, ValueState};

    fn open_vault_db(vault: &Path) -> Database {
        let db_path = vault.join("_data").join("vault.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        Database::open(&db_path).unwrap()
    }

    #[tokio::test]
    async fn no_item_reaches_a_chat_relay() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path();
        let db = open_vault_db(vault);
        for (source, kind) in [
            ("task_ready_for_review", ValueKind::ActionNeeded),
            ("email-triage", ValueKind::ActionNeeded),
            ("memory-consolidation", ValueKind::Fyi),
            ("connector", ValueKind::ActionNeeded),
        ] {
            hq_db::value_items::emit(&db, &ValueItem::new(source, kind, "t", "b")).unwrap();
        }

        run_value_bus_delivery(vault, &db).await.unwrap();

        assert!(
            hq_core::mailbox::peek_messages(vault, "relay")
                .unwrap()
                .is_empty(),
            "chat relays carry chat only"
        );
        assert!(
            hq_db::value_items::list_by_state(&db, ValueState::Pending)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            hq_db::value_items::list_by_state(&db, ValueState::Delivered)
                .unwrap()
                .len(),
            4,
            "every item is delivered to the inbox"
        );
    }
}
