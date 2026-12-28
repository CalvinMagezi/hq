//! What needs a claim (`tasks.require_lease`), what a caller without one is told, and the one
//! call that claims and hands over a small job already done.

use anyhow::{Result, bail};
use hq_db::tasks as t;
use serde_json::{Value, json};

use super::tools_lease::claim_identity;
use hq_tool_api::util::arg_str;

/// Most free tasks named to a caller whose task is taken or unclaimed.
const FREE_NEARBY: usize = 3;

/// One line for a caller who is about to change `task` without holding it: who holds it, or how
/// to claim it, and what else is free in the same list.
pub(super) fn claim_first(
    conn: &rusqlite::Connection,
    ttl_secs: i64,
    task: &t::Task,
    me: &str,
) -> Result<String> {
    let id = &task.display_id;
    let free = free_nearby(conn, task, me)?;
    Ok(match t::live_lease(conn, &task.id, ttl_secs)? {
        Some(held) if held.actor == me => format!(
            "{id} has a live lease under your name and this call does not carry it: pass `lease`, \
             or call task_claim again with the same actor and session_ref to get it back."
        ),
        Some(held) => format!(
            "{id} is held by {} (since {} UTC, last seen {} UTC): add a comment instead.{free}",
            held.actor, held.started_at, held.last_heartbeat_at
        ),
        None if let Some(why) = t::parent_claim_refusal(conn, task)? => why,
        None => format!(
            "{id} needs your claim first: call task_claim with task_id \"{id}\" and your name as \
             actor, then pass the returned `lease`. For a small job already done, task_release \
             takes task_id, status and worked_minutes.{free}"
        ),
    })
}

/// " Free nearby: A, B." from the task's own list, or nothing.
fn free_nearby(conn: &rusqlite::Connection, task: &t::Task, me: &str) -> Result<String> {
    let query = t::NextTaskQuery {
        assignee: me,
        include_unassigned: true,
        initiative_id: Some(&task.initiative_id),
        tag: None,
        no_code_work: false,
        resume_after_secs: None,
    };
    let ids: Vec<String> = t::next_tasks(conn, &query, FREE_NEARBY + 1)?
        .into_iter()
        .filter(|other| other.id != task.id)
        .take(FREE_NEARBY)
        .map(|other| other.display_id)
        .collect();
    Ok(match ids.is_empty() {
        true => String::new(),
        false => format!(" Free nearby: {}.", ids.join(", ")),
    })
}

/// What a `task_release` that names a task instead of a lease asks for.
pub(super) struct AfterWork {
    pub task_id: String,
    pub status: String,
    pub actor: String,
    pub session_ref: String,
    pub summary: String,
    pub worked_minutes: Option<i64>,
}

impl AfterWork {
    pub(super) fn from_args(args: &Value, task_id: String) -> Result<Self> {
        let status = arg_str(args, "status");
        if status != t::STATUS_READY_FOR_REVIEW && status != t::STATUS_COMPLETE {
            bail!(
                "a release by task_id hands finished work over: pass status ready_for_review (or \
                 complete). To work on the task first, call task_claim"
            );
        }
        let (actor, session_ref) = claim_identity(args)?;
        Ok(Self {
            task_id,
            status,
            actor,
            session_ref,
            summary: arg_str(args, "summary"),
            worked_minutes: super::tools_task::worked_minutes_arg(args)?,
        })
    }

    pub(super) fn identity(&self) -> t::LeaseIdentity<'_> {
        t::LeaseIdentity {
            actor: &self.actor,
            harness: "",
            external_session_ref: &self.session_ref,
            host: "",
            cwd: "",
            branch: "",
        }
    }
}

/// The reply fields that say a release was made without an earlier claim.
pub(super) fn mark_after_work(out: &mut Value) {
    out["claimed_after_the_work"] = json!(true);
}
