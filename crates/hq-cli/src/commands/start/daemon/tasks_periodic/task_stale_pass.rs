use anyhow::Result;
use hq_core::config::{HqConfig, StalePassMode};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::tasks::{
    InitiativeBacklog, ReleaseOutcome, STATUS_READY_FOR_REVIEW, STATUS_TO_DO,
    backlog_by_initiative, release_idle_in_progress,
};
use tracing::info;

/// Source name of the report. It is HQ's own bookkeeping, so `inbox_prefs` files it as agent
/// traffic: the owner is not told, and agents and the vault can read it.
pub const STALE_PASS_SOURCE: &str = hq_core::types::STALE_PASS_SOURCE;
/// Days a `to_do` task sits untouched before the pass counts it as a candidate to park.
pub const TO_DO_PARK_DAYS: u32 = 30;
/// Days a task waits in review with nobody verifying it before it counts as a candidate.
pub const REVIEW_PARK_DAYS: u32 = 14;
/// Lists named in one report; the totals still cover all of them.
const MAX_LISTED: usize = 8;

fn backlog_lines(label: &str, rows: &[InitiativeBacklog], out: &mut String) {
    let park: i64 = rows.iter().map(|r| r.would_park).sum();
    let kept: i64 = rows.iter().map(|r| r.kept).sum();
    if park + kept == 0 {
        return;
    }
    out.push_str(&format!("{label}: {park} would be parked, {kept} kept.\n"));
    for r in rows.iter().filter(|r| r.would_park > 0).take(MAX_LISTED) {
        out.push_str(&format!(
            "  {} ({}): {}\n",
            r.name, r.id_prefix, r.would_park
        ));
    }
}

/// The report for one run, or none when there is nothing to say. The dedup key carries the
/// date, so a restart that runs the pass twice in a day leaves one report.
pub fn report_item(
    mode: StalePassMode,
    released: &ReleaseOutcome,
    to_do: &[InitiativeBacklog],
    review: &[InitiativeBacklog],
    day: &str,
) -> Option<ValueItem> {
    let mut body = String::new();
    let verb = if mode == StalePassMode::Apply {
        "Released to to_do"
    } else {
        "Would release to to_do"
    };
    if !released.released.is_empty() {
        body.push_str(&format!(
            "{verb}: {} idle in-progress tasks nobody held.\n",
            released.released.len()
        ));
    }
    if !released.kept_open_subtasks.is_empty() || !released.kept_checkpoint.is_empty() {
        body.push_str(&format!(
            "Left in progress: {} with open sub-tasks, {} with a checkpoint to resume.\n",
            released.kept_open_subtasks.len(),
            released.kept_checkpoint.len()
        ));
    }
    if !released.failed.is_empty() {
        body.push_str(&format!(
            "{} could not be moved (changed meanwhile).\n",
            released.failed.len()
        ));
    }
    backlog_lines(
        &format!("To do, untouched {TO_DO_PARK_DAYS}+ days"),
        to_do,
        &mut body,
    );
    backlog_lines(
        &format!("In review, untouched {REVIEW_PARK_DAYS}+ days"),
        review,
        &mut body,
    );
    if body.is_empty() {
        return None;
    }
    body.push_str(
        "Nothing was deleted or completed. Parking a whole list is initiative_shelve and is undone with the same call.",
    );
    Some(
        ValueItem::new(
            STALE_PASS_SOURCE,
            ValueKind::Fyi,
            "Stale task pass".to_string(),
            body,
        )
        .with_dedup_key(format!("task-stale-pass-{day}")),
    )
}

