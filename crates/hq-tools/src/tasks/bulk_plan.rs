//! `task_bulk`: park, unpark, archive or restore many tasks in two steps, so one approval covers
//! one batch. `preview` picks the tasks (ids, or filters such as a list, a tag or quiet days) and
//! returns a plan: its id, a hash, and every task in it. `apply` runs that plan once. `undo`
//! takes an applied park or archive back as one batch. Each task goes through the same code a
//! single call uses, so holds, leases and the audit log behave as they do for one task.
//!
//! Archiving asks the owner, as `task_delete` does, with the whole list on the card: the card text
//! is read from the stored plan (`card_text`) and the approval is bound to it, so a plan that
//! changes after the owner said yes needs a new yes. Parking, unparking and restoring ask nobody,
//! as `task_shelve`, `task_unshelve` and `task_restore` do not.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::sync::Arc;

use super::tools_lease::{is_outside_agent, proved_actor};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "task_bulk";

/// A card that cannot be made because the plan is gone or was already used. The approval layer
/// shows the text to the model and asks the owner nothing (`approval_note::stored_text` turns it
/// into the refusal the other cards use).
#[derive(Debug)]
pub struct NoPlan(pub String);

impl std::fmt::Display for NoPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoPlan {}

/// Characters of an archive card: a plan holds up to 500 tasks, about 100 characters each.
pub const CARD_CHARS: usize = 60_000;

/// Most task lines the result of a call spells out; the count says the rest.
const SHOWN: usize = 100;

fn step_of(args: &Value) -> String {
    arg_str(args, "step").trim().to_string()
}

/// Whether this call waits for the owner: applying a plan that archives. The call must repeat the
/// plan's action (the tool refuses one that does not match), so the gate can decide from the
/// arguments. A missing or unknown action waits too, which is the safe side.
pub fn asks_owner(args: &Value) -> bool {
    step_of(args) == "apply"
        && !matches!(
            arg_str(args, "action").trim(),
            "park" | "unpark" | "restore"
        )
}

/// The list the owner reads before an archive: every task of the stored plan, as it stands now.
/// `None` for a call that asks nobody. An error is a [`NoPlan`] for the model: there is no plan
/// to ask about.
pub fn card_text(db: &Database, args: &Value) -> Result<Option<String>> {
    if !asks_owner(args) {
        return Ok(None);
    }
    let plan_id = arg_str(args, "plan_id");
    let plan = db.with_conn(|c| t::get_bulk_plan(c, plan_id.trim()))?;
    let Some(plan) = plan else {
        return Err(NoPlan(format!(
            "there is no plan '{}'. Call task_bulk with step=preview first; it returns the plan id and hash",
            plan_id.trim()
        ))
        .into());
    };
    if plan.state != "previewed" {
        return Err(NoPlan(format!(
            "plan {} was already {}; plans run once. Preview again",
            plan.id, plan.state
        ))
        .into());
    }
    let mut text = format!(
        "{} {} task(s), plan {} (hash {}), made by {}{}\n",
        plan.action.as_str(),
        plan.items.len(),
        plan.id,
        plan.plan_hash,
        plan.actor,
        plan.reason
            .as_deref()
            .map(|r| format!(", because: {r}"))
            .unwrap_or_default()
    );
    for item in &plan.items {
        text.push_str(&format!("{}  {}\n", item.display_id, item.title));
    }
    Ok(Some(text))
}

fn line(item: &t::PlanItem) -> String {
    format!("{}  {}", item.display_id, item.title)
}

pub(super) struct TaskBulkTool {
    pub(super) db: Arc<Database>,
}

impl TaskBulkTool {
    /// Who the plan belongs to: the actor the gateway proved, or the owner for the owner's own
    /// ways in. A launched helper never gets here.
    fn actor(args: &Value) -> Result<String> {
        if crate::harness_session::caller_session(args).is_some() {
            bail!(
                "a launched helper changes its own tasks one at a time; ask the owner for a bulk change"
            );
        }
        Ok(proved_actor(args).unwrap_or_else(|| "owner".to_string()))
    }

    fn selector(&self, args: &Value) -> Result<t::BulkSelector> {
        let ids = hq_tool_api::util::arg_str_list(args, "ids");
        let text = |key: &str| {
            let v = arg_str(args, key);
            let v = v.trim();
            (!v.is_empty()).then(|| v.to_string())
        };
        let space_id = match text("space_id") {
            Some(space) => Some(
                self.db
                    .with_conn(|c| crate::task_placement::resolve_space_id(c, &space))?,
            ),
            None => None,
        };
        let quiet_days = match args.get("quiet_days") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .and_then(|d| u32::try_from(d).ok())
                    .ok_or_else(|| anyhow::anyhow!("quiet_days must be a whole number of days"))?,
            ),
        };
        Ok(t::BulkSelector {
            ids,
            initiative_id: text("initiative_id"),
            space_id,
            status: text("status"),
            tag: text("tag"),
            assignee: text("assignee"),
            quiet_days,
        })
    }
}

