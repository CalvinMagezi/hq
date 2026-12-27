//! The queue tidy: rules that keep the queue from filling with work nobody will do, so the owner
//! reads a weekly list instead of deciding one task at a time.
//!
//! Every function here only finds work, or makes a move that can be undone: a shelved task is
//! unshelved, an archived one restored, a released or rolled-up one moved back. Nothing is
//! completed or deleted. Whether anything moves at all is the caller's choice (`tasks.tidy.mode`).
//! Age always means real activity (`task_last_activity`), never `updated_at`.

use super::hold::{HOLD_PARKED, set_task_hold};
use super::shelf::{holder_of, subtask_holder_of};
use super::stale_pass::STALE_PASS_ACTOR;
use super::*;

/// Phrases HQ writes in the blocked reason when a helper stopped before doing the work. A task
/// blocked with one of these is waiting on a lane, not on a person.
pub const LANE_BLOCKED_AT_LAUNCH: &str = "stopped at a startup dialog";
pub const LANE_ERROR_SCREEN: &str = "stopped at an authentication or API error";
pub const LANE_LOGIN_REFRESH: &str = "could not save a refreshed login";
pub const LANE_EXITED: &str = "exited and no other session is working";
pub const LANE_RUN_FAILED: &str = "ended without finishing";
/// In the blocked reason of a task whose helper was stopped part way. Not a lane failure: a stop
/// was somebody's choice, so the tidy leaves it where it is seen.
pub const STOPPED_UNFINISHED: &str = "was stopped before it finished";
/// What a helper's own "I am blocked" starts with. Its words may quote a phrase above, so it is
/// never treated as a lane failure.
pub const REPORTED_BLOCKED: &str = "reported it is blocked";

/// The tag a task gets when it is shelved for waiting on the owner too long.
pub const NEEDS_YOU_TAG: &str = "needs-you";

/// Hold reason and comment bodies the pass writes. The weekly count reads them back.
pub const QUIET_REASON: &str = "quiet for too long";
pub const WAITED_REASON: &str = "waited on you with no answer";
pub const RELEASED_COMMENT: &str =
    "HQ returned this to to_do: nothing here needs a decision, so it should not sit blocked.";
pub const ROLLED_UP_COMMENT: &str =
    "HQ moved this to review: every sub-task is done. Complete it, or add what is still missing.";

/// The names a task waits on when it waits on the person using HQ.
const OWNER_NAMES: [&str; 2] = ["owner", "you"];

/// Most tasks one rule moves in one run, so the first run on a large backlog is a ramp.
pub const MAX_TIDY_PER_RUN: usize = 200;

/// A task a rule picked out.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TidyTask {
    pub task_id: String,
    pub display_id: String,
    pub title: String,
}

/// A task waiting on the owner.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OwnerWait {
    pub task_id: String,
    pub display_id: String,
    pub title: String,
    pub reason: String,
    pub days: i64,
}

fn tidy_task(r: &rusqlite::Row) -> rusqlite::Result<TidyTask> {
    Ok(TidyTask {
        task_id: r.get(0)?,
        display_id: r.get(1)?,
        title: r.get(2)?,
    })
}

/// When real work last happened on the task row `t`.
const ACTIVITY: &str = "datetime(COALESCE((SELECT a.at FROM task_last_activity a WHERE a.task_id = t.id), t.created_at))";
const NOT_HELD: &str =
    "NOT EXISTS (SELECT 1 FROM task_work_sessions w WHERE w.task_id = t.id AND w.ended_at IS NULL)";
const NO_OPEN_CHILD: &str = "NOT EXISTS (SELECT 1 FROM tasks c WHERE c.parent_task_id = t.id \
     AND c.archived_at IS NULL AND c.status <> 'complete')";
const ON_SHOW: &str = "t.archived_at IS NULL AND t.shelved_at IS NULL \
     AND (SELECT i.shelved_at FROM initiatives i WHERE i.id = t.initiative_id) IS NULL";

