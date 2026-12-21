//! Bulk park, unpark, archive and restore, in two steps so one approval covers one batch.
//!
//! `preview_bulk` picks the tasks (a list of ids or a selector), keeps what it found as a plan
//! with the version each task had, and returns a plan id and a hash of the plan. `apply_bulk`
//! runs that plan once: a task that changed since the preview is skipped and reported, never the
//! whole batch. `undo_bulk` takes back what one applied plan did, for the tasks still as the
//! batch left them. Each item goes through the same code a single call uses (`park_tasks`,
//! `lift_holds`, `archive_task`, `restore_task`), so holds, leases and the audit log behave the
//! same. Only the owner, or a rule that names itself, lifts a hold (`unpark`).

use super::hold::HOLD_PARKED;
use super::shelf::{holder_of, subtask_holder_of};
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Most tasks one plan holds.
pub const MAX_BULK_ITEMS: usize = 500;
/// How long a previewed plan can still be applied.
pub const PLAN_TTL_MINUTES: i64 = 30;
/// Largest `quiet_days`: ten years.
pub const MAX_QUIET_DAYS: u32 = 3650;
/// Most skipped tasks a preview lists by name; the rest are counted.
const SKIPPED_SHOWN: usize = 20;
/// Hex characters of the plan hash a caller has to send back.
const HASH_CHARS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkAction {
    Park,
    Unpark,
    Archive,
    Restore,
}

impl BulkAction {
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim() {
            "park" => Ok(Self::Park),
            "unpark" => Ok(Self::Unpark),
            "archive" => Ok(Self::Archive),
            "restore" => Ok(Self::Restore),
            other => {
                anyhow::bail!("unknown action '{other}', expected park, unpark, archive or restore")
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Park => "park",
            Self::Unpark => "unpark",
            Self::Archive => "archive",
            Self::Restore => "restore",
        }
    }
}

/// Which tasks a plan is about: ids, or filters (at least one), never both.
#[derive(Debug, Clone, Default)]
pub struct BulkSelector {
    pub ids: Vec<String>,
    pub initiative_id: Option<String>,
    pub space_id: Option<String>,
    pub status: Option<String>,
    pub tag: Option<String>,
    pub assignee: Option<String>,
    /// Only tasks nobody has changed for this many days.
    pub quiet_days: Option<u32>,
}

impl BulkSelector {
    fn has_filter(&self) -> bool {
        self.initiative_id.is_some()
            || self.space_id.is_some()
            || self.status.is_some()
            || self.tag.is_some()
            || self.assignee.is_some()
            || self.quiet_days.is_some()
    }
}

