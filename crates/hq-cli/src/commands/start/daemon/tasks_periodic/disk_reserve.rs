//! The daemon's half of the disk reserve (`hq_core::disk_reserve`): look at the disk every half
//! minute, make the reserve when there is room, put it back after it was given up, and say so in
//! plain words, once, when the disk is too low to hold one.
//!
//! The database layer gives the reserve up on its own, in whatever process is writing; it never
//! makes one and never speaks. This task is the one place that does both, so the owner hears
//! about a low disk once a day at most, however many processes noticed.
//!
//! Runs on every edition, the phone included, because a phone is where the storage is smallest
//! (unlike `disk-watchdog`, which looks at development folders and stays off it).

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::config::HqConfig;
use hq_core::disk_reserve::{RealDisk, Reserve, Step, reserve_path};

/// Source of the notice in the inbox.
pub const DISK_RESERVE_SOURCE: &str = "disk-reserve";
/// Start of the notice's dedup key; the day follows, so it is raised once a day at most.
pub const DISK_LOW_KEY_PREFIX: &str = "disk-low-";

pub async fn run_disk_reserve(db: &hq_db::Database, config: &HqConfig) -> Result<()> {
    let reserve = Reserve::new(
        reserve_path(&config.db_path()),
        config.disk_reserve.effective_size_mb(),
    );
    let enabled = config.disk_reserve.enabled;
    // Making the file writes tens of megabytes: not on the async threads.
    let step = tokio::task::spawn_blocking({
        let reserve = reserve.clone();
        move || reserve.tick(&RealDisk, enabled)
    })
    .await?;
    apply(db, &reserve, step, Utc::now());
    Ok(())
}

/// What a step means for the inbox. Split from the disk so the wording and the once-a-day rule
/// are tested without one.
fn apply(db: &hq_db::Database, reserve: &Reserve, step: Step, now: DateTime<Utc>) {
    match step {
        Step::Released { free_bytes } | Step::Low { free_bytes } => {
            tracing::warn!(
                free_mb = free_bytes / (1024 * 1024),
                "disk-reserve: storage is low, the reserve is not held"
            );
            let item = hq_core::types::ValueItem::new(
                DISK_RESERVE_SOURCE,
                hq_core::types::ValueKind::ActionNeeded,
                "Storage is almost full",
                notice_body(free_bytes, reserve.recreate_above()),
            )
            .with_dedup_key(format!("{DISK_LOW_KEY_PREFIX}{}", now.format("%Y%m%d")));
            if let Err(e) = hq_db::value_items::emit(db, &item) {
                tracing::warn!(error = %e, "disk-reserve: inbox notice failed");
            }
        }
        Step::Created => {
            // Back above the line: the notice is out of date.
            match hq_db::value_items::retire_waiting_numbered(db, DISK_LOW_KEY_PREFIX) {
                Ok(0) => {}
                Ok(n) => tracing::info!(retired = n, "disk-reserve: space is back, notice retired"),
                Err(e) => tracing::warn!(error = %e, "disk-reserve: could not retire the notice"),
            }
        }
        Step::CreateFailed | Step::Steady | Step::Off => {}
    }
}

fn notice_body(free_bytes: u64, back_at: u64) -> String {
    let mb = |b: u64| b / (1024 * 1024);
    format!(
        "Only about {} MB is free on the storage HQ lives on. HQ keeps a small safety space so \
         chats and notes still save when storage runs out, and that space is in use now. \
         To make room, delete things you no longer need, such as old downloads, videos or app \
         caches. HQ sets the safety space aside again by itself once about {} MB is free. \
         Nothing of yours was deleted.",
        mb(free_bytes),
        mb(back_at)
    )
}

/// Bytes the reserve holds right now, for `hq doctor`.
pub fn held_bytes(config: &HqConfig) -> u64 {
    hq_core::disk_reserve::held_bytes(&reserve_path(&config.db_path()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::value_items::list_by_state;

    const MIB: u64 = 1024 * 1024;

    fn reserve() -> Reserve {
        Reserve::new(std::path::PathBuf::from("/x/vault.db-reserve"), 32)
    }

    fn waiting(db: &hq_db::Database) -> Vec<hq_core::types::ValueItem> {
        list_by_state(db, hq_core::types::ValueState::Pending).unwrap()
    }

    #[test]
    fn a_low_disk_raises_one_notice_a_day_in_plain_words() {
        let db = hq_db::Database::open_memory().unwrap();
        let now = Utc::now();
        apply(
            &db,
            &reserve(),
            Step::Released {
                free_bytes: 70 * MIB,
            },
            now,
        );
        // Every look afterwards, from any process's release, says the same thing: no second item.
        for _ in 0..5 {
            apply(
                &db,
                &reserve(),
                Step::Low {
                    free_bytes: 50 * MIB,
                },
                now,
            );
        }
        let items = waiting(&db);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.source_task, DISK_RESERVE_SOURCE);
        assert_eq!(item.title, "Storage is almost full");
        assert!(item.body.contains("70 MB"), "{}", item.body);
        assert!(
            item.body.contains("256 MB"),
            "when it comes back: {}",
            item.body
        );
        assert!(item.body.contains("delete things you no longer need"));
        assert!(!item.body.contains('\u{2014}'), "no em dashes");
        assert_eq!(
            item.dedup_key.as_deref(),
            Some(format!("{DISK_LOW_KEY_PREFIX}{}", now.format("%Y%m%d")).as_str())
        );
    }

    #[test]
    fn a_new_day_that_is_still_low_asks_again_and_the_reserve_coming_back_clears_it() {
        let db = hq_db::Database::open_memory().unwrap();
        let day1 = Utc::now() - chrono::Duration::days(1);
        apply(
            &db,
            &reserve(),
            Step::Low {
                free_bytes: 50 * MIB,
            },
            day1,
        );
        apply(
            &db,
            &reserve(),
            Step::Low {
                free_bytes: 50 * MIB,
            },
            Utc::now(),
        );
        assert_eq!(waiting(&db).len(), 2);

        apply(&db, &reserve(), Step::Created, Utc::now());
        assert!(waiting(&db).is_empty(), "space is back, nothing to act on");
    }

    #[test]
    fn healthy_steps_say_nothing() {
        let db = hq_db::Database::open_memory().unwrap();
        for step in [Step::Steady, Step::Off, Step::CreateFailed] {
            apply(&db, &reserve(), step, Utc::now());
        }
        assert!(waiting(&db).is_empty());
    }

    #[tokio::test]
    async fn the_task_makes_the_reserve_beside_the_database_and_a_disabled_one_removes_it() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("_data")).unwrap();
        let mut config = HqConfig {
            vault_path: vault.path().to_path_buf(),
            ..HqConfig::default()
        };
        let db = hq_db::Database::open_memory().unwrap();

        // Whatever disk the test runs on, the task must not fail, and must leave nothing odd
        // behind: either a reserve of the configured size or none (a small or full disk).
        run_disk_reserve(&db, &config).await.unwrap();
        let held = held_bytes(&config);
        assert!(held == 0 || held == config.disk_reserve.effective_size_mb() * MIB);

        config.disk_reserve.enabled = false;
        run_disk_reserve(&db, &config).await.unwrap();
        assert_eq!(held_bytes(&config), 0);
    }
}
