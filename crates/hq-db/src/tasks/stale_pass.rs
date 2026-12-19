//! The daily stale pass: what HQ does about work nobody is doing, so the owner never has to.
//!
//! Two parts. `release_idle_in_progress` puts an in-progress task back to `to_do` when nobody holds
//! it and nothing has touched it for the staleness window, unless it has open sub-tasks or a
//! checkpoint (a session left it half done, which is a decision for HQ, not a sweep). `backlog_by_initiative`
//! only counts: how many old `to_do` and review tasks would be parked, and how many are kept
//! because age alone is not abandonment (assigned, dated, linked, long-horizon, high priority or
//! sensitive). It reads status, dates and links, never the text of a task.

use super::stale::last_activity_sql;
use super::*;

/// The actor recorded on a status move the pass makes.
pub const STALE_PASS_ACTOR: &str = "hq-stale-pass";

/// Most idle tasks one run reads, so a huge backlog is worked off over a few days.
const MAX_RELEASE_SCAN: usize = 500;

/// A task the pass looked at in progress, and what it did or would do.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReleaseOutcome {
    /// Moved to `to_do`, or would be when the run only reports.
    pub released: Vec<String>,
    /// Left because a sub-task is still open.
    pub kept_open_subtasks: Vec<String>,
    /// Left because a session saved a checkpoint to resume from.
    pub kept_checkpoint: Vec<String>,
    /// A move that failed or lost a race with a writer (the task changed meanwhile).
    pub failed: Vec<String>,
}

/// Idle in-progress tasks nobody holds, released to `to_do` when `apply` is set. Always lists what
/// it would do, so a report-only run says the same thing an applying one does.
pub fn release_idle_in_progress(
    conn: &Connection,
    stale_after_hours: i64,
    ttl_secs: i64,
    apply: bool,
) -> Result<ReleaseOutcome> {
    let stale = stale_tasks(conn, stale_after_hours, ttl_secs, MAX_RELEASE_SCAN)?;
    let mut out = ReleaseOutcome {
        released: Vec::new(),
        kept_open_subtasks: Vec::new(),
        kept_checkpoint: Vec::new(),
        failed: Vec::new(),
    };
    for task in stale {
        let open_children: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE parent_task_id = ?1 AND archived_at IS NULL \
             AND status <> 'complete'",
            params![task.task_id],
            |r| r.get(0),
        )?;
        if open_children > 0 {
            out.kept_open_subtasks.push(task.display_id);
            continue;
        }
        let checkpoints: i64 = conn.query_row(
            "SELECT COUNT(*) FROM task_checkpoints WHERE task_id = ?1",
            params![task.task_id],
            |r| r.get(0),
        )?;
        if checkpoints > 0 {
            out.kept_checkpoint.push(task.display_id);
            continue;
        }
        if !apply {
            out.released.push(task.display_id);
            continue;
        }
        let patch = TaskPatch {
            status: Some(STATUS_TO_DO.to_string()),
            ..Default::default()
        };
        let ctx = WriteCtx {
            actor: Some(STALE_PASS_ACTOR),
            ..Default::default()
        };
        match update_task_as(conn, &task.task_id, &patch, Some(STATUS_IN_PROGRESS), &ctx) {
            Ok(_) => out.released.push(task.display_id),
            Err(_) => out.failed.push(task.display_id),
        }
    }
    Ok(out)
}

/// The actor recorded on a status move the owner's "park all" tap makes.
pub const PARK_ACTOR: &str = "hq-brief-park";

/// Most tasks one park reads and moves.
const MAX_PARK: usize = 200;

/// What the brief's cleanup row counts: in-progress tasks nobody holds and nothing touched for
/// `stale_after_hours`, and the whole days the oldest has been quiet. A task with open sub-tasks
/// is left out, as it is when parking, so the number on the row is the number a tap moves.
pub fn parkable(conn: &Connection, stale_after_hours: i64, ttl_secs: i64) -> Result<(usize, i64)> {
    let mut count = 0;
    let mut oldest_hours = 0;
    for task in stale_tasks(conn, stale_after_hours, ttl_secs, MAX_PARK)? {
        if has_open_children(conn, &task.task_id)? {
            continue;
        }
        count += 1;
        oldest_hours = oldest_hours.max(task.idle_hours);
    }
    Ok((count, oldest_hours / 24))
}