/// To-do tasks with no real activity for `days` days. Kept, whatever their age: urgent ones,
/// ones tagged with a `keep_tags` tag, the owner's own, dated and long-horizon work, a parent
/// with open sub-tasks, a task other open work waits on and one somebody holds.
pub fn quiet_to_dos(
    conn: &Connection,
    days: u32,
    keep_tags: &[String],
    ttl_secs: i64,
) -> Result<Vec<TidyTask>> {
    if days == 0 {
        return Ok(Vec::new());
    }
    expire_stale_leases(conn, ttl_secs)?;
    let keep = serde_json::to_string(
        &keep_tags
            .iter()
            .map(|t| t.to_lowercase())
            .collect::<Vec<_>>(),
    )?;
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, t.display_id, t.title FROM tasks t \
         WHERE t.status = 'to_do' AND {ON_SHOW} AND t.hold IS NULL AND t.long_horizon = 0 \
           AND COALESCE(t.priority, '') <> 'urgent' \
           AND (t.due_date IS NULL OR date(t.due_date) < date('now', '-30 days')) \
           AND (t.start_date IS NULL OR date(t.start_date) <= date('now')) \
           AND NOT EXISTS (SELECT 1 FROM task_assignees a WHERE a.task_id = t.id AND lower(a.assignee) = 'owner') \
           AND NOT EXISTS (SELECT 1 FROM task_tags g WHERE g.task_id = t.id \
                           AND lower(g.tag) IN (SELECT value FROM json_each(?1))) \
           AND NOT EXISTS (SELECT 1 FROM task_dependencies d JOIN tasks x ON x.id = d.task_id \
                           WHERE d.depends_on_task_id = t.id AND x.status <> 'complete' AND x.archived_at IS NULL) \
           AND {NO_OPEN_CHILD} AND {NOT_HELD} AND {ACTIVITY} < datetime('now', ?2) \
         ORDER BY {ACTIVITY}, t.id LIMIT {MAX_TIDY_PER_RUN}"
    ))?;
    let rows = stmt
        .query_map(params![keep, format!("-{days} days")], tidy_task)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Shelves and parks each task in `tasks`, recorded as the daily pass's doing so
/// [`long_shelved`] can tell it from one the owner shelved. A task somebody took meanwhile is left.
pub fn shelve_quiet(conn: &Connection, tasks: &[TidyTask], reason: &str) -> Result<Vec<String>> {
    in_write_tx(conn, |conn| {
        let mut done = Vec::new();
        for task in tasks {
            if holder_of(conn, &task.task_id)?.is_some()
                || subtask_holder_of(conn, &task.task_id)?.is_some()
            {
                continue;
            }
            let changed = conn.execute(
                "UPDATE tasks SET shelved_at = datetime('now') \
                 WHERE id = ?1 AND shelved_at IS NULL AND archived_at IS NULL",
                params![task.task_id],
            )?;
            if changed == 1 {
                set_task_hold(
                    conn,
                    &task.task_id,
                    HOLD_PARKED,
                    STALE_PASS_ACTOR,
                    Some(reason),
                )?;
                done.push(task.display_id.clone());
            }
        }
        Ok(done)
    })
}

