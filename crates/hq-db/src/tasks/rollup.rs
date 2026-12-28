//! A parent with sub-tasks is not claimed. HQ moves it from what its sub-tasks do, and closes
//! it once each was accepted, so no model is asked and no agent's words are read.

use super::*;

/// The name HQ records when it moves a parent.
pub const ROLLUP_ACTOR: &str = "hq-rollup";

const HANDED_OVER_COMMENT: &str =
    "HQ moved this to review: every sub-task is handed over. It is yours to check.";

const CLOSED_COMMENT: &str = "HQ closed this: every sub-task is complete.";

/// Why a parent HQ put in review is left to the owner.
const OWNER_DECIDES: &str = "a parent moved by HQ from its sub-tasks: nothing of its own to check";

/// Sub-tasks named in a refusal.
const NAMED_IN_REFUSAL: usize = 3;

/// The SQL test for a parent HQ itself put in review, over a `tasks t` row. Its sub-tasks were
/// the work, so it is not counted, listed or swept as something waiting for a check.
macro_rules! quiet_review_sql {
    () => {
        "(t.status = 'ready_for_review' \
          AND EXISTS (SELECT 1 FROM tasks k WHERE k.parent_task_id = t.id) \
          AND COALESCE((SELECT e.actor FROM task_events e WHERE e.task_id = t.id \
                        AND e.to_status IS NOT NULL ORDER BY e.id DESC LIMIT 1), '') \
              IN ('hq-rollup', 'hq-stale-pass'))"
    };
}
pub(crate) use quiet_review_sql;

/// Handed over or done: no work of the sub-task's own is left.
fn is_finished(status: &str) -> bool {
    status == STATUS_READY_FOR_REVIEW || status == STATUS_COMPLETE
}

/// The refusal for claiming a parent that still has work in its sub-tasks. A sub-task that is
/// set aside does not count, so a parent is never left with nothing anyone can claim.
pub fn parent_claim_refusal(conn: &Connection, task: &Task) -> Result<Option<String>> {
    let open: Vec<String> = list_subtasks(conn, &task.id)?
        .into_iter()
        .filter(|s| s.hold.is_none() && !is_finished(&s.status))
        .map(|s| s.display_id)
        .collect();
    if open.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "{} has open sub-tasks, so it is not claimed: HQ moves it as they finish. Claim one of \
         them instead: {}.",
        task.display_id,
        open[..open.len().min(NAMED_IN_REFUSAL)].join(", ")
    )))
}

/// HQ will not send a parent back to its worker for having nothing to inspect.
pub fn leave_parent_to_owner(conn: &Connection, task_id: &str) -> Result<()> {
    skip_verification(conn, task_id, OWNER_DECIDES)
}

/// Keeps the parent in step after `child` moved from `from`. A parent that is set aside,
/// archived, blocked, complete or claimed by someone is left as it is.
pub(super) fn after_child_status(conn: &Connection, child: &Task, from: &str) -> Result<()> {
    let Some(parent_id) = &child.parent_task_id else {
        return Ok(());
    };
    let Some(parent) = get_task(conn, parent_id)? else {
        return Ok(());
    };
    if parent.archived_at.is_some() || parent.hold.is_some() || claimed(conn, &parent.id)? {
        return Ok(());
    }
    if child.status == STATUS_COMPLETE && may_close(conn, &parent)? {
        super::crud::close_parent(conn, &parent.id, &parent.status)?;
        add_comment(conn, &parent.id, "audit", CLOSED_COMMENT, None)?;
        return Ok(());
    }
    let to = if is_finished(&child.status) {
        // Only the step that finishes the last one moves the parent, so a parent the owner
        // sent back stays back when a finished sub-task is later completed.
        let last = !is_finished(from)
            && matches!(parent.status.as_str(), STATUS_TO_DO | STATUS_IN_PROGRESS)
            && list_subtasks(conn, &parent.id)?
                .iter()
                .all(|s| is_finished(&s.status));
        if !last {
            return Ok(());
        }
        STATUS_READY_FOR_REVIEW
    } else {
        let started = parent.status == STATUS_TO_DO && child.status == STATUS_IN_PROGRESS;
        let reopened = parent.status == STATUS_READY_FOR_REVIEW && moved_by_hq(conn, &parent.id)?;
        if !started && !reopened {
            return Ok(());
        }
        STATUS_IN_PROGRESS
    };
    let patch = TaskPatch {
        status: Some(to.to_string()),
        ..Default::default()
    };
    let ctx = WriteCtx {
        actor: Some(ROLLUP_ACTOR),
        ..Default::default()
    };
    update_task_as(conn, &parent.id, &patch, Some(&parent.status), &ctx)?;
    if to == STATUS_READY_FOR_REVIEW {
        leave_parent_to_owner(conn, &parent.id)?;
        add_comment(conn, &parent.id, "audit", HANDED_OVER_COMMENT, None)?;
    }
    Ok(())
}