fn has_open_children(conn: &Connection, task_id: &str) -> Result<bool> {
    let open: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tasks WHERE parent_task_id = ?1 AND archived_at IS NULL \
         AND status <> 'complete'",
        params![task_id],
        |r| r.get(0),
    )?;
    Ok(open > 0)
}

/// What a park did.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct ParkOutcome {
    /// Moved back to `to_do`. Each keeps its checkpoint, so a helper that resumes it starts from it.
    pub parked: Vec<String>,
    /// A move that failed or lost a race with a writer (the task changed meanwhile).
    pub failed: Vec<String>,
}

/// The owner's "park all": every task [`parkable`] counts goes back to `to_do`. Unlike the daily
/// pass, a task with a checkpoint is moved too, because the owner chose to, and the checkpoint stays
/// on it. Each move is conditional on the task still being in progress, so one a helper picked up
/// meanwhile is left alone.
pub fn park_idle_in_progress(
    conn: &Connection,
    stale_after_hours: i64,
    ttl_secs: i64,
) -> Result<ParkOutcome> {
    let mut out = ParkOutcome::default();
    for task in stale_tasks(conn, stale_after_hours, ttl_secs, MAX_PARK)? {
        if has_open_children(conn, &task.task_id)? {
            continue;
        }
        let patch = TaskPatch {
            status: Some(STATUS_TO_DO.to_string()),
            ..Default::default()
        };
        let ctx = WriteCtx {
            actor: Some(PARK_ACTOR),
            ..Default::default()
        };
        match update_task_as(conn, &task.task_id, &patch, Some(STATUS_IN_PROGRESS), &ctx) {
            Ok(_) => out.parked.push(task.display_id),
            Err(_) => out.failed.push(task.display_id),
        }
    }
    Ok(out)
}

/// Old work in one list that the pass would park, and what it keeps.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InitiativeBacklog {
    pub initiative_id: String,
    pub name: String,
    pub id_prefix: String,
    /// Untouched for the window and nothing says it matters: a candidate to park.
    pub would_park: i64,
    /// Untouched for the window but kept (see `PROTECTED_SQL`).
    pub kept: i64,
}

/// Why a task is never parked on age alone. The terms read the task row `t`.
const PROTECTED_SQL: &str = "\
    EXISTS (SELECT 1 FROM task_assignees a WHERE a.task_id = t.id) \
 OR (t.due_date IS NOT NULL AND date(t.due_date) >= date('now', '-30 days')) \
 OR (t.start_date IS NOT NULL AND date(t.start_date) > date('now')) \
 OR EXISTS (SELECT 1 FROM tasks c WHERE c.parent_task_id = t.id AND c.archived_at IS NULL AND c.status <> 'complete') \
 OR EXISTS (SELECT 1 FROM task_dependencies d WHERE d.task_id = t.id OR d.depends_on_task_id = t.id) \
 OR t.long_horizon = 1 \
 OR t.priority IN ('urgent', 'high')";

