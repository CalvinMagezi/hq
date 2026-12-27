//! Reading tasks: `task_list` and `task_get`.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::sync::Arc;

use super::json::*;
use super::tools_lease::with_onboarding;
use super::tools_task::bool_arg;
use hq_core::config::TasksConfig;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub(super) struct TaskListTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskListTool {
    fn name(&self) -> &str {
        "task_list"
    }
    fn description(&self) -> &str {
        "List tasks, filtered by space, initiative, status, tag or priority. `tag` also finds an \
         agent's queue: agents are routed by tag, so `{\"tag\": \"reviewer\"}` returns every task \
         tagged for \"reviewer\". `compact` gives short rows, for reading many; other rows omit empty \
         fields, and `description` unless include_description. task_get returns one in full. Replies are paged: check `has_more` and pass `offset` for \
         the rest, never assume one reply is the whole list."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "space_id": { "type": "string" },
                "initiative_id": { "type": "string" },
                "status": { "type": "string", "enum": t::STATUSES },
                "tag": { "type": "string", "description": "Exact tag, e.g. an agent id like \"reviewer\"" },
                "priority": { "type": "string", "enum": ["urgent", "high", "normal", "low"] },
                "parent_id": { "type": "string", "description": "Only this task's sub-tasks" },
                "top_level_only": { "type": "boolean", "description": "Exclude sub-tasks" },
                "include_description": { "type": "boolean", "description": "Include each full description" },
                "assignee": { "type": "string", "description": "Only tasks assigned to this agent or person (your queue)" },
                "topic": { "type": "string", "description": "Only this topic's tasks: its tag from the topic list" },
                "search": { "type": "string", "description": "Words that must all appear in the title, description or id" },
                "updated_since": { "type": "string", "description": "Only tasks changed after this UTC time or date. Pass the previous reply's `as_of` to poll." },
                "sort": { "type": "string", "enum": ["activity", "updated", "created", "priority"], "description": "Default: activity, the latest real work" },
                "compact": { "type": "boolean" },
                "archived": { "type": "boolean", "description": "List deleted tasks instead of the rest" },
                "shelf": { "type": "string", "enum": ["include", "exclude", "only"], "description": "Shelved tasks (task_shelve): include (default), leave out or list only them" },
                "stale": { "type": "boolean", "description": "Only in-progress tasks nobody holds that look abandoned (see task_stale)" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Page size (default 100); reply has `total` and `has_more`" },
                "offset": { "type": "integer", "minimum": 0, "description": "Rows to skip, for the next page" }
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
        Some("List open tasks or find my queue by tag, space, initiative, status or priority")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let mut filter = t::TaskFilter {
            space_id: args
                .get("space_id")
                .and_then(|v| v.as_str())
                .map(String::from),
            initiative_id: args
                .get("initiative_id")
                .and_then(|v| v.as_str())
                .map(String::from),
            status: args
                .get("status")
                .and_then(|v| v.as_str())
                .map(String::from),
            tag: args.get("tag").and_then(|v| v.as_str()).map(String::from),
            priority: args
                .get("priority")
                .and_then(|v| v.as_str())
                .map(String::from),
            parent_task_id: parent_filter(&args),
            archived: args
                .get("archived")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            shelf: t::Shelf::parse(&arg_str(&args, "shelf"))?,
            assignee: opt_str(&args, "assignee")
                .map(|name| super::tools_lease::queue_name(&args, &name))
                .transpose()?,
            search: opt_str(&args, "search"),
            updated_since: opt_str(&args, "updated_since")
                .map(|s| t::normalize_since(&s))
                .transpose()?,
            sort: match arg_str(&args, "sort").as_str() {
                "" => t::TaskSort::Activity,
                named => t::TaskSort::parse(named)?,
            },
            ..Default::default()
        };
        // A word that is no status or priority matches nothing, which reads as "no such tasks".
        if let Some(status) = filter.status.as_deref()
            && !t::STATUSES.contains(&status)
        {
            bail!(
                "unknown status '{status}', expected one of {}",
                t::STATUSES.join(", ")
            );
        }
        if let Some(priority) = filter.priority.as_deref() {
            t::canonical_priority(priority)?;
        }
        // The server's clock a second before the read: the next `updated_since` for a poll. A change
        // may be seen twice, never missed, since updates are stamped to the second.
        let as_of = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                Ok(c.query_row("SELECT datetime('now', '-1 second')", [], |r| {
                    r.get::<_, String>(0)
                })?)
            })
            .await?;
        let with_description = args
            .get("include_description")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let compact = bool_arg(&args, "compact")?.unwrap_or(false);
        // A compact page ends where the reply is full, so ask for as many as there may be.
        let limit = arg_usize(&args, "limit")
            .unwrap_or(if compact {
                t::MAX_LIST_LIMIT
            } else {
                DEFAULT_LIST_PAGE
            })
            .clamp(1, t::MAX_LIST_LIMIT);
        let offset = arg_usize(&args, "offset").unwrap_or(0);
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);
        let topic_tag = opt_str(&args, "topic");
        // The owner's switch, else the config key (the same answer `topic_read` gives, without
        // reaching up a layer for it).
        let topics_on = hq_db::owner_prefs::topics_on(
            &self.db,
            hq_core::config::HqConfig::load_cached()
                .map(|c| c.topics.enabled)
                .unwrap_or(false),
        );
        let want_stale = args.get("stale").and_then(Value::as_bool).unwrap_or(false);
        let stale_hours = i64::try_from(self.settings.stale_hours()).unwrap_or(i64::MAX);
        let ttl = super::tools_lease::ttl_secs(&self.settings);
        let (tasks, total, short_rows, partial) = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let scope = match &caller {
                    // A launched agent sees only the tasks it may use, so the scope is
                    // applied before paging and the total counts what it can see.
                    Some(session) => Some(crate::a2a::task_scope(c, session)?),
                    None => None,
                };
                let stale_ids: Option<std::collections::HashSet<String>> = if want_stale {
                    filter.status = Some(t::STATUS_IN_PROGRESS.to_string());
                    Some(
                        t::stale_tasks(c, stale_hours, ttl, usize::MAX >> 1)?
                            .into_iter()
                            .map(|s| s.task_id)
                            .collect(),
                    )
                } else {
                    None
                };
                // A scope and a stale set are both "only these ids": ask the database for exactly
                // them (the intersection when both apply), so paging and the total stay in SQL.
                filter.ids = match (scope, stale_ids) {
                    (Some(scope), Some(stale)) => {
                        Some(scope.into_iter().filter(|id| stale.contains(id)).collect())
                    }
                    (Some(only), None) | (None, Some(only)) => Some(only.into_iter().collect()),
                    (None, None) => None,
                };
                // A topic narrows the same way: only its ids, and a tag that names no topic finds
                // nothing rather than everything.
                if let Some(tag) = &topic_tag {
                    let ids: Vec<String> = match topics_on
                        .then(|| hq_db::topics::store::resolve(c, tag))
                        .transpose()?
                        .flatten()
                    {
                        Some(topic) => hq_db::topics::work::task_ids(c, &topic)?,
                        None => Vec::new(),
                    };
                    filter.ids = Some(match filter.ids.take() {
                        Some(have) => have.into_iter().filter(|id| ids.contains(id)).collect(),
                        None => ids.into_iter().collect(),
                    });
                }
                filter.limit = Some(limit);
                filter.offset = offset;
                let mut tasks = t::list_tasks(c, &filter)?;
                let mut total = t::count_tasks(c, &filter)?;
                // `search` asks for every word, so one word too many finds nothing. Rather than
                // answer "no such task", show the ones that hold some of them.
                let mut partial = false;
                if total == 0
                    && offset == 0
                    && let Some(search) = &filter.search
                    && search.split_whitespace().nth(1).is_some()
                {
                    let found = t::search_any_word(c, &filter, search)?;
                    total = found.len() as i64;
                    partial = total > 0;
                    tasks = found
                        .into_iter()
                        .take(limit)
                        .map(|(task, _)| task)
                        .collect();
                }
                let short_rows = compact
                    .then(|| super::compact::rows(c, &tasks))
                    .transpose()?;
                Ok((tasks, total, short_rows, partial))
            })
            .await?;
        // Said only when it happened, so a normal page stays as it was.
        let noted = |mut out: Value| {
            if partial {
                out["partial"] =
                    json!("no task holds every word searched: these hold some, most first");
                out["has_more"] = json!(false);
            }
            out
        };
        if let Some(rows) = short_rows {
            let next_offset = offset + rows.len();
            return Ok(with_onboarding(
                &args,
                noted(json!({
                    "count": rows.len(),
                    "total": total,
                    "offset": offset,
                    "has_more": (next_offset as i64) < total,
                    "next_offset": next_offset,
                    "as_of": as_of,
                    "columns": super::compact::COLUMNS,
                    "rows": rows
                })),
            ));
        }
        // Full descriptions push a list past the MCP gateway's size cap, which cuts
        // the middle out of the JSON and silently drops tasks.
        let rows = tasks.iter().map(|task| {
            let mut row = task_json(task);
            if let Some(obj) = row.as_object_mut() {
                if !with_description {
                    obj.remove("description");
                }
                // Half of a row said only that something is not set, on every task of every page.
                obj.retain(|_, v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()));
            }
            row
        });
        let next_offset = offset + tasks.len();
        Ok(with_onboarding(
            &args,
            noted(json!({
                "count": tasks.len(),
                "total": total,
                "offset": offset,
                "has_more": (next_offset as i64) < total,
                "as_of": as_of,
                "tasks": rows.collect::<Vec<_>>()
            })),
        ))
    }
}