/// Daily pass over work nobody is doing. In `apply` mode it moves idle, unheld, checkpoint-free
/// in-progress tasks back to `to_do`; everything else is counted, never changed. Reads status,
/// dates and links only: no task text goes anywhere.
pub async fn run_task_stale_pass(db: &Database, config: &HqConfig) -> Result<()> {
    let mode = config.tasks.stale_pass;
    if mode == StalePassMode::Off {
        return Ok(());
    }
    let hours = i64::try_from(config.tasks.stale_hours()).unwrap_or(i64::MAX);
    let ttl = i64::try_from(config.tasks.lease_ttl()).unwrap_or(i64::MAX);
    let mut keep: Vec<String> = config.tasks.verification.tier2_tags.clone();
    keep.extend(["privacy".to_string(), "legal".to_string()]);
    let apply = mode == StalePassMode::Apply;
    let (released, to_do, review) = db.with_conn(|c| {
        Ok((
            release_idle_in_progress(c, hours, ttl, apply)?,
            backlog_by_initiative(c, STATUS_TO_DO, TO_DO_PARK_DAYS, &keep)?,
            backlog_by_initiative(c, STATUS_READY_FOR_REVIEW, REVIEW_PARK_DAYS, &keep)?,
        ))
    })?;
    let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
    if let Some(item) = report_item(mode, &released, &to_do, &review, &day) {
        hq_db::value_items::emit(db, &item)?;
        info!(
            released = released.released.len(),
            apply, "task-stale-pass: reported idle and old work"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tasks::{
        NewTask, STATUS_IN_PROGRESS, TaskPatch, create_initiative, create_task, get_task,
        update_task,
    };

    fn db_with_idle() -> Database {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            create_initiative(c, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ")?;
            for id in ["idle", "old_todo"] {
                create_task(
                    c,
                    id,
                    "in-1",
                    &NewTask {
                        title: id,
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
            }
            let go = TaskPatch {
                status: Some(STATUS_IN_PROGRESS.into()),
                ..Default::default()
            };
            update_task(c, "idle", &go, None)?;
            c.execute(
                "UPDATE tasks SET updated_at = datetime('now', '-90 days'), created_at = datetime('now', '-90 days')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    fn config(mode: StalePassMode) -> HqConfig {
        let mut config = HqConfig::default();
        config.tasks.stale_pass = mode;
        config
    }

    fn status(db: &Database, id: &str) -> String {
        db.with_conn(|c| Ok(get_task(c, id)?.unwrap().status))
            .unwrap()
    }

    fn reports(db: &Database) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE source_task = ?1",
                [STALE_PASS_SOURCE],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    }

    #[tokio::test]
    async fn off_does_nothing() {
        let db = db_with_idle();
        run_task_stale_pass(&db, &config(StalePassMode::Off))
            .await
            .unwrap();
        assert_eq!(status(&db, "idle"), STATUS_IN_PROGRESS);
        assert_eq!(reports(&db), 0);
    }

    #[tokio::test]
    async fn report_mode_changes_nothing_and_says_so_once() {
        let db = db_with_idle();
        let cfg = config(StalePassMode::Report);
        run_task_stale_pass(&db, &cfg).await.unwrap();
        run_task_stale_pass(&db, &cfg).await.unwrap();
        assert_eq!(status(&db, "idle"), STATUS_IN_PROGRESS);
        assert_eq!(status(&db, "old_todo"), STATUS_TO_DO);
        assert_eq!(reports(&db), 1);
    }

    #[tokio::test]
    async fn apply_releases_idle_work_but_never_parks_the_backlog() {
        let db = db_with_idle();
        run_task_stale_pass(&db, &config(StalePassMode::Apply))
            .await
            .unwrap();
        assert_eq!(status(&db, "idle"), STATUS_TO_DO);
        let shelved: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM tasks WHERE shelved_at IS NOT NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(shelved, 0);
    }

    #[test]
    fn the_report_is_agent_traffic_and_not_device_only() {
        use hq_db::inbox_prefs::{Audience, audience};
        assert_eq!(audience(STALE_PASS_SOURCE, false, false), Audience::Agent);
        let empty = ReleaseOutcome {
            released: vec![],
            kept_open_subtasks: vec![],
            kept_checkpoint: vec![],
            failed: vec![],
        };
        assert!(report_item(StalePassMode::Report, &empty, &[], &[], "d").is_none());
    }
}