/// Counts per list of tasks in `status` untouched for `days` days, split into those the pass would
/// park and those it keeps. A task with a tag in `keep_tags` is always kept. Shelved and archived
/// tasks and shelved lists are skipped, so a second run does not count work already parked.
pub fn backlog_by_initiative(
    conn: &Connection,
    status: &str,
    days: u32,
    keep_tags: &[String],
) -> Result<Vec<InitiativeBacklog>> {
    let activity = last_activity_sql("t");
    let tag_term = if keep_tags.is_empty() {
        String::new()
    } else {
        let marks = vec!["?"; keep_tags.len()].join(", ");
        format!(
            " OR EXISTS (SELECT 1 FROM task_tags g WHERE g.task_id = t.id AND lower(g.tag) IN ({marks}))"
        )
    };
    let sql = format!(
        "SELECT i.id, i.name, i.id_prefix, \
                COALESCE(SUM(CASE WHEN x.protected = 0 THEN 1 ELSE 0 END), 0), \
                COALESCE(SUM(CASE WHEN x.protected = 1 THEN 1 ELSE 0 END), 0) \
         FROM ( \
            SELECT t.initiative_id AS initiative_id, \
                   CASE WHEN ({PROTECTED_SQL}{tag_term}) THEN 1 ELSE 0 END AS protected, \
                   {activity} AS last_activity \
            FROM tasks t \
            JOIN initiatives ii ON ii.id = t.initiative_id AND ii.shelved_at IS NULL \
            WHERE t.status = ?1 AND t.archived_at IS NULL AND t.shelved_at IS NULL \
         ) x JOIN initiatives i ON i.id = x.initiative_id \
         WHERE x.last_activity < datetime('now', ?2) \
         GROUP BY i.id ORDER BY 4 DESC, i.name"
    );
    let mut args: Vec<Box<dyn rusqlite::types::ToSql>> = vec![
        // Parameter numbering: the tag marks inside the subquery are anonymous and come first in
        // the text, so they bind before ?1 and ?2 are used again below.
    ];
    for tag in keep_tags {
        args.push(Box::new(tag.to_lowercase()));
    }
    // Anonymous `?` and numbered `?1`/`?2` must not be mixed, so rewrite to all-numbered.
    let (sql, args) = number_params(sql, args, status, days);
    let refs: Vec<&dyn rusqlite::types::ToSql> = args.iter().map(|b| b.as_ref()).collect();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(refs.as_slice(), |r| {
            Ok(InitiativeBacklog {
                initiative_id: r.get(0)?,
                name: r.get(1)?,
                id_prefix: r.get(2)?,
                would_park: r.get(3)?,
                kept: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Turns the anonymous tag marks into numbered ones after `?1` (status) and `?2` (age), and
/// returns the parameters in that order.
fn number_params(
    sql: String,
    tags: Vec<Box<dyn rusqlite::types::ToSql>>,
    status: &str,
    days: u32,
) -> (String, Vec<Box<dyn rusqlite::types::ToSql>>) {
    let mut numbered = String::with_capacity(sql.len());
    let mut next = 3;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '?' && !chars.peek().is_some_and(|n| n.is_ascii_digit()) {
            numbered.push_str(&format!("?{next}"));
            next += 1;
        } else {
            numbered.push(c);
        }
    }
    let mut args: Vec<Box<dyn rusqlite::types::ToSql>> = vec![
        Box::new(status.to_string()),
        Box::new(format!("-{days} days")),
    ];
    args.extend(tags);
    (numbered, args)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{make, new_task, setup};
    use super::*;
    use crate::Database;

    fn age(db: &Database, id: &str, days: i64) {
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET updated_at = datetime('now', ?1), created_at = datetime('now', ?1) WHERE id = ?2",
                params![format!("-{days} days"), id],
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn start(db: &Database, id: &str) {
        db.with_conn(|c| {
            let patch = TaskPatch {
                status: Some(STATUS_IN_PROGRESS.into()),
                ..Default::default()
            };
            update_task(c, id, &patch, None)?;
            Ok(())
        })
        .unwrap();
    }

    fn status(db: &Database, id: &str) -> String {
        db.with_conn(|c| Ok(get_task(c, id)?.unwrap().status))
            .unwrap()
    }

    #[test]
    fn idle_work_is_released_and_report_only_changes_nothing() {
        let (db, init) = setup();
        make(&db, "idle", &init, None).unwrap();
        start(&db, "idle");
        age(&db, "idle", 10);

        let report = db
            .with_conn(|c| release_idle_in_progress(c, 72, 900, false))
            .unwrap();
        assert_eq!(report.released.len(), 1);
        assert_eq!(status(&db, "idle"), STATUS_IN_PROGRESS);

        let done = db
            .with_conn(|c| release_idle_in_progress(c, 72, 900, true))
            .unwrap();
        assert_eq!(done.released, report.released);
        assert_eq!(status(&db, "idle"), STATUS_TO_DO);
    }

    #[test]
    fn recent_work_a_checkpoint_and_open_subtasks_are_left_alone() {
        let (db, init) = setup();
        make(&db, "fresh", &init, None).unwrap();
        start(&db, "fresh");
        make(&db, "parent", &init, None).unwrap();
        start(&db, "parent");
        make(&db, "child", &init, Some("parent")).unwrap();
        make(&db, "resumable", &init, None).unwrap();
        start(&db, "resumable");
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO task_checkpoints (task_id, actor, summary, next_step) VALUES ('resumable', 'a', 's', 'n')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        for id in ["parent", "resumable"] {
            age(&db, id, 10);
        }
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET updated_at = datetime('now', '-10 days') WHERE id = 'child'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let out = db
            .with_conn(|c| release_idle_in_progress(c, 72, 900, true))
            .unwrap();
        assert!(out.released.is_empty(), "{out:?}");
        assert_eq!(out.kept_open_subtasks.len(), 1);
        assert_eq!(out.kept_checkpoint.len(), 1);
        assert_eq!(status(&db, "fresh"), STATUS_IN_PROGRESS);
    }

    #[test]
    fn park_all_counts_what_it_moves_and_moves_a_checkpointed_task_the_daily_pass_keeps() {
        let (db, init) = setup();
        for id in ["old", "older", "resumable", "fresh", "parent"] {
            make(&db, id, &init, None).unwrap();
            start(&db, id);
        }
        make(&db, "child", &init, Some("parent")).unwrap();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO task_checkpoints (task_id, actor, summary, next_step) VALUES ('resumable', 'a', 's', 'n')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        age(&db, "old", 20);
        age(&db, "older", 82);
        age(&db, "resumable", 30);
        age(&db, "parent", 40);
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET updated_at = datetime('now', '-40 days') WHERE id = 'child'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        // 14 days: the three quiet ones; "fresh" is recent and "parent" has an open sub-task.
        let (count, oldest) = db.with_conn(|c| parkable(c, 14 * 24, 900)).unwrap();
        assert_eq!((count, oldest), (3, 82));

        let out = db
            .with_conn(|c| park_idle_in_progress(c, 14 * 24, 900))
            .unwrap();
        assert_eq!(out.parked.len(), 3, "{out:?}");
        assert!(out.failed.is_empty());
        for id in ["old", "older", "resumable"] {
            assert_eq!(status(&db, id), STATUS_TO_DO, "{id}");
        }
        assert_eq!(status(&db, "fresh"), STATUS_IN_PROGRESS);
        assert_eq!(status(&db, "parent"), STATUS_IN_PROGRESS);
        // The checkpoint stays, so a helper that resumes the task starts from it.
        let kept: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM task_checkpoints WHERE task_id = 'resumable'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(kept, 1);
        // Nothing is left to count, so a second tap moves nothing.
        assert_eq!(db.with_conn(|c| parkable(c, 14 * 24, 900)).unwrap().0, 0);
    }

    #[test]
    fn age_alone_parks_plain_work_but_not_what_matters() {
        let (db, init) = setup();
        let tags = ["security".to_string()];
        let plain = ["plain", "urgent_one", "dated", "sec", "assigned"];
        for id in plain {
            let t = if id == "sec" { &tags[..] } else { &[] };
            db.with_conn(|c| create_task(c, id, &init, &new_task(id, t)))
                .unwrap();
            age(&db, id, 90);
        }
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET priority = 'high' WHERE id = 'urgent_one'",
                [],
            )?;
            c.execute(
                "UPDATE tasks SET due_date = date('now', '+3 days') WHERE id = 'dated'",
                [],
            )?;
            c.execute(
                "INSERT INTO task_assignees (task_id, assignee) VALUES ('assigned', 'x')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        make(&db, "young", &init, None).unwrap();

        let keep = vec!["security".to_string()];
        let rows = db
            .with_conn(|c| backlog_by_initiative(c, STATUS_TO_DO, 30, &keep))
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].would_park, rows[0].kept), (1, 4), "{rows:?}");

        // Parked work is not counted again.
        db.with_conn(|c| {
            c.execute(
                "UPDATE tasks SET shelved_at = datetime('now') WHERE id = 'plain'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let rows = db
            .with_conn(|c| backlog_by_initiative(c, STATUS_TO_DO, 30, &keep))
            .unwrap();
        assert_eq!(rows[0].would_park, 0);
    }
}