/// Most recent work leases `task_get` returns.
const WORK_SESSIONS_SHOWN: usize = 20;

/// Default page for `task_list`: small enough that a reply with the default
/// fields stays well under the MCP gateway's size cap.
const DEFAULT_LIST_PAGE: usize = 100;

fn arg_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|n| n as usize)
}

// ─── task_get ───────────────────────────────────────────────────────────

pub(super) struct TaskGetTool {
    pub(super) settings: TasksConfig,
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for TaskGetTool {
    fn name(&self) -> &str {
        "task_get"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("Show task details by internal or display ID, including subtasks and dependencies")
    }

    fn description(&self) -> &str {
        "Get a single task by its internal id or display id (e.g. \"AGENT-HQ-027\"), with its \
         sub-tasks and the tasks it is blocking. blocked_by lists open dependencies."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Internal id or display id (id and task_id both work)" }
            },
            "required": ["id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let id = task_ref(&args)?;
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);
        let scoped = crate::harness_session::is_tasks_scope(&args);
        let ttl = super::tools_lease::ttl_secs(&self.settings);
        let stale_hours = i64::try_from(self.settings.stale_hours()).unwrap_or(i64::MAX);
        let (
            task,
            subtasks,
            dependents,
            events,
            sessions,
            time,
            links,
            checkpoint,
            stale,
            verdict,
            waiting,
            related,
        ) = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let task = t::get_task(c, &id)?
                    .ok_or_else(|| anyhow::anyhow!("no task found for that id"))?;
                crate::a2a::check_task_access(c, caller.as_deref(), &task.id)?;
                let subtasks = t::list_subtasks(c, &task.id)?;
                let dependents = t::list_dependents(c, &task.id)?;
                let events = t::list_task_events(c, &task.id)?;
                // A lease that went silent is closed first, so a crashed session is
                // never shown as still working.
                t::expire_stale_leases(c, ttl)?;
                let sessions = t::list_work_sessions(c, &task.id, WORK_SESSIONS_SHOWN)?;
                let time = t::time_summary(c, &task.id, ttl)?;
                let links = t::list_task_links(c, &task.id)?;
                let checkpoint = t::latest_checkpoint(c, &task.id)?;
                let stale = t::is_stale_now(c, &task.id, stale_hours)?;
                let verdict = t::latest_verdict(c, &task.id)?;
                let waiting = t::waiting_state(c, &task)?;
                // Work already done around the task. A tasks-scope caller is not shown other tasks'
                // titles and links.
                let related = if scoped {
                    Vec::new()
                } else {
                    t::related_work(c, &task.id, t::MAX_RELATED)?
                };
                Ok::<_, anyhow::Error>((
                    task, subtasks, dependents, events, sessions, time, links, checkpoint, stale,
                    verdict, waiting, related,
                ))
            })
            .await?;
        let mut value = task_json(&task);
        value["subtasks"] = json!(subtasks.iter().map(task_summary).collect::<Vec<_>>());
        value["dependents"] = json!(dependents.iter().map(task_summary).collect::<Vec<_>>());
        value["lifecycle_events"] = lean(json!(events));
        value["time"] = json!(time);
        value["links"] = json!(links);
        value["stale"] = json!(stale);
        // How the task was verified, when anyone did: the newest verdict, in short.
        value["verification"] = match &verdict {
            Some(v) => json!({
                "verdict": v.verdict,
                "level": v.level,
                "tier": v.tier,
                "artifact": v.artifact,
                "verifier": v.verifier,
                "applied": v.applied,
                "at": v.created_at,
            }),
            None => Value::Null,
        };
        // Who acts next, for a task that is not simply being worked on.
        if let Some(w) = &waiting {
            value["waiting_for"] = json!({ "who": w.who, "reason": w.reason });
        }
        if let Some(cp) = &checkpoint {
            value["checkpoint"] = super::tools_lease::resume_json(cp);
        }
        // Possible duplicates and work that may already have done this task, as pointers to look
        // at. Nothing here changes the task, and a wrong one costs only a look.
        if !related.is_empty() {
            value["related_work"] = json!(related);
        }
        value["held_by"] = json!(sessions.iter().find(|s| s.ended_at.is_none()));
        value["work_sessions"] = lean(json!(sessions));
        if value["held_by"].is_null()
            && task.status != t::STATUS_COMPLETE
            && task.archived_at.is_none()
            && super::tools_lease::must_claim(&args)
        {
            value["claim_first"] = json!("Nobody holds this. Claim before you work.");
        }
        if scoped {
            hide_work_details_from_tasks_scope(&mut value);
        }
        // A field with nothing in it says only that it is not set.
        if let Some(obj) = value.as_object_mut() {
            obj.retain(|_, v| !v.is_null());
        }
        Ok(with_onboarding(&args, value))
    }
}

