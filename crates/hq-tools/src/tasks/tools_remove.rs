//! Archiving a task, deleting it for good and bringing it back.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::sync::Arc;

use super::json::*;
use super::tools_lease::ActorHints;
use hq_core::config::TasksConfig;
use hq_core::types::ValidationResult;
use hq_tool_api::registry::HqTool;

pub(super) struct TaskDeleteTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

impl TaskDeleteTool {
    /// Whether to take the sub-tasks too, and whether to delete for good.
    fn how(args: &Value) -> (bool, bool) {
        let flag = |key: &str| args.get(key).and_then(Value::as_bool).unwrap_or(false);
        (flag("cascade"), flag("purge"))
    }
}

#[async_trait]
impl HqTool for TaskDeleteTool {
    fn name(&self) -> &str {
        "task_delete"
    }
    fn description(&self) -> &str {
        "Remove a task. By default it is archived: hidden from lists but kept with its comments, \
         time and links, and task_restore brings it back. A task with sub-tasks needs cascade, which \
         archives them too. Pass purge only for a task that is already archived, to delete it and \
         everything it holds for good; the removal stays in the audit log."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Internal id or display id (id and task_id both work)" },
                "cascade": { "type": "boolean", "description": "Also archive the task's sub-tasks", "default": false },
                "purge": { "type": "boolean", "description": "Permanently delete a task that is already archived", "default": false },
                "lease": { "type": "string", "description": "Your lease token from task_claim, to attribute this to you" },
                "actor": { "type": "string", "description": "Your name, used only when you have no lease" }
            },
            "required": ["id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn is_destructive(&self) -> bool {
        true
    }
    /// Runs before the owner is asked, so a call that could only fail costs them no tap.
    async fn validate(&self, args: &Value) -> ValidationResult {
        let check = match task_ref(args) {
            Ok(id) => {
                let (cascade, purge) = Self::how(args);
                self.db
                    .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                        if purge {
                            t::purgeable(c, &id).map(|_| ())
                        } else {
                            t::archivable(c, &id, cascade).map(|_| ())
                        }
                    })
                    .await
            }
            Err(e) => Err(e),
        };
        match check {
            Ok(()) => ValidationResult::ok(),
            Err(e) => ValidationResult::block(format!("{e:#}"), 0),
        }
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let id = task_ref(&args)?;
        let (cascade, purge) = Self::how(&args);
        let hints = ActorHints::from_args(&args, "actor");
        let settings = self.settings.clone();
        let target = id.clone();
        let (ids, who) = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let who = hints.resolve(c, &settings, None)?.name;
                let ids = if purge {
                    t::purge_task(c, &target, &who)?
                } else {
                    t::archive_task(c, &target, cascade, &who)?
                };
                Ok((ids, who))
            })
            .await?;
        let key = if purge { "purged" } else { "archived" };
        Ok(json!({ key: true, "deleted": true, "id": id, "deleted_ids": ids, "by": who }))
    }
}

pub(super) struct TaskRestoreTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskRestoreTool {
    fn name(&self) -> &str {
        "task_restore"
    }
    fn description(&self) -> &str {
        "Bring back an archived task, and the sub-tasks archived with it. List archived tasks with \
         task_list archived=true. A sub-task cannot come back before its parent."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Internal id or display id of the archived task (id and task_id both work)" },
                "lease": { "type": "string", "description": "Your lease token from task_claim, to attribute this to you" },
                "actor": { "type": "string", "description": "Your name, used only when you have no lease" }
            },
            "required": ["id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let id = task_ref(&args)?;
        let hints = ActorHints::from_args(&args, "actor");
        let settings = self.settings.clone();
        let task = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let who = hints.resolve(c, &settings, None)?.name;
                t::restore_task(c, &id, &who)
            })
            .await?;
        Ok(task_json(&task))
    }
}

// ─── task_comment_add / task_comment_list ──────────────────────────────