/// Tasks the pass itself shelved `days` days ago that nothing has touched since. A task the
/// owner or an agent shelved is never here.
pub fn long_shelved(conn: &Connection, days: u32) -> Result<Vec<TidyTask>> {
    if days == 0 {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, t.display_id, t.title FROM tasks t \
         WHERE t.archived_at IS NULL AND t.shelved_at IS NOT NULL AND t.hold_by = ?1 \
           AND t.status <> 'complete' \
           AND datetime(t.shelved_at) < datetime('now', ?2) AND {ACTIVITY} < datetime('now', ?2) \
           AND NOT EXISTS (SELECT 1 FROM tasks c WHERE c.parent_task_id = t.id AND c.archived_at IS NULL) \
         ORDER BY t.shelved_at, t.id LIMIT {MAX_TIDY_PER_RUN}"
    ))?;
    let rows = stmt
        .query_map(
            params![STALE_PASS_ACTOR, format!("-{days} days")],
            tidy_task,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn is_lane_failure(reason: &str) -> bool {
    !reason.contains(REPORTED_BLOCKED)
        && [
            LANE_BLOCKED_AT_LAUNCH,
            LANE_ERROR_SCREEN,
            LANE_LOGIN_REFRESH,
            LANE_EXITED,
            LANE_RUN_FAILED,
        ]
        .iter()
        .any(|mark| reason.contains(mark))
}

/// Blocked tasks quiet for `hours` hours that nobody needs to decide anything about: no reason
/// and nothing waited on, or a helper that never got going. One with an unfinished dependency
/// is really blocked and stays.
pub fn stuck_blocked(conn: &Connection, hours: u64, ttl_secs: i64) -> Result<Vec<TidyTask>> {
    if hours == 0 {
        return Ok(Vec::new());
    }
    expire_stale_leases(conn, ttl_secs)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, t.display_id, t.title, COALESCE(t.blocked_reason, ''), \
                COALESCE(t.waiting_on, '') FROM tasks t \
         WHERE t.status = 'blocked' AND {ON_SHOW} AND t.hold IS NULL AND {NOT_HELD} \
           AND NOT EXISTS (SELECT 1 FROM task_dependencies d JOIN tasks x ON x.id = d.depends_on_task_id \
                           WHERE d.task_id = t.id AND x.status <> 'complete' AND x.archived_at IS NULL) \
           AND {ACTIVITY} < datetime('now', ?1) \
         ORDER BY {ACTIVITY}, t.id"
    ))?;
    let rows = stmt.query_map(params![format!("-{hours} hours")], |r| {
        Ok((
            tidy_task(r)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (task, reason, waiting) = row?;
        let unexplained = reason.trim().is_empty() && waiting.trim().is_empty();
        if (unexplained || is_lane_failure(&reason)) && out.len() < MAX_TIDY_PER_RUN {
            out.push(task);
        }
    }
    Ok(out)
}

/// Parents still in `to_do` or in progress whose sub-tasks are all complete. Each is picked up
/// once, so one the owner sends back stays back.
pub fn finished_parents(conn: &Connection, ttl_secs: i64) -> Result<Vec<TidyTask>> {
    expire_stale_leases(conn, ttl_secs)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, t.display_id, t.title FROM tasks t \
         WHERE t.status IN ('to_do', 'in_progress') AND {ON_SHOW} AND t.hold IS NULL \
           AND t.long_horizon = 0 AND {NOT_HELD} AND {NO_OPEN_CHILD} \
           AND EXISTS (SELECT 1 FROM tasks c WHERE c.parent_task_id = t.id AND c.archived_at IS NULL) \
           AND NOT EXISTS (SELECT 1 FROM task_comments m WHERE m.task_id = t.id \
                           AND m.author = 'audit' AND m.body = ?1) \
           AND NOT EXISTS (SELECT 1 FROM task_events e WHERE e.task_id = t.id \
                           AND e.actor = ?2 AND e.to_status = 'ready_for_review') \
         ORDER BY t.created_at, t.id LIMIT {MAX_TIDY_PER_RUN}"
    ))?;
    let rows = stmt
        .query_map(
            params![ROLLED_UP_COMMENT, super::rollup::ROLLUP_ACTOR],
            tidy_task,
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Moves each task to `to` as the daily pass, when it is still in the status it was found in.
/// Returns the display ids moved.
pub fn move_tidied(
    conn: &Connection,
    tasks: &[TidyTask],
    to: &str,
    comment: &str,
) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for task in tasks {
        let Some(current) = get_task(conn, &task.task_id)? else {
            continue;
        };
        let patch = TaskPatch {
            status: Some(to.to_string()),
            ..Default::default()
        };
        let ctx = WriteCtx {
            actor: Some(STALE_PASS_ACTOR),
            ..Default::default()
        };
        if update_task_as(conn, &task.task_id, &patch, Some(&current.status), &ctx).is_ok() {
            add_comment(conn, &task.task_id, "audit", comment, None)?;
            done.push(task.display_id.clone());
        }
    }
    Ok(done)
}

/// Tasks blocked on the owner, longest wait first.
pub fn owner_waits(conn: &Connection) -> Result<Vec<OwnerWait>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id, t.display_id, t.title, COALESCE(t.blocked_reason, ''), \
                CAST(julianday('now') - julianday(COALESCE(t.blocked_since, t.created_at)) AS INTEGER), \
                lower(trim(COALESCE(t.waiting_on, ''))) \
         FROM tasks t WHERE t.status = 'blocked' AND {ON_SHOW} \
         ORDER BY datetime(COALESCE(t.blocked_since, t.created_at)), t.id"
    ))?;
    let rows = stmt.query_map([], |r| {
        Ok((
            OwnerWait {
                task_id: r.get(0)?,
                display_id: r.get(1)?,
                title: r.get(2)?,
                reason: r.get(3)?,
                days: r.get(4)?,
            },
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (wait, on) = row?;
        if OWNER_NAMES.contains(&on.as_str()) {
            out.push(wait);
        }
    }
    Ok(out)
}

/// The tasks that have waited on the owner for `days` days or more with nothing happening on
/// them in that time either: a comment or an edit restarts the clock.
pub fn long_waits(conn: &Connection, days: u32) -> Result<Vec<TidyTask>> {
    if days == 0 {
        return Ok(Vec::new());
    }
    let quiet =
        format!("SELECT 1 FROM tasks t WHERE t.id = ?1 AND {ACTIVITY} <= datetime('now', ?2)");
    let mut out = Vec::new();
    for wait in owner_waits(conn)? {
        if wait.days < i64::from(days) || out.len() == MAX_TIDY_PER_RUN {
            continue;
        }
        let untouched = conn
            .query_row(
                &quiet,
                params![wait.task_id, format!("-{days} days")],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if untouched {
            out.push(TidyTask {
                task_id: wait.task_id,
                display_id: wait.display_id,
                title: wait.title,
            });
        }
    }
    Ok(out)
}

/// Shelves [`long_waits`] and tags them `needs-you`, so an undecided item does not hold the
/// queue. Returns the display ids.
pub fn park_long_waits(conn: &Connection, days: u32) -> Result<Vec<String>> {
    let due = long_waits(conn, days)?;
    let parked = shelve_quiet(conn, &due, WAITED_REASON)?;
    for task in &due {
        if parked.contains(&task.display_id) {
            conn.execute(
                "INSERT OR IGNORE INTO task_tags (task_id, tag) VALUES (?1, ?2)",
                params![task.task_id, NEEDS_YOU_TAG],
            )?;
        }
    }
    Ok(parked)
}

/// What the pass has done in the last `days` days.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct TidyCounts {
    pub shelved: i64,
    pub parked_waits: i64,
    pub released: i64,
    pub rolled_up: i64,
    pub archived: i64,
}

impl TidyCounts {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn tidy_counts_since(conn: &Connection, days: u32) -> Result<TidyCounts> {
    let since = format!("-{days} days");
    let held = |reason: &str| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE hold_by = ?1 AND hold_reason = ?2              AND datetime(hold_at) >= datetime('now', ?3)",
            params![STALE_PASS_ACTOR, reason, since],
            |r| r.get(0),
        )?)
    };
    let noted = |body: &str| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM task_comments WHERE author = 'audit' AND body = ?1              AND datetime(created_at) >= datetime('now', ?2)",
            params![body, since],
            |r| r.get(0),
        )?)
    };
    Ok(TidyCounts {
        shelved: held(QUIET_REASON)?,
        parked_waits: held(WAITED_REASON)?,
        released: noted(RELEASED_COMMENT)?,
        rolled_up: noted(ROLLED_UP_COMMENT)?,
        archived: conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE hold_by = ?1 AND datetime(archived_at) >= datetime('now', ?2)",
            params![STALE_PASS_ACTOR, since],
            |r| r.get(0),
        )?,
    })
}

/// A title as its words, lower-cased, punctuation dropped: what two filings of one task share.
/// Order matters ("move A to B" is not "move B to A") and numbers are words too.
fn title_words(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The open task in the same list, under the same parent, with the same title. Deliberately
/// narrow: a false match refuses work somebody meant to file, and looser likeness is already
/// listed to the filer as similar tasks.
pub fn open_duplicate_of(
    conn: &Connection,
    initiative_id: &str,
    parent_task_id: Option<&str>,
    title: &str,
    except: Option<&str>,
) -> Result<Option<Task>> {
    let words = title_words(title);
    if words.is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT id, title FROM tasks WHERE initiative_id = ?1 AND parent_task_id IS ?2 \
         AND id IS NOT ?3 AND archived_at IS NULL AND status <> 'complete' ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map(params![initiative_id, parent_task_id, except], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, other) = row?;
        if title_words(&other) == words {
            return get_task(conn, &id);
        }
    }
    Ok(None)
}