/// One task in a plan, with the version it had when the plan was made.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanItem {
    pub id: String,
    pub display_id: String,
    pub title: String,
    pub version: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BulkPreview {
    pub plan_id: String,
    pub plan_hash: String,
    pub action: String,
    pub count: usize,
    pub items: Vec<PlanItem>,
    pub skipped: Vec<Skipped>,
    pub skipped_total: usize,
    pub expires_in_minutes: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BulkApplied {
    pub plan_id: String,
    pub action: String,
    pub changed: Vec<String>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BulkUndone {
    pub plan_id: String,
    pub action: String,
    pub restored: Vec<String>,
    pub skipped: Vec<Skipped>,
}

/// A stored plan.
#[derive(Debug, Clone)]
pub struct BulkPlan {
    pub id: String,
    pub action: BulkAction,
    pub actor: String,
    pub reason: Option<String>,
    pub plan_hash: String,
    pub items: Vec<PlanItem>,
    pub state: String,
    pub expired: bool,
    pub applied_from: Option<String>,
    pub applied_to: Option<String>,
    pub changed: Vec<String>,
}

fn skip(task: &str, reason: impl Into<String>) -> Skipped {
    Skipped {
        task: task.to_string(),
        reason: reason.into(),
    }
}

fn clean_text(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Hash of what a plan holds: the action, who made it, why, and each task with its version. It
/// does not depend on the order, so the same set always hashes the same.
fn hash_plan(action: BulkAction, actor: &str, reason: Option<&str>, items: &[PlanItem]) -> String {
    let mut lines: Vec<String> = items
        .iter()
        .map(|i| format!("{}:{}", i.id, i.version))
        .collect();
    lines.sort();
    let mut hasher = Sha256::new();
    hasher.update(action.as_str().as_bytes());
    hasher.update(b"\n");
    hasher.update(actor.as_bytes());
    hasher.update(b"\n");
    hasher.update(reason.unwrap_or("").as_bytes());
    for line in lines {
        hasher.update(b"\n");
        hasher.update(line.as_bytes());
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex[..HASH_CHARS].to_string()
}

const SELECT_SQL: &str = "SELECT t.id FROM tasks t \
     WHERE (t.archived_at IS NOT NULL) = ?7 \
       AND (?1 IS NULL OR t.initiative_id = ?1) \
       AND (?2 IS NULL OR t.initiative_id IN (SELECT id FROM initiatives WHERE space_id = ?2)) \
       AND (?3 IS NULL OR t.status = ?3) \
       AND (?4 IS NULL OR EXISTS (SELECT 1 FROM task_tags g WHERE g.task_id = t.id AND g.tag = ?4)) \
       AND (?5 IS NULL OR EXISTS (SELECT 1 FROM task_assignees a WHERE a.task_id = t.id AND a.assignee = ?5)) \
       AND (?6 IS NULL OR t.updated_at < datetime('now', ?6)) \
       AND (?8 = 0 OR (?8 = 1 AND t.hold IS NULL) OR (?8 = 2 AND t.hold = 'parked')) \
       AND (?9 = 0 OR t.status <> 'complete') \
     ORDER BY t.updated_at, t.id LIMIT ?10";

/// Task ids the filters match for this action's starting state: parking looks at open tasks
/// that hold nothing, unparking at parked ones, archiving at tasks that are not removed,
/// restoring at removed ones. One more than the cap is read, so "too many" is known.
fn select_ids(conn: &Connection, action: BulkAction, sel: &BulkSelector) -> Result<Vec<String>> {
    let (archived, hold_mode, open_only) = match action {
        BulkAction::Park => (0, 1, 1),
        BulkAction::Unpark => (0, 2, 0),
        BulkAction::Archive => (0, 0, 0),
        BulkAction::Restore => (1, 0, 0),
    };
    let quiet = sel.quiet_days.map(|d| format!("-{d} days"));
    let mut stmt = conn.prepare(SELECT_SQL)?;
    let ids = stmt
        .query_map(
            params![
                sel.initiative_id,
                sel.space_id,
                sel.status,
                sel.tag,
                sel.assignee,
                quiet,
                archived,
                hold_mode,
                open_only,
                (MAX_BULK_ITEMS + 1) as i64
            ],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Why a task cannot take this action right now, before the rest of the plan is known.
fn refusal(conn: &Connection, task: &Task, action: BulkAction) -> Result<Option<String>> {
    let reason = match action {
        BulkAction::Park => {
            if task.archived_at.is_some() {
                Some("deleted; restore it first".to_string())
            } else if let Some(hold) = &task.hold {
                Some(format!("already {hold}"))
            } else if task.status == STATUS_COMPLETE {
                Some("complete, nothing to park".to_string())
            } else if task.shelved_at.is_some() {
                Some("already archived from the lists".to_string())
            } else {
                busy(conn, task)?
            }
        }
        BulkAction::Unpark => {
            if task.archived_at.is_some() {
                Some("deleted; restore it first".to_string())
            } else {
                match task.hold.as_deref() {
                    Some(HOLD_PARKED) => None,
                    Some(other) => {
                        Some(format!("{other}, not parked; accept it where it came from"))
                    }
                    None => Some("not parked".to_string()),
                }
            }
        }
        BulkAction::Archive => {
            if task.archived_at.is_some() {
                Some("already deleted".to_string())
            } else {
                busy(conn, task)?
            }
        }
        BulkAction::Restore => task
            .archived_at
            .is_none()
            .then(|| "not deleted".to_string()),
    };
    Ok(reason)
}

fn busy(conn: &Connection, task: &Task) -> Result<Option<String>> {
    if let Some(holder) = holder_of(conn, &task.id)? {
        return Ok(Some(format!("{holder} is working on it")));
    }
    if let Some(holder) = subtask_holder_of(conn, &task.id)? {
        return Ok(Some(format!("{holder} is working on one of its sub-tasks")));
    }
    Ok(None)
}

/// The tasks a plan will touch, in the order it applies them: sub-tasks before their parent
/// when archiving (a parent cannot go while a sub-task is still shown), parents first when
/// restoring (a sub-task cannot come back before its parent).
fn apply_order(action: BulkAction, items: &mut [(PlanItem, Option<String>)]) {
    let key = |entry: &(PlanItem, Option<String>)| entry.1.is_some();
    match action {
        BulkAction::Archive => items.sort_by_key(|entry| std::cmp::Reverse(key(entry))),
        BulkAction::Restore => items.sort_by_key(key),
        BulkAction::Park | BulkAction::Unpark => {}
    }
}

/// Makes a plan: finds the tasks, drops those that cannot take the action (and says why), stores
/// what is left, and returns it for the caller to look at. Nothing about any task changes.
pub fn preview_bulk(
    conn: &Connection,
    action: BulkAction,
    sel: &BulkSelector,
    actor: &str,
    reason: Option<&str>,
) -> Result<BulkPreview> {
    let actor = clean_text(actor, 120);
    if actor.is_empty() {
        anyhow::bail!("a bulk plan needs to know who makes it");
    }
    let reason = reason.map(|r| clean_text(r, 300)).filter(|r| !r.is_empty());
    if !sel.ids.is_empty() && sel.has_filter() {
        anyhow::bail!("give task ids or filters, not both");
    }
    if sel.ids.is_empty() && !sel.has_filter() {
        anyhow::bail!(
            "say which tasks: give ids, or at least one of initiative, space, status, tag, assignee, quiet_days"
        );
    }
    if let Some(status) = &sel.status {
        validate_status(status)?;
    }
    if sel.quiet_days.is_some_and(|d| d == 0 || d > MAX_QUIET_DAYS) {
        anyhow::bail!("quiet_days must be between 1 and {MAX_QUIET_DAYS}");
    }
    in_write_tx(conn, |conn| {
        let refs = if sel.ids.is_empty() {
            select_ids(conn, action, sel)?
        } else {
            sel.ids.clone()
        };
        if refs.len() > MAX_BULK_ITEMS {
            anyhow::bail!(
                "that is more than {MAX_BULK_ITEMS} tasks; narrow it (a list, a tag, more quiet days) or run it in parts"
            );
        }
        let mut skipped: Vec<Skipped> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut candidates: Vec<Task> = Vec::new();
        for task_ref in &refs {
            let Some(task) = get_task(conn, task_ref)? else {
                skipped.push(skip(task_ref, "not found"));
                continue;
            };
            if !seen.insert(task.id.clone()) {
                continue;
            }
            match refusal(conn, &task, action)? {
                Some(why) => skipped.push(skip(&task.display_id, why)),
                None => candidates.push(task),
            }
        }
        // What the rest of the plan decides: a task with sub-tasks goes only with all of them, and
        // a sub-task comes back only with, or after, its parent.
        let in_plan: HashSet<String> = candidates.iter().map(|t| t.id.clone()).collect();
        let mut kept: Vec<(PlanItem, Option<String>)> = Vec::new();
        for task in candidates {
            if action == BulkAction::Archive {
                let open_children: Vec<String> = subtask_ids(conn, &task.id)?
                    .into_iter()
                    .filter(|c| !in_plan.contains(c))
                    .collect();
                if !open_children.is_empty() {
                    skipped.push(skip(
                        &task.display_id,
                        format!(
                            "has {} sub-task(s) that are not in this plan",
                            open_children.len()
                        ),
                    ));
                    continue;
                }
            }
            if action == BulkAction::Restore
                && let Some(parent) = task
                    .parent_task_id
                    .as_deref()
                    .map(|p| get_task(conn, p))
                    .transpose()?
                    .flatten()
                && parent.archived_at.is_some()
                && !in_plan.contains(&parent.id)
            {
                skipped.push(skip(
                    &task.display_id,
                    format!(
                        "its parent {} is deleted and not in this plan",
                        parent.display_id
                    ),
                ));
                continue;
            }
            kept.push((
                PlanItem {
                    id: task.id.clone(),
                    display_id: task.display_id.clone(),
                    title: clean_text(&task.title, 80),
                    version: task.version,
                },
                task.parent_task_id.clone().filter(|p| in_plan.contains(p)),
            ));
        }
        if kept.is_empty() {
            let why = skipped
                .first()
                .map(|s| format!(" (for example {}: {})", s.task, s.reason))
                .unwrap_or_default();
            anyhow::bail!("nothing to {}{why}", action.as_str());
        }
        apply_order(action, &mut kept);
        let items: Vec<PlanItem> = kept.into_iter().map(|(item, _)| item).collect();
        let plan_hash = hash_plan(action, &actor, reason.as_deref(), &items);
        let plan_id = format!("bulk-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        conn.execute(
            "INSERT INTO task_bulk_plans (id, action, actor, reason, plan_hash, items, item_count) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                plan_id,
                action.as_str(),
                actor,
                reason,
                plan_hash,
                serde_json::to_string(&items)?,
                items.len() as i64
            ],
        )?;
        let skipped_total = skipped.len();
        skipped.truncate(SKIPPED_SHOWN);
        Ok(BulkPreview {
            plan_id,
            plan_hash,
            action: action.as_str().to_string(),
            count: items.len(),
            items,
            skipped,
            skipped_total,
            expires_in_minutes: PLAN_TTL_MINUTES,
        })
    })
}

/// A plan by id, with whether its preview has gone stale.
pub fn get_bulk_plan(conn: &Connection, plan_id: &str) -> Result<Option<BulkPlan>> {
    let row = conn
        .query_row(
            "SELECT id, action, actor, reason, plan_hash, items, state, \
                    created_at < datetime('now', ?2), applied_from, applied_to, changed \
               FROM task_bulk_plans WHERE id = ?1",
            params![plan_id, format!("-{PLAN_TTL_MINUTES} minutes")],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, bool>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<String>>(10)?,
                ))
            },
        )
        .optional()?;
    let Some((id, action, actor, reason, plan_hash, items, state, expired, from, to, changed)) =
        row
    else {
        return Ok(None);
    };
    Ok(Some(BulkPlan {
        id,
        action: BulkAction::parse(&action)?,
        actor,
        reason,
        plan_hash,
        items: serde_json::from_str(&items)?,
        state,
        expired,
        applied_from: from,
        applied_to: to,
        changed: changed
            .map(|c| serde_json::from_str(&c))
            .transpose()?
            .unwrap_or_default(),
    }))
}

/// The hold reason a batch leaves on the tasks it parks, so its undo can tell them from tasks
/// someone else parked later.
fn marker(plan_id: &str) -> String {
    format!("[{plan_id}]")
}

/// Runs a plan, once. `actor` must be the one who made it, and `plan_hash` the hash the preview
/// returned. `lifter` is who may lift a hold (`unpark`): the owner or a rule's name, `None` for
/// an agent, which then cannot apply an unpark. A task that changed since the preview, or that
/// the single-task code refuses now, is skipped and reported; the rest still run.
pub fn apply_bulk(
    conn: &Connection,
    plan_id: &str,
    plan_hash: &str,
    actor: &str,
    lifter: Option<&str>,
) -> Result<BulkApplied> {
    in_write_tx(conn, |conn| {
        let plan = get_bulk_plan(conn, plan_id)?
            .ok_or_else(|| anyhow::anyhow!("no plan '{plan_id}'; preview first"))?;
        if plan.state != "previewed" {
            anyhow::bail!("plan {plan_id} was already {}; plans run once", plan.state);
        }
        if plan.expired {
            anyhow::bail!("plan {plan_id} is older than {PLAN_TTL_MINUTES} minutes; preview again");
        }
        if plan.actor != clean_text(actor, 120) {
            anyhow::bail!("plan {plan_id} was made by someone else");
        }
        if plan.plan_hash != plan_hash.trim() {
            anyhow::bail!("the hash does not match plan {plan_id}; apply the plan you previewed");
        }
        if plan.action == BulkAction::Unpark && lifter.is_none() {
            anyhow::bail!("only the owner, or a rule that names itself, lifts a hold");
        }
        let applied_from: String = conn.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
        let reason = format!(
            "{} {}",
            marker(&plan.id),
            plan.reason.as_deref().unwrap_or("bulk")
        );
        let mut changed: Vec<String> = Vec::new();
        let mut skipped: Vec<Skipped> = Vec::new();
        for item in &plan.items {
            match apply_one(conn, &plan, item, &reason, lifter) {
                Ok(None) => changed.push(item.id.clone()),
                Ok(Some(why)) => skipped.push(skip(&item.display_id, why)),
                Err(e) => skipped.push(skip(&item.display_id, e.to_string())),
            }
        }
        conn.execute(
            "UPDATE task_bulk_plans SET state = 'applied', applied_from = ?2, \
             applied_to = datetime('now'), changed = ?3 WHERE id = ?1",
            params![plan.id, applied_from, serde_json::to_string(&changed)?],
        )?;
        Ok(BulkApplied {
            plan_id: plan.id,
            action: plan.action.as_str().to_string(),
            changed: changed
                .iter()
                .filter_map(|id| plan.items.iter().find(|i| &i.id == id))
                .map(|i| i.display_id.clone())
                .collect(),
            skipped,
        })
    })
}

/// One task of a plan. `Ok(None)` = done, `Ok(Some(why))` = left as it was.
fn apply_one(
    conn: &Connection,
    plan: &BulkPlan,
    item: &PlanItem,
    reason: &str,
    lifter: Option<&str>,
) -> Result<Option<String>> {
    let Some(task) = get_task(conn, &item.id)? else {
        return Ok(Some("no longer exists".to_string()));
    };
    if plan.action == BulkAction::Restore && task.archived_at.is_none() {
        return Ok(Some("already back (it came with its parent)".to_string()));
    }
    if task.version != item.version {
        return Ok(Some("changed since the preview".to_string()));
    }
    let one = [item.id.clone()];
    match plan.action {
        BulkAction::Park => {
            let out = park_tasks(conn, &one, &plan.actor, Some(reason))?;
            Ok(out.skipped.into_iter().next().map(|s| s.reason))
        }
        BulkAction::Unpark => {
            let by = lifter.unwrap_or("owner");
            let out = lift_holds(conn, &one, by)?;
            Ok(out.skipped.into_iter().next().map(|s| s.reason))
        }
        BulkAction::Archive => {
            archive_task(conn, &item.id, false, &plan.actor)?;
            Ok(None)
        }
        BulkAction::Restore => {
            restore_task(conn, &item.id, &plan.actor)?;
            Ok(None)
        }
    }
}

/// Takes back an applied plan: lifts the parks it set and restores the tasks it archived, for the
/// tasks still as the batch left them. `by` is who asks; only the plan's maker or the owner
/// (`owner`) may. A plan that unparked or restored is not undone here: park or archive the same
/// tasks again.
pub fn undo_bulk(conn: &Connection, plan_id: &str, by: &str, owner: bool) -> Result<BulkUndone> {
    in_write_tx(conn, |conn| {
        let plan =
            get_bulk_plan(conn, plan_id)?.ok_or_else(|| anyhow::anyhow!("no plan '{plan_id}'"))?;
        if plan.state != "applied" {
            anyhow::bail!(
                "plan {plan_id} is {}; only an applied plan can be undone",
                plan.state
            );
        }
        if !owner && plan.actor != clean_text(by, 120) {
            anyhow::bail!("plan {plan_id} was made by someone else; ask the owner to undo it");
        }
        let (mut restored, mut skipped) = (Vec::new(), Vec::new());
        let display = |id: &str| {
            plan.items
                .iter()
                .find(|i| i.id == id)
                .map_or_else(|| id.to_string(), |i| i.display_id.clone())
        };
        match plan.action {
            BulkAction::Park => {
                let tag = marker(&plan.id);
                let lifter = format!("undo:{}", plan.id);
                for id in &plan.changed {
                    let Some(task) = get_task(conn, id)? else {
                        skipped.push(skip(&display(id), "no longer exists"));
                        continue;
                    };
                    let still_ours = task.hold.as_deref() == Some(HOLD_PARKED)
                        && hold_marked(conn, id, &tag, &plan.actor)?;
                    if !still_ours {
                        skipped.push(skip(&display(id), "changed since the batch ran"));
                        continue;
                    }
                    lift_holds(conn, std::slice::from_ref(id), &lifter)?;
                    restored.push(display(id));
                }
            }
            BulkAction::Archive => {
                let from = plan.applied_from.clone().unwrap_or_default();
                let to = plan.applied_to.clone().unwrap_or_default();
                let mut ours: HashSet<String> = HashSet::new();
                for id in &plan.changed {
                    if let Some(task) = get_task(conn, id)?
                        && task
                            .archived_at
                            .as_deref()
                            .is_some_and(|a| a >= from.as_str() && a <= to.as_str())
                    {
                        ours.insert(id.clone());
                    }
                }
                // Parents first: a sub-task cannot come back before its parent.
                for id in plan.changed.iter().rev() {
                    if !ours.contains(id) {
                        skipped.push(skip(&display(id), "changed since the batch ran"));
                        continue;
                    }
                    let archived = get_task(conn, id)?.is_some_and(|t| t.archived_at.is_some());
                    if archived && let Err(e) = restore_task(conn, id, by) {
                        skipped.push(skip(&display(id), e.to_string()));
                        continue;
                    }
                    restored.push(display(id));
                }
            }
            BulkAction::Unpark | BulkAction::Restore => {
                anyhow::bail!(
                    "plan {plan_id} was an {}; to reverse it, make a new plan with {}",
                    plan.action.as_str(),
                    if plan.action == BulkAction::Unpark {
                        "park"
                    } else {
                        "archive"
                    }
                );
            }
        }
        conn.execute(
            "UPDATE task_bulk_plans SET state = 'undone', undone_at = datetime('now'), undone_by = ?2 \
             WHERE id = ?1",
            params![plan.id, clean_text(by, 120)],
        )?;
        Ok(BulkUndone {
            plan_id: plan.id,
            action: plan.action.as_str().to_string(),
            restored,
            skipped,
        })
    })
}

/// Whether the task's current hold was set by this batch (its reason starts with the batch's
/// marker) and by the plan's maker.
fn hold_marked(conn: &Connection, task_id: &str, tag: &str, actor: &str) -> Result<bool> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT hold_reason, hold_by FROM tasks WHERE id = ?1",
            params![task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.is_some_and(|(reason, by)| {
        reason.is_some_and(|r| r.starts_with(tag)) && by.as_deref() == Some(actor)
    }))
}
