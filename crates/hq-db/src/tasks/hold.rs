//! Holds: `parked` and `proposed`. A held task is never offered by the queue, never counted as
//! work that could start, never swept as stale, and a claim on it is refused. Only the owner, or
//! a rule that names itself, lifts a hold. Shelving alone does not hold (see `shelf.rs`):
//! shelving is the owner's view tidy-up and any claim brings a shelved task back, which is what
//! made parking by shelving leak.

use super::*;

pub const HOLD_PARKED: &str = "parked";
pub const HOLD_PROPOSED: &str = "proposed";
/// The tag an intake source puts on a task it proposes; lifting the hold takes it off.
pub const TAG_PROPOSED: &str = "intake-proposed";

/// SQL term for "this task row (alias `t`) holds nothing", for every query that decides what
/// work could be picked up or counted as open.
pub(super) const NOT_HELD: &str = "t.hold IS NULL";

fn hold_row(conn: &Connection, task_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT hold FROM tasks WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// The hold on a task, if any.
pub fn hold_of(conn: &Connection, task_id: &str) -> Result<Option<String>> {
    hold_row(conn, task_id)
}

/// Refuses work on a held task, saying who may lift it.
pub(super) fn refuse_if_held(task: &Task) -> Result<()> {
    if let Some(hold) = &task.hold {
        anyhow::bail!(
            "{} is {hold}: only the owner, or a rule that names itself, can lift it (task_unshelve); \
             it is not offered to agents until then",
            task.display_id
        );
    }
    Ok(())
}

fn log(
    conn: &Connection,
    task_id: &str,
    action: &str,
    hold: &str,
    by: &str,
    reason: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO task_hold_log (task_id, action, hold, by, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![task_id, action, hold, by, reason],
    )?;
    Ok(())
}

/// Sets a hold on one task row and records it. The caller has already decided the task may be
/// held (not removed, not leased).
pub(super) fn set_task_hold(
    conn: &Connection,
    task_id: &str,
    hold: &str,
    by: &str,
    reason: Option<&str>,
) -> Result<()> {
    debug_assert!(hold == HOLD_PARKED || hold == HOLD_PROPOSED);
    conn.execute(
        "UPDATE tasks SET hold = ?1, hold_at = datetime('now'), hold_by = ?2, hold_reason = ?3 \
         WHERE id = ?4",
        params![hold, by, reason, task_id],
    )?;
    let action = if hold == HOLD_PROPOSED {
        "propose"
    } else {
        "park"
    };
    log(conn, task_id, action, hold, by, reason)
}

/// Clears a task's hold, if it has one, and records who lifted it. Returns whether one was lifted.
pub(super) fn clear_task_hold(conn: &Connection, task_id: &str, by: &str) -> Result<bool> {
    let Some(hold) = hold_row(conn, task_id)? else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE tasks SET hold = NULL, hold_at = NULL, hold_by = NULL, hold_reason = NULL \
         WHERE id = ?1",
        params![task_id],
    )?;
    if hold == HOLD_PROPOSED {
        conn.execute(
            "DELETE FROM task_tags WHERE task_id = ?1 AND tag = ?2",
            params![task_id, TAG_PROPOSED],
        )?;
    }
    log(conn, task_id, "lift", &hold, by, None)?;
    Ok(true)
}

/// Marks a task an intake source suggested. It is shelved from the everyday lists' point of view
/// only by the owner's choice; the hold alone keeps it out of the queue and the open counts
/// until `lift_holds` accepts it.
pub fn propose_task(
    conn: &Connection,
    task_ref: &str,
    by: &str,
    reason: Option<&str>,
) -> Result<()> {
    in_write_tx(conn, |conn| {
        let task =
            get_task(conn, task_ref)?.ok_or_else(|| anyhow::anyhow!("no task '{task_ref}'"))?;
        if task.archived_at.is_some() {
            anyhow::bail!("{} is deleted", task.display_id);
        }
        set_task_hold(conn, &task.id, HOLD_PROPOSED, by, reason)?;
        changed_outside_tx(conn);
        Ok(())
    })
}

/// Parks tasks: shelved from the lists and held out of every queue. `by` is the owner, an agent
/// that parks its own work, or a rule's name. A task someone is working on, an already held one
/// and a removed one are skipped and reported.
pub fn park_tasks(
    conn: &Connection,
    refs: &[String],
    by: &str,
    reason: Option<&str>,
) -> Result<ShelveOutcome> {
    shelve_tasks_as(conn, refs, Some((by, reason)))
}

/// Lifts holds (and the shelf stamp that parking set) from the named tasks. `by` is the owner or
/// the rule doing it. Tasks without a hold are skipped.
pub fn lift_holds(conn: &Connection, refs: &[String], by: &str) -> Result<ShelveOutcome> {
    unshelve_tasks_as(conn, refs, Some(by))
}

/// Ids among `refs` that carry a hold, for a caller that may not lift one.
pub fn held_among(conn: &Connection, refs: &[String]) -> Result<Vec<String>> {
    let mut held = Vec::new();
    for task_ref in refs {
        if let Some(task) = get_task(conn, task_ref)?
            && hold_row(conn, &task.id)?.is_some()
        {
            held.push(task.display_id);
        }
    }
    Ok(held)
}

/// One row of the hold log.
#[derive(Debug, Clone, Serialize)]
pub struct HoldLogRow {
    pub action: String,
    pub hold: String,
    pub by: String,
    pub reason: Option<String>,
    pub at: String,
}

/// Every hold set or lifted on a task, oldest first.
pub fn hold_log(conn: &Connection, task_id: &str) -> Result<Vec<HoldLogRow>> {
    let mut stmt = conn.prepare(
        "SELECT action, hold, by, reason, at FROM task_hold_log WHERE task_id = ?1 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![task_id], |r| {
            Ok(HoldLogRow {
                action: r.get(0)?,
                hold: r.get(1)?,
                by: r.get(2)?,
                reason: r.get(3)?,
                at: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
