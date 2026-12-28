//! The daily queue tidy (`tasks.tidy`) and its weekly list for the owner. In `report` mode, the
//! default, it changes nothing and says what it would do. The rules live in
//! `hq_db::tasks` (`tidy.rs`); nothing here reads more of a task than the list shows.

use anyhow::Result;
use chrono::Datelike;
use hq_core::config::{HqConfig, StalePassMode, TidyConfig};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::tasks::{self as t, OwnerWait, TidyCounts};
use rusqlite::Connection;
use tracing::info;

/// A `task_` source, so it is filed with Tasks and shown to the owner.
pub const TIDY_SOURCE: &str = "task_tidy_digest";
/// Waiting tasks named in one list; the count covers the rest.
const MAX_NAMED: usize = 10;
const MAX_REASON_CHARS: usize = 100;

/// What one run would move, or has this week.
#[derive(Debug, Default)]
struct Pending {
    quiet: usize,
    stuck: usize,
    parents: usize,
    waits: usize,
    archive: usize,
}

impl Pending {
    fn total(&self) -> usize {
        self.quiet + self.stuck + self.parents + self.waits + self.archive
    }
}

fn keep_tags(config: &HqConfig) -> Vec<String> {
    let mut keep = config.tasks.verification.tier2_tags.clone();
    keep.extend(["privacy".to_string(), "legal".to_string()]);
    keep
}

fn pending(conn: &Connection, rules: &TidyConfig, keep: &[String], ttl: i64) -> Result<Pending> {
    Ok(Pending {
        quiet: t::quiet_to_dos(conn, rules.shelve_after_days, keep, ttl)?.len(),
        stuck: t::stuck_blocked(conn, rules.blocked_after_hours, ttl)?.len(),
        parents: t::finished_parents(conn, ttl)?.len(),
        waits: t::long_waits(conn, rules.waiting_park_days)?.len(),
        archive: t::long_shelved(conn, rules.archive_after_days)?.len(),
    })
}

fn apply(conn: &Connection, rules: &TidyConfig, keep: &[String], ttl: i64) -> Result<()> {
    let stuck = t::stuck_blocked(conn, rules.blocked_after_hours, ttl)?;
    t::move_tidied(conn, &stuck, t::STATUS_TO_DO, t::RELEASED_COMMENT)?;
    let parents = t::finished_parents(conn, ttl)?;
    t::move_tidied(
        conn,
        &parents,
        t::STATUS_READY_FOR_REVIEW,
        t::ROLLED_UP_COMMENT,
    )?;
    for parent in &parents {
        t::leave_parent_to_owner(conn, &parent.task_id)?;
    }
    t::park_long_waits(conn, rules.waiting_park_days)?;
    let quiet = t::quiet_to_dos(conn, rules.shelve_after_days, keep, ttl)?;
    t::shelve_quiet(conn, &quiet, t::QUIET_REASON)?;
    for task in t::long_shelved(conn, rules.archive_after_days)? {
        if let Err(e) = t::archive_task(conn, &task.task_id, false, t::STALE_PASS_ACTOR) {
            tracing::debug!(task = %task.display_id, "task-tidy: not archived: {e:#}");
        }
    }
    Ok(())
}

fn digest_body(
    mode: StalePassMode,
    waits: &[OwnerWait],
    pending: &Pending,
    done: &TidyCounts,
) -> Option<String> {
    let mut body = String::new();
    if !waits.is_empty() {
        body.push_str(&format!("Waiting on you: {}.\n", waits.len()));
        for wait in waits.iter().take(MAX_NAMED) {
            let reason: String = wait.reason.chars().take(MAX_REASON_CHARS).collect();
            body.push_str(&format!(
                "- {} {} ({} days): {reason}\n",
                wait.display_id, wait.title, wait.days
            ));
        }
    }
    if mode == StalePassMode::Apply && !done.is_empty() {
        body.push_str(&format!(
            "This week HQ shelved {} quiet to-dos, returned {} stuck blocked tasks to to_do, moved {} finished parents to review, parked {} long waits and archived {}. Each can be undone.\n",
            done.shelved, done.released, done.rolled_up, done.parked_waits, done.archived
        ));
    }
    if mode == StalePassMode::Report && pending.total() > 0 {
        body.push_str(&format!(
            "The queue tidy is only reporting. Turned on, it would now shelve {} quiet to-dos, return {} stuck blocked tasks to to_do, move {} finished parents to review, park {} long waits and archive {}.\n",
            pending.quiet, pending.stuck, pending.parents, pending.waits, pending.archive
        ));
    }
    (!body.is_empty()).then_some(body)
}

