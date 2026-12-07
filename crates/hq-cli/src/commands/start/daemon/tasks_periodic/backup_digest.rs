//! `backup-digest`: once a week, one item in the owner's inbox while there is no backup or the
//! newest one is more than two days old. Silent when a recent backup exists. It looks at the
//! backup folder and the last recorded run (`hq_backup::health`), nothing else: no model, no
//! network, and it changes nothing. Turning backups on needs a key and a place for the files,
//! which only the owner chooses (`docs/BACKUP.md`).

use std::time::SystemTime;

use anyhow::Result;
use chrono::Datelike;
use hq_backup::health::{Health, assess};
use hq_core::config::HqConfig;
use hq_core::types::{BACKUP_DIGEST_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use tracing::info;

/// The week's item, or none while the backups are fine.
pub fn digest_item(health: &Health, week: &str) -> Option<ValueItem> {
    let title = health.short()?;
    let mut body = health.problem()?;
    body.push_str(
        "\n\nHQ keeps backups on this machine only and never sends them anywhere on its own. \
         Where they go, and who holds the key, is your choice.",
    );
    body.push_str("\nThis item comes once a week for as long as the gap lasts.");
    let item = ValueItem::new(BACKUP_DIGEST_SOURCE, ValueKind::Fyi, title, body);
    Some(item.with_dedup_key(format!("backup-{week}")))
}

/// The week's item when a computer that used to copy the backups has stopped, or none.
pub fn pull_item(age: std::time::Duration, week: &str) -> ValueItem {
    let days = age.as_secs() / 86_400;
    let title = "A computer stopped copying backups".to_string();
    let body = format!(
        "A computer last copied your backup {days} days ago, and newer backups have been made \
         since. Open that computer and run `hq backup pull` to see why; if it runs from a login \
         job, `hq backup pull --schedule` sets it up again (docs/BACKUP.md).\n\
         This item comes once a week for as long as the gap lasts."
    );
    ValueItem::new(BACKUP_DIGEST_SOURCE, ValueKind::Fyi, title, body)
        .with_dedup_key(format!("backup-pull-{week}"))
}

/// Weekly backup check. Reports only.
pub async fn run_backup_digest(db: &Database, config: &HqConfig) -> Result<()> {
    if !config.daemon.backup_digest {
        return Ok(());
    }
    let health = assess(
        config.backup.enabled,
        config.backup.dir.as_deref(),
        SystemTime::now(),
    );
    let iso = chrono::Utc::now().iso_week();
    let week = format!("{}-W{:02}", iso.year(), iso.week());
    if let Some(item) = digest_item(&health, &week) {
        hq_db::value_items::emit(db, &item)?;
        info!(
            ?health,
            "backup-digest: told the owner about the backup gap"
        );
    }
    if let Some(age) = config
        .backup
        .dir
        .as_deref()
        .and_then(|dir| hq_backup::health::pull_gap(dir, SystemTime::now()))
    {
        hq_db::value_items::emit(db, &pull_item(age, &week))?;
        info!(
            days = age.as_secs() / 86_400,
            "backup-digest: told the owner a computer stopped copying backups"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn count(db: &Database) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE source_task = ?1",
                [BACKUP_DIGEST_SOURCE],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn no_backup_set_up_is_one_item_that_says_so() {
        let item = digest_item(&Health::NotSetUp, "2026-W49").unwrap();
        assert_eq!(item.title, "No backup is set up");
        assert!(item.body.starts_with("No backup is set up."));
        assert!(item.body.contains("never sends them anywhere"));
        assert_eq!(item.dedup_key.as_deref(), Some("backup-2026-W49"));
        assert_eq!(item.source_task, BACKUP_DIGEST_SOURCE);
    }

    #[test]
    fn a_stale_backup_says_how_many_days_and_a_none_yet_one_says_none() {
        let stale = Health::Stale {
            age: Duration::from_secs(6 * 86400),
            failed: true,
        };
        let item = digest_item(&stale, "2026-W49").unwrap();
        assert_eq!(item.title, "Last backup 6 days ago");
        assert!(item.body.contains("The last backup was 6 days ago."));
        assert!(item.body.contains("hq backup status"));
        let none = digest_item(&Health::NoneYet { failed: false }, "2026-W49").unwrap();
        assert_eq!(none.title, "No backup written yet");
    }

    #[test]
    fn a_recent_backup_is_not_worth_an_item() {
        let fresh = Health::Fresh {
            age: Duration::from_secs(3600),
        };
        assert!(digest_item(&fresh, "2026-W49").is_none());
    }

    #[tokio::test]
    async fn the_switch_turns_it_off_and_one_week_gives_one_item() {
        let db = Database::open_memory().unwrap();
        let mut config = HqConfig::default();
        config.backup.enabled = false;
        config.backup.dir = None;
        config.daemon.backup_digest = false;
        run_backup_digest(&db, &config).await.unwrap();
        assert_eq!(count(&db), 0);
        config.daemon.backup_digest = true;
        run_backup_digest(&db, &config).await.unwrap();
        run_backup_digest(&db, &config).await.unwrap();
        assert_eq!(count(&db), 1, "the same week does not repeat");
    }

    #[test]
    fn a_stopped_pull_is_one_item_a_week_that_names_the_days_and_the_fix() {
        let item = pull_item(std::time::Duration::from_secs(5 * 86_400), "2026-W49");
        assert_eq!(item.title, "A computer stopped copying backups");
        assert!(item.body.contains("5 days ago"));
        assert!(item.body.contains("hq backup pull --schedule"));
        assert_eq!(item.dedup_key.as_deref(), Some("backup-pull-2026-W49"));
        assert!(item.title.len() <= 40);
    }

    #[tokio::test]
    async fn a_folder_with_a_recent_backup_posts_nothing() {
        let db = Database::open_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hq-backup-20261203T060000Z.hqbak"), b"x").unwrap();
        let mut config = HqConfig::default();
        config.backup.enabled = true;
        config.backup.dir = Some(dir.path().to_path_buf());
        run_backup_digest(&db, &config).await.unwrap();
        assert_eq!(count(&db), 0);
    }
}