/// History rows without what a reader of one task cannot use: the task id it asked with, the
/// rows' own ids, which no tool takes, and empty fields.
fn lean(mut rows: Value) -> Value {
    for row in rows.as_array_mut().into_iter().flatten() {
        if let Some(obj) = row.as_object_mut() {
            obj.retain(|key, v| {
                !matches!(key.as_str(), "id" | "task_id" | "work_session_id")
                    && !v.is_null()
                    && v.as_str() != Some("")
            });
        }
    }
    rows
}

/// A tasks-scope caller runs on a machine the owner may not control, so it learns who holds a
/// task and since when, never which machine, folder or branch any session worked in, and never
/// the path of a note in the owner's vault.
fn hide_work_details_from_tasks_scope(task: &mut Value) {
    let Some(obj) = task.as_object_mut() else {
        return;
    };
    obj.remove("work_sessions");
    if let Some(checkpoint) = obj.get_mut("checkpoint") {
        super::tools_lease::hide_machine_paths(checkpoint);
    }
    if let Some(links) = obj.get_mut("links").and_then(Value::as_array_mut) {
        links.retain(|l| l["kind"] != t::LINK_VAULT_NOTE);
    }
    if let Some(held) = obj.get("held_by").filter(|h| !h.is_null()).cloned() {
        obj.insert(
            "held_by".into(),
            json!({
                "actor": held["actor"],
                "harness": held["harness"],
                "started_at": held["started_at"],
                "last_heartbeat_at": held["last_heartbeat_at"],
            }),
        );
    }
}
