//! Comments on a task.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::sync::Arc;

use super::json::*;
use super::tools_lease::ActorHints;
use super::tools_task::check_scoped_text;
use hq_core::config::TasksConfig;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub(super) struct TaskCommentAddTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskCommentAddTool {
    fn name(&self) -> &str {
        "task_comment_add"
    }
    fn description(&self) -> &str {
        "Add a comment to a task."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Internal id or display id (id and task_id both work)" },
                "body": { "type": "string" },
                "author": { "type": "string", "default": "unknown", "description": "Your name. Ignored when a valid `lease` is given." },
                "lease": { "type": "string", "description": "Your lease token from task_claim, to attribute this comment to you" }
            },
            "required": ["task_id", "body"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let task_id = task_ref(&args)?;
        let body = arg_str(&args, "body");
        if body.is_empty() {
            bail!("body is required");
        }
        if crate::harness_session::is_tasks_scope(&args) {
            check_scoped_text(&args)?;
        }
        // A launched agent that proved its session is that session, whatever
        // name it supplies; a live lease names its holder; otherwise the
        // caller's own words.
        let hints = ActorHints::from_args(&args, "author");
        let settings = self.settings.clone();
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);
        let outside = super::tools_lease::is_outside_agent(&args);
        let comment = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let task = t::get_task(c, &task_id)?
                    .ok_or_else(|| anyhow::anyhow!("no task found for that id"))?;
                crate::a2a::check_task_access(c, caller.as_deref(), &task.id)?;
                let author = hints.resolve(c, &settings, Some(&task.id))?.name;
                // An outside agent saying the same thing again is a retried call: the first one stands.
                if outside
                    && let Some(id) = t::recent_same_comment(c, &task.id, &author, &body)?
                    && let Some(first) = t::list_comments(c, &task.id)?
                        .into_iter()
                        .find(|m| m.id == id)
                {
                    return Ok(first);
                }
                t::add_comment(c, &task.id, &author, &body, None)
            })
            .await?;
        Ok(json!({
            "id": comment.id,
            "task_id": comment.task_id,
            "author": comment.author,
            "body": comment.body,
            "created_at": comment.created_at,
        }))
    }
}

pub(super) struct TaskCommentListTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskCommentListTool {
    fn name(&self) -> &str {
        "task_comment_list"
    }
    fn description(&self) -> &str {
        "List comments on a task, oldest first."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Internal id or display id (id and task_id both work)" }
            },
            "required": ["task_id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let task_id = task_ref(&args)?;
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);
        let comments = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let task = t::get_task(c, &task_id)?
                    .ok_or_else(|| anyhow::anyhow!("no task found for that id"))?;
                crate::a2a::check_task_access(c, caller.as_deref(), &task.id)?;
                t::list_comments(c, &task.id)
            })
            .await?;
        Ok(json!({
            "count": comments.len(),
            "comments": comments.iter().map(|c| json!({
                "id": c.id, "author": c.author, "body": c.body, "created_at": c.created_at,
                "kind": c.kind, "to_session": c.to_session_id, "reply_to": c.reply_to,
            })).collect::<Vec<_>>()
        }))
    }
}