/// Daily. Moves only what `tasks.tidy.mode: apply` allows; the list is raised once a week.
pub async fn run_task_tidy(db: &Database, config: &HqConfig) -> Result<()> {
    let rules = &config.tasks.tidy;
    if rules.mode == StalePassMode::Off {
        return Ok(());
    }
    let ttl = i64::try_from(config.tasks.lease_ttl()).unwrap_or(i64::MAX);
    let keep = keep_tags(config);
    let body = db.with_conn(|c| {
        if rules.mode == StalePassMode::Apply {
            apply(c, rules, &keep, ttl)?;
        }
        let waits = t::owner_waits(c)?;
        let (pending, done) = match rules.mode {
            StalePassMode::Apply => (Pending::default(), t::tidy_counts_since(c, 7)?),
            _ => (pending(c, rules, &keep, ttl)?, TidyCounts::default()),
        };
        Ok(digest_body(rules.mode, &waits, &pending, &done))
    })?;
    if let Some(body) = body {
        let week = chrono::Utc::now().iso_week();
        let item = ValueItem::new(
            TIDY_SOURCE,
            ValueKind::Fyi,
            "Your task queue this week",
            body,
        )
        .with_dedup_key(format!("task-tidy-{}-{}", week.year(), week.week()))
        .with_link("/tasks");
        hq_db::value_items::emit(db, &item)?;
        info!("task-tidy: weekly list raised or already there");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tasks::{NewTask, create_initiative, create_task, get_task};

    fn db_with_old_to_do() -> Database {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            create_initiative(
                c, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
            )?;
            create_task(
                c,
                "old",
                "in-1",
                &NewTask {
                    title: "old",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            c.execute(
                "UPDATE task_last_activity SET at = datetime('now', '-90 days')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    fn config(mode: StalePassMode) -> HqConfig {
        let mut config = HqConfig::default();
        config.tasks.tidy.mode = mode;
        config
    }

    fn shelved(db: &Database) -> bool {
        db.with_conn(|c| Ok(get_task(c, "old")?.unwrap().shelved_at.is_some()))
            .unwrap()
    }

    fn lists(db: &Database) -> Vec<String> {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT body FROM value_items WHERE source_task = ?1")?;
            let rows = stmt
                .query_map([TIDY_SOURCE], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
        .unwrap()
    }

    #[tokio::test]
    async fn the_default_only_reports_and_reports_once_a_week() {
        let db = db_with_old_to_do();
        let cfg = HqConfig::default();
        run_task_tidy(&db, &cfg).await.unwrap();
        run_task_tidy(&db, &cfg).await.unwrap();
        assert!(!shelved(&db));
        let lists = lists(&db);
        assert_eq!(lists.len(), 1);
        assert!(
            lists[0].contains("would now shelve 1 quiet to-dos"),
            "{}",
            lists[0]
        );
    }

    #[tokio::test]
    async fn apply_shelves_and_says_what_it_did() {
        let db = db_with_old_to_do();
        run_task_tidy(&db, &config(StalePassMode::Apply))
            .await
            .unwrap();
        assert!(shelved(&db));
        assert!(lists(&db)[0].contains("shelved 1 quiet to-dos"));
    }

    #[tokio::test]
    async fn off_does_nothing() {
        let db = db_with_old_to_do();
        run_task_tidy(&db, &config(StalePassMode::Off))
            .await
            .unwrap();
        assert!(!shelved(&db));
        assert!(lists(&db).is_empty());
    }

    #[test]
    fn the_list_is_the_owners_to_see() {
        use hq_db::inbox_prefs::{Audience, audience};
        assert_eq!(audience(TIDY_SOURCE, false, false), Audience::Owner);
    }
}
