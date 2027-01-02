//! `task_job` and `task_unblocks`: conditional work (`hq_db::tasks::jobs`). A job waits on facts,
//! its result is taken only from the latest claim, and the second tool says what recording a fact
//! would open up. Settling a lost, unrepeatable attempt is the owner's and is not a tool.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::TasksConfig;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

use super::json::{opt_str, task_ref};
use super::tools_lease::{proved_actor, ttl_secs};
use hq_tool_api::registry::HqTool;

pub(super) struct TaskJobTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

/// A job as a caller may see it. The tasks scope never learns a vault path.
pub(super) fn job_json(view: &t::JobView, scoped: bool) -> Value {
    let mut out = json!(view);
    if scoped
        && let Some(reference) = out.pointer_mut("/resume/checkpoint/reference")
        && !reference.as_str().is_some_and(|r| r.starts_with("http"))
    {
        *reference = json!("(a file in the owner's vault)");
    }
    if scoped && let Some(job) = out.pointer_mut("/job/checkpoint") {
        *job = Value::Null;
    }
    out
}

fn number(args: &Value, key: &str) -> u64 {
    args.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// Who a hand-in is from: the lease passed, else the session HQ launched.
fn claimer<'a>(lease: &'a Option<String>, session: &'a Option<String>) -> Result<t::Claimer<'a>> {
    match (lease, session) {
        (Some(token), _) => Ok(t::Claimer::Token(token)),
        (None, Some(id)) => Ok(t::Claimer::Session(id)),
        (None, None) => bail!("pass the `lease` from your task_claim"),
    }
}

#[async_trait]
impl HqTool for TaskJobTool {
    fn name(&self) -> &str {
        "task_job"
    }
    fn description(&self) -> &str {
        "Conditional work on a task. `set` makes a task wait for named facts (a measurement, \
         say) and says what a device needs for it; `fact` records, revises or withdraws one, \
         which opens or closes the jobs that name it; `checkpoint` saves partial work and \
         `result` hands in the finished one, both from your task_claim lease; `cancel` stops it \
         for good; `get` shows why it waits and whether to resume or restart. A result from an \
         older claim, or made from facts that have changed, is refused."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["get", "set", "fact", "checkpoint", "result", "cancel"] },
                "task_id": { "type": "string", "description": "Every action but fact" },
                "needs": { "type": "array", "items": { "type": "string" }, "description": "set: fact names, such as r1/room.height" },
                "requires": { "type": "object", "description": "set: what a device must have: programs, peripherals, platforms, scope, purpose, bytes, min_free_bytes, seconds" },
                "replay_safe": { "type": "boolean", "description": "set: true only if doing the step twice does no harm" },
                "format": { "type": "string", "description": "set: what checkpoints are written in; another format restarts" },
                "budget_bytes": { "type": "integer", "description": "set: most the job may move over all attempts" },
                "name": { "type": "string", "description": "fact: its name" },
                "revision": { "type": "string", "description": "fact: the evidence's own id or version" },
                "withdrawn": { "type": "boolean", "description": "fact: it no longer stands" },
                "source": { "type": "string", "description": "fact: where it came from" },
                "lease": { "type": "string" },
                "reference": { "type": "string", "description": "checkpoint: vault path or address of the partial work" },
                "progress_percent": { "type": "integer" },
                "key": { "type": "string", "description": "result: your idempotency key; resend with the same one" },
                "digest": { "type": "string", "description": "checkpoint, result: sha256 of the bytes" },
                "artifact": { "type": "string", "description": "result: vault path or address of what was made" },
                "bytes_moved": { "type": "integer", "description": "checkpoint, result: bytes moved since you last said" }
            },
            "required": ["action"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("work that waits for a measurement, resume an interrupted job, hand in a result once")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let action = opt_str(&args, "action").unwrap_or_default();
        let session = crate::harness_session::caller_session(&args).map(str::to_string);
        let scoped = crate::harness_session::is_tasks_scope(&args);
        let by = proved_actor(&args).unwrap_or_else(|| "owner".to_string());
        let ttl = ttl_secs(&self.settings);
        match action.as_str() {
            "fact" => {
                // Evidence is the owner's side speaking, never a helper's own claim.
                if session.is_some() || scoped {
                    bail!(
                        "only the owner or their assistant records a fact; report what you found on your task"
                    );
                }
                let name = opt_str(&args, "name").unwrap_or_default();
                let withdrawn = args.get("withdrawn").and_then(Value::as_bool) == Some(true);
                let revision = opt_str(&args, "revision").filter(|_| !withdrawn);
                if revision.is_none() && !withdrawn {
                    bail!("give the fact a revision, or withdrawn=true");
                }
                let source = opt_str(&args, "source").unwrap_or_default();
                let ready = self.db.with_conn(move |c| {
                    t::record_fact(c, &name, revision.as_deref(), &source, &by)
                })?;
                Ok(json!({ "ok": true, "can_start_now": ready }))
            }
            "get" => {
                let id = task_ref(&args)?;
                let view = self.db.with_conn(move |c| {
                    let task = t::get_task(c, &id)?
                        .ok_or_else(|| anyhow::anyhow!("no task found for that id"))?;
                    crate::a2a::check_task_read(c, session.as_deref(), &task.id)?;
                    t::job_view(c, &task.id)
                })?;
                Ok(match view {
                    Some(view) => job_json(&view, scoped),
                    None => json!({ "job": null }),
                })
            }
            "set" | "cancel" => {
                if session.is_some() || (action == "cancel" && scoped) {
                    bail!("only the owner or their assistant can {action} a job");
                }
                let id = task_ref(&args)?;
                if action == "cancel" {
                    let job = self.db.with_conn(move |c| t::cancel_job(c, &id, &by))?;
                    return Ok(json!({ "ok": true, "cancelled_at": job.cancelled_at }));
                }
                let mut spec = serde_json::Map::new();
                for key in ["needs", "requires", "replay_safe", "format", "budget_bytes"] {
                    if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
                        spec.insert(key.into(), v.clone());
                    }
                }
                let spec: t::JobSpec = serde_json::from_value(spec.into())?;
                let view = self.db.with_conn(move |c| {
                    t::set_job(c, &id, &spec)?;
                    t::job_view(c, &id)
                })?;
                Ok(view.map_or(Value::Null, |v| job_json(&v, scoped)))
            }
            "checkpoint" | "result" => {
                let id = task_ref(&args)?;
                let lease = opt_str(&args, "lease");
                let digest = opt_str(&args, "digest").unwrap_or_default();
                let bytes_moved = number(&args, "bytes_moved");
                let receipt = if action == "checkpoint" {
                    let cp = t::CheckpointIn {
                        reference: opt_str(&args, "reference").unwrap_or_default(),
                        digest,
                        progress_percent: args
                            .get("progress_percent")
                            .and_then(Value::as_u64)
                            .map(|p| p.min(u64::from(u8::MAX)) as u8),
                        bytes_moved,
                    };
                    self.db.with_conn(move |c| {
                        let who = claimer(&lease, &session)?;
                        t::job_checkpoint(c, &id, who, &cp)
                    })?
                } else {
                    let result = t::ResultIn {
                        key: opt_str(&args, "key").unwrap_or_default(),
                        digest,
                        artifact: opt_str(&args, "artifact"),
                        bytes_moved,
                    };
                    self.db.with_conn(move |c| {
                        let who = claimer(&lease, &session)?;
                        t::job_result(c, &id, who, &result, ttl)
                    })?
                };
                Ok(json!(receipt))
            }
            other => {
                bail!("unknown action '{other}': get, set, fact, checkpoint, result or cancel")
            }
        }
    }
}

pub(super) struct TaskUnblocksTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskUnblocksTool {
    fn name(&self) -> &str {
        "task_unblocks"
    }
    fn description(&self) -> &str {
        "What becomes possible if a fact is recorded, for example a wall measured. With `fact`: \
         the tasks that wait on it, what each leads to with the path, effort and the evidence so \
         far. Without it: every missing fact, the one that opens the most first. Only declared \
         needs and prerequisites are counted; `possibly_related` is a guess to confirm. Changes \
         nothing."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fact": { "type": "string", "description": "Such as r1/room.height; leave out to rank all" }
            }
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    fn search_hint(&self) -> Option<&str> {
        Some("what becomes possible if we measure this, what to find out first, dependency graph")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let fact = opt_str(&args, "fact");
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);
        let answers = self.db.with_conn(move |c| {
            let visible: Option<HashSet<String>> = match &caller {
                Some(session) => Some(crate::a2a::read_scope(c, session)?),
                None => None,
            };
            t::unblocks(c, fact.as_deref(), visible.as_ref())
        })?;
        Ok(json!({ "count": answers.len(), "unblocks": answers }))
    }
}