#[async_trait]
impl HqTool for TaskBulkTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Park, unpark, archive or restore many tasks in two steps. step=preview picks them (ids, or \
         filters: initiative_id, space_id, status, tag, assignee, quiet_days) and returns a plan with \
         plan_id, plan_hash and every task in it; nothing changes. step=apply runs that plan once: pass \
         plan_id, plan_hash and the same action (archive waits for the owner, with the whole list on the \
         card). A task changed since the preview, or one someone is working on, is skipped and \
         reported; the rest run. step=undo takes an applied park or archive back as one batch. Up to \
         500 tasks. A parked task is held out of every queue until the owner or a named rule lifts it."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "step": { "type": "string", "enum": ["preview", "apply", "undo"] },
                "action": { "type": "string", "enum": ["park", "unpark", "archive", "restore"], "description": "preview: what to do; apply: repeat the plan's action" },
                "ids": { "type": "array", "items": { "type": "string" }, "description": "Task ids or display ids (preview; or filters, not both)" },
                "initiative_id": { "type": "string" },
                "space_id": { "type": "string", "description": "Id or slug" },
                "status": { "type": "string" },
                "tag": { "type": "string" },
                "assignee": { "type": "string" },
                "quiet_days": { "type": "integer", "description": "Only tasks unchanged for this many days" },
                "reason": { "type": "string", "description": "Why; kept on each parked task" },
                "plan_id": { "type": "string", "description": "apply and undo" },
                "plan_hash": { "type": "string", "description": "apply: the hash preview returned" }
            },
            "required": ["step"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let actor = Self::actor(&args)?;
        match step_of(&args).as_str() {
            "preview" => {
                let action = t::BulkAction::parse(&arg_str(&args, "action"))?;
                let sel = self.selector(&args)?;
                let reason = arg_str(&args, "reason");
                let p = self.db.with_conn(|c| {
                    t::preview_bulk(c, action, &sel, &actor, Some(reason.as_str()))
                })?;
                let (count, shown) = (p.items.len(), SHOWN.min(p.items.len()));
                Ok(json!({
                    "plan_id": p.plan_id,
                    "plan_hash": p.plan_hash,
                    "action": p.action,
                    "count": p.count,
                    "tasks": p.items.iter().take(shown).map(line).collect::<Vec<_>>(),
                    "more": count - shown,
                    "skipped": p.skipped,
                    "skipped_total": p.skipped_total,
                    "expires_in_minutes": p.expires_in_minutes,
                    "next": format!(
                        "Nothing has changed. To run it: task_bulk step=apply plan_id={} plan_hash={} action={}",
                        p.plan_id, p.plan_hash, p.action
                    ),
                }))
            }
            "apply" => {
                let plan_id = arg_str(&args, "plan_id");
                let plan = self
                    .db
                    .with_conn(|c| t::get_bulk_plan(c, plan_id.trim()))?
                    .ok_or_else(|| {
                        anyhow::anyhow!("no plan '{}'; preview first", plan_id.trim())
                    })?;
                let said = arg_str(&args, "action");
                if said.trim() != plan.action.as_str() {
                    bail!(
                        "repeat the plan's action: this plan is {}, the call said '{}'",
                        plan.action.as_str(),
                        said.trim()
                    );
                }
                let lifter = (!is_outside_agent(&args)).then_some("owner");
                let done = self.db.with_conn(|c| {
                    let ids: Vec<String> = plan.items.iter().map(|i| i.id.clone()).collect();
                    let before = super::field_ledger::marks_before(c, &ids);
                    let done = t::apply_bulk(
                        c,
                        plan_id.trim(),
                        &arg_str(&args, "plan_hash"),
                        &actor,
                        lifter,
                    )?;
                    // The plan's id is the batch: every task it moved is one filter away.
                    super::field_ledger::record_marks(c, &args, TOOL, Some(&done.plan_id), &before);
                    Ok(done)
                })?;
                let shown = SHOWN.min(done.changed.len());
                Ok(json!({
                    "plan_id": done.plan_id,
                    "action": done.action,
                    "changed_count": done.changed.len(),
                    "changed": done.changed.iter().take(shown).collect::<Vec<_>>(),
                    "more": done.changed.len() - shown,
                    "skipped": done.skipped,
                    "undo": if matches!(done.action.as_str(), "park" | "archive") {
                        format!("task_bulk step=undo plan_id={}", done.plan_id)
                    } else {
                        "to reverse it, make a new plan with the opposite action".to_string()
                    },
                }))
            }
            "undo" => {
                let plan_id = arg_str(&args, "plan_id");
                let owner = !is_outside_agent(&args);
                let undone = self.db.with_conn(|c| {
                    let ids: Vec<String> = t::get_bulk_plan(c, plan_id.trim())?
                        .map(|p| p.items.iter().map(|i| i.id.clone()).collect())
                        .unwrap_or_default();
                    let before = super::field_ledger::marks_before(c, &ids);
                    let undone = t::undo_bulk(c, plan_id.trim(), &actor, owner)?;
                    super::field_ledger::record_marks(
                        c,
                        &args,
                        TOOL,
                        Some(&undone.plan_id),
                        &before,
                    );
                    Ok(undone)
                })?;
                Ok(json!({
                    "plan_id": undone.plan_id,
                    "action": undone.action,
                    "restored_count": undone.restored.len(),
                    "restored": undone.restored.iter().take(SHOWN).collect::<Vec<_>>(),
                    "skipped": undone.skipped,
                }))
            }
            other => bail!("step must be preview, apply or undo, got '{other}'"),
        }
    }
}