/// Whether HQ may complete `parent` itself (the owner's standing yes, for parents whose
/// sub-tasks were all accepted). Left to the owner: one assigned to or waiting on them, a
/// long-running one, a tier 2 one, one with code of its own, one with an open dependency, and one
/// sent back with no work started under it since.
fn may_close(conn: &Connection, parent: &Task) -> Result<bool> {
    let open = match parent.status.as_str() {
        STATUS_TO_DO | STATUS_IN_PROGRESS => true,
        STATUS_READY_FOR_REVIEW => moved_by_hq(conn, &parent.id)?,
        _ => false,
    };
    let owners =
        |name: &str| name.eq_ignore_ascii_case("owner") || name.eq_ignore_ascii_case("you");
    if !open
        || parent.long_horizon
        || parent.assignees.iter().any(|a| owners(a))
        || parent.waiting_on.as_deref().is_some_and(owners)
        || task_tier(conn, parent, &verification_policy(conn)?)? >= 2
        || !list_subtasks(conn, &parent.id)?
            .iter()
            .all(|s| s.status == STATUS_COMPLETE)
    {
        return Ok(false);
    }
    let own_code_or_waiting: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_links WHERE task_id = ?1 AND kind IN ('commit', 'pr')) \
             OR EXISTS(SELECT 1 FROM task_work_sessions WHERE task_id = ?1 AND branch <> '') \
             OR EXISTS(SELECT 1 FROM task_dependencies d JOIN tasks b ON b.id = d.depends_on_task_id \
                       WHERE d.task_id = ?1 AND b.status <> 'complete' AND b.archived_at IS NULL)",
        params![parent.id],
        |r| r.get(0),
    )?;
    Ok(!own_code_or_waiting && !sent_back_and_untouched(conn, &parent.id)?)
}

/// Whether someone took the parent out of review and nothing under it was started afterwards.
fn sent_back_and_untouched(conn: &Connection, parent_id: &str) -> Result<bool> {
    let sent_back: Option<i64> = conn.query_row(
        "SELECT MAX(id) FROM task_events WHERE task_id = ?1 AND from_status = 'ready_for_review' \
         AND to_status <> 'complete' AND COALESCE(actor, '') NOT IN (?2, ?3)",
        params![parent_id, ROLLUP_ACTOR, STALE_PASS_ACTOR],
        |r| r.get(0),
    )?;
    let Some(sent_back) = sent_back else {
        return Ok(false);
    };
    let started_since: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_events e JOIN tasks k ON k.id = e.task_id \
         WHERE k.parent_task_id = ?1 AND e.to_status = 'in_progress' AND e.id > ?2)",
        params![parent_id, sent_back],
        |r| r.get(0),
    )?;
    Ok(!started_since)
}

fn claimed(conn: &Connection, task_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_work_sessions WHERE task_id = ?1 AND ended_at IS NULL)",
        params![task_id],
        |r| r.get(0),
    )?)
}

/// Whether the task's last status move was HQ's own.
fn moved_by_hq(conn: &Connection, task_id: &str) -> Result<bool> {
    let actor: Option<String> = conn
        .query_row(
            "SELECT actor FROM task_events WHERE task_id = ?1 AND to_status IS NOT NULL \
             ORDER BY id DESC LIMIT 1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(actor.is_some_and(|a| a == ROLLUP_ACTOR || a == STALE_PASS_ACTOR))
}
