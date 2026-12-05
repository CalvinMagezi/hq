//! `identity-note`: keeps `_system/IDENTITY.md` current (what HQ can do and is doing, from the
//! capability list and task counts) and, once a week, puts one inbox item on the owner's devices
//! saying what changed in it. No model, no network, and nothing from a task title or any text a
//! person or page wrote reaches the note.

use std::path::Path;

use anyhow::Result;
use chrono::{Datelike, Utc};
use hq_core::config::HqConfig;
use hq_core::types::{IDENTITY_DIGEST_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_tools::identity_note::{NOTE_PATH, can_do_lines, doing_lines, refresh, weekly_changes};

pub async fn run_identity_note(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    if !config.daemon.identity_note {
        return Ok(());
    }
    let now = Utc::now();
    refresh(vault_path, &can_do_lines(config), &doing_lines(db), now)?;
    let week = now.iso_week();
    let key = format!("identity-{}-W{:02}", week.year(), week.week());
    if hq_db::value_items::find_active_by_dedup(db, ValueKind::Fyi, &key)?.is_some() {
        return Ok(());
    }
    let Some(changes) = weekly_changes(vault_path, now) else {
        return Ok(());
    };
    let item = ValueItem::new(
        IDENTITY_DIGEST_SOURCE,
        ValueKind::Fyi,
        "What HQ changed about itself this week",
        format!("{changes}\n\nThe full note, with every earlier version, is in the vault."),
    )
    .with_dedup_key(key)
    .with_link(format!("/notes/{NOTE_PATH}"));
    hq_db::value_items::emit(db, &item)?;
    Ok(())
}
