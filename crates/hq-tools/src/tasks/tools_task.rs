//! Task and comment tools.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

use super::json::*;
use super::placement::*;
use super::tools_lease::{ActorHints, add_warning, lease_policy, with_onboarding};
use super::tools_links::{advice_for_new_task, check_links, link_requests};
use hq_core::config::TasksConfig;
use hq_core::types::ValidationResult;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::{arg_str, generate_id};

/// Longest title anyone may write, and longest free text (description, comment) the tasks scope
/// may write. The scope has no rate limit, so these bound what one call can add to the owner's database.
const SCOPED_TITLE_MAX: usize = 500;
/// Set by `task_create_many` on each item it runs, so a batch does not pay the duplicate check once
/// per item (about a third of a second each at a few thousand tasks). A `_hq_native_*` key: the
/// gateway and native sessions drop it from callers, and it only ever turns the advice off.
pub(super) const SKIP_ADVICE_ARG: &str = "_hq_native_skip_advice";
const SCOPED_TEXT_MAX: usize = 20_000;

/// A title as it is kept: trimmed, not blank, and short enough to be read in a list.
fn clean_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        bail!("title is required");
    }
    let len = title.chars().count();
    if len > SCOPED_TITLE_MAX {
        bail!(
            "title is {len} characters; keep it under {SCOPED_TITLE_MAX} and put the rest in description"
        );
    }
    Ok(title.to_string())
}

/// Refuses a tasks-scope write whose `field` is longer than `max` characters.
fn scoped_len(args: &Value, field: &str, max: usize) -> Result<()> {
    let len = args
        .get(field)
        .and_then(Value::as_str)
        .map_or(0, |s| s.chars().count());
    if len > max {
        bail!("{field} is {len} characters; this connection may write at most {max}");
    }
    Ok(())
}

/// Checks every text field a tasks-scope write carries.
fn check_scoped_text(args: &Value) -> Result<()> {
    scoped_len(args, "title", SCOPED_TITLE_MAX)?;
    scoped_len(args, "description", SCOPED_TEXT_MAX)?;
    scoped_len(args, "body", SCOPED_TEXT_MAX)
}

/// Set by the governance layer, and only by it, when the session writing the task has read
/// outside text. A model cannot set it: a native session strips every `_hq_*` argument first.
pub const TAINTED_SESSION_ARG: &str = "_hq_tainted_session";

fn from_tainted_session(args: &Value) -> bool {
    args.get(TAINTED_SESSION_ARG).and_then(Value::as_bool) == Some(true)
}

pub(super) struct TaskCreateTool {
    pub(super) settings: TasksConfig,
    /// The web chat thread this toolset serves, recorded as the origin of tasks it creates.
    pub(super) origin_thread: Option<String>,
    pub(super) db: Arc<Database>,
}

/// The details a call gave that the task already filed does not have, by argument name.
fn not_on(args: &Value, task: &Value) -> Vec<&'static str> {
    const DETAILS: [&str; 7] = [
        "description",
        "priority",
        "due_date",
        "start_date",
        "estimate_minutes",
        "tags",
        "assignees",
    ];
    let has = |key: &str, given: &Value| match (given, &task[key]) {
        (Value::Array(want), Value::Array(held)) => want.iter().all(|w| held.contains(w)),
        (want, held) => want == held,
    };
    DETAILS
        .into_iter()
        .filter(|key| {
            args.get(*key).is_some_and(|given| {
                let empty = given.is_null() || *given == json!("") || *given == json!([]);
                !empty && !has(key, given)
            })
        })
        .collect()
}

#[async_trait]
impl HqTool for TaskCreateTool {
    fn name(&self) -> &str {
        "task_create"
    }
    fn description(&self) -> &str {
        "Create a task: something to do and track to completion. Notes belong in the vault \
         (task_create_from_note promotes one). Say who it is for in `assignees` and what it is about \
         in `tags`. Put an `Acceptance` section in the description, one checkable line per thing that \
         must be true when it is done: finished work is judged against those lines. The reply lists \
         similar open tasks. Several at once: task_create_many."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "Task title" },
                "description": { "type": "string", "description": "Longer description (optional)" },
                "initiative_id": { "type": "string", "description": "Initiative to file under" },
                "space_id": { "type": "string", "description": "Space slug, when resolving by name", "default": "personal" },
                "folder": { "type": "string", "description": "Folder to find-or-create the initiative under; omit for none" },
                "initiative": { "type": "string", "description": "Initiative to find-or-create when no initiative_id", "default": "Inbox" },
                "priority": { "type": "string", "enum": ["urgent", "high", "normal", "low"] },
                "due_date": { "type": "string", "description": "YYYY-MM-DD" },
                "start_date": { "type": "string", "description": "YYYY-MM-DD, not after due_date" },
                "estimate_minutes": { "type": "integer", "minimum": 1, "description": "Planned minutes; time spent is recorded from your lease and compared" },
                "long_horizon": { "type": "boolean", "description": "Runs over many turns or days: a session ending does not move it to review or blocked; you do", "default": false },
                "links": { "type": "array", "description": "Each {kind, ref, label?, direction?}; kind is vault_note, chat_thread, session, commit, pr, url or task. Link where it came from.", "items": { "type": "object", "properties": { "kind": { "type": "string" }, "ref": { "type": "string" }, "label": { "type": "string" }, "direction": { "type": "string", "enum": ["origin", "related", "produced"] } }, "required": ["kind", "ref"] } },
                "parent_id": { "type": "string", "description": "Parent task (id or display id), must be top level" },
                "depends_on": { "type": "array", "items": { "type": "string" }, "description": "Tasks (ids or display ids) that must complete first" },
                "assignees": { "type": "array", "items": { "type": "string" }, "description": "Who it is for: agent ids or people (e.g. 'hq'). Mailed when added; found with task_list assignee or task_next." },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "What it is about. Use assignees to hand work over." },
                "created_by": { "type": "string", "description": "Who is filing; ignored with a valid `lease`", "default": "unknown" },
                "lease": { "type": "string", "description": "Your lease token from task_claim" },
                "external_id": { "type": "string", "description": "Idempotency key, unique per space (max 200 chars): same key, same task" },
                "allow_duplicate": { "type": "boolean" }
            },
            "required": ["title"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("create a task, optionally routed to an agent by tag")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let title = clean_title(&arg_str(&args, "title"))?;
        let description = arg_str(&args, "description");
        let priority = args
            .get("priority")
            .and_then(|v| v.as_str())
            .map(String::from);
        let due_date = opt_str(&args, "due_date");
        let start_date = opt_str(&args, "start_date");
        let parent_id = opt_str(&args, "parent_id");
        let depends_on = tags_from_args(&args, "depends_on");
        // The tasks scope sets no tags or assignees (they are the owner's labels and hand-overs)
        // and cannot choose who a write is attributed to.
        let scoped = crate::harness_session::is_tasks_scope(&args);
        if scoped {
            check_scoped_text(&args)?;
        }
        let tags = if scoped {
            Vec::new()
        } else {
            tags_from_args(&args, "tags")
        };
        let assignees = if scoped {
            Vec::new()
        } else {
            tags_from_args(&args, "assignees")
        };
        let hints = ActorHints::from_args(&args, "created_by");
        let settings = self.settings.clone();
        let initiative_id = args
            .get("initiative_id")
            .and_then(|v| v.as_str())
            .map(String::from);
        let space_id = {
            let v = arg_str(&args, "space_id");
            if v.is_empty() {
                "personal".to_string()
            } else {
                v
            }
        };
        let folder_name = args
            .get("folder")
            .and_then(|v| v.as_str())
            .map(String::from);
        let initiative_name = {
            let v = arg_str(&args, "initiative");
            if v.is_empty() { "Inbox".to_string() } else { v }
        };

        let external_id = opt_str(&args, "external_id");
        let estimate_minutes = estimate_arg(&args)?.flatten();
        let long_horizon = bool_arg(&args, "long_horizon")?.unwrap_or(false);
        let allow_duplicate = bool_arg(&args, "allow_duplicate")?.unwrap_or(false);
        let id = generate_id("tk");
        let requests = link_requests(&args)?;
        if scoped && requests.iter().any(|r| r.kind == t::LINK_VAULT_NOTE) {
            bail!(
                "this connection cannot link vault notes; link a url, pull request, commit or task instead"
            );
        }
        let origin_thread = self.origin_thread.clone();
        let caller_session = crate::harness_session::caller_session(&args).map(str::to_string);
        let tainted_write = from_tainted_session(&args);
        let filed = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                t::in_write_tx(c, |c| {
                    // Bad links are refused before the task exists.
                    check_links(c, &requests)?;
                    // A live lease names the filer; otherwise the caller's own words.
                    let created_by = hints.resolve(c, &settings, None)?.name;
                    let (task, created) = create_task_in(
                        c,
                        &id,
                        initiative_id.as_deref(),
                        &Placement {
                            space_id: &space_id,
                            folder_name: folder_name.as_deref(),
                            initiative_name: &initiative_name,
                        },
                        &t::NewTask {
                            title: &title,
                            description: &description,
                            priority: priority.as_deref(),
                            due_date: due_date.as_deref(),
                            start_date: start_date.as_deref(),
                            parent_task_id: parent_id.as_deref(),
                            tags: &tags,
                            assignees: &assignees,
                            created_by: &created_by,
                            external_id: external_id.as_deref(),
                            estimate_minutes,
                            long_horizon,
                        },
                    )?;
                    if !created {
                        return Ok((task, false));
                    }
                    // Refusing here rolls the whole insert back, a list made for it included.
                    // A caller with its own key says which item this is, so a shared title is fine.
                    if !allow_duplicate
                        && external_id.is_none()
                        && let Some(existing) = t::open_duplicate_of(
                            c,
                            &task.initiative_id,
                            task.parent_task_id.as_deref(),
                            &task.title,
                            Some(&task.id),
                        )?
                    {
                        return Err(AlreadyFiled(Box::new(existing)).into());
                    }
                    if tainted_write {
                        t::mark_origin_tainted(c, &task.id)?;
                    }
                    if !depends_on.is_empty() {
                        apply_dependency_changes(c, &task.id, &depends_on, &[], &created_by)?;
                    }
                    for r in &requests {
                        t::add_task_link(
                            c,
                            &task.id,
                            &r.kind,
                            &r.reference,
                            &r.label,
                            r.direction.as_deref(),
                            &created_by,
                        )?;
                    }
                    record_origin(
                        c,
                        &task.id,
                        origin_thread.as_deref(),
                        caller_session.as_deref(),
                        &created_by,
                    );
                    let task = t::get_task(c, &task.id)?.ok_or_else(|| {
                        anyhow::anyhow!("task {} vanished after creation", task.id)
                    })?;
                    Ok((task, true))
                })
            })
            .await;
        let (task, created) = match filed {
            Ok(filed) => filed,
            Err(e) => {
                let Some(AlreadyFiled(existing)) = e.downcast_ref::<AlreadyFiled>() else {
                    return Err(e);
                };
                let mut out = task_json(existing);
                out["already_filed"] = json!(true);
                let left_out = not_on(&args, &out);
                let mut note = "Nothing was filed: this open task has the same title. Add to it, or pass allow_duplicate: true if it is different work.".to_string();
                if !left_out.is_empty() {
                    note.push_str(&format!(
                        " It does not have the {} you gave: set that with task_update if it should.",
                        left_out.join(", ")
                    ));
                }
                out["note"] = json!(note);
                return Ok(with_onboarding(&args, out));
            }
        };

        if !created {
            let mut out = task_json(&task);
            out["deduplicated"] = json!(true);
            return Ok(out);
        }
        let skip_advice = args.get(SKIP_ADVICE_ARG) == Some(&json!(true));
        let for_advice = task.clone();
        let (links, advice) = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                Ok((
                    t::list_task_links(c, &for_advice.id).unwrap_or_default(),
                    if skip_advice {
                        json!({})
                    } else {
                        advice_for_new_task(c, &for_advice)
                    },
                ))
            })
            .await
            .unwrap_or_default();
        let mut out = task_json(&task);
        if !links.is_empty() {
            out["links"] = json!(links);
        }
        if let (Some(extra), Some(obj)) = (advice.as_object(), out.as_object_mut()) {
            obj.extend(extra.clone());
        }
        Ok(with_onboarding(&args, out))
    }
}

/// A create that found the work already on file. Carried as an error so the transaction that
/// inserted the second copy is rolled back.
#[derive(Debug)]
struct AlreadyFiled(Box<t::Task>);

impl std::fmt::Display for AlreadyFiled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "already filed as {}", self.0.display_id)
    }
}

impl std::error::Error for AlreadyFiled {}

/// Where a task came from, recorded without the agent doing anything: the web
/// chat that asked for it and the launched session that called. A failure here
/// never fails the creation, since the link is a convenience.
fn record_origin(
    conn: &rusqlite::Connection,
    task: &str,
    thread: Option<&str>,
    session: Option<&str>,
    who: &str,
) {
    if let Some(thread) = thread {
        let _ = t::add_task_link(
            conn,
            task,
            t::LINK_CHAT_THREAD,
            thread,
            "created in this chat",
            Some(t::DIRECTION_ORIGIN),
            who,
        );
        // Started while a topic was in front of the owner: its updates report into that topic.
        if let Err(e) = hq_db::topics::work::bind_task(conn, task, thread) {
            tracing::debug!("topic for a new task was not noted: {e:#}");
        }
    }
    if let Some(session) = session {
        let _ = t::add_task_link(
            conn,
            task,
            t::LINK_SESSION,
            session,
            "created by this session",
            Some(t::DIRECTION_ORIGIN),
            who,
        );
    }
}

// ─── task_list ──────────────────────────────────────────────────────────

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
            assignee: opt_str(&args, "assignee"),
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
        let (tasks, total, short_rows) = self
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
                let tasks = t::list_tasks(c, &filter)?;
                let short_rows = compact
                    .then(|| super::compact::rows(c, &tasks))
                    .transpose()?;
                Ok((tasks, t::count_tasks(c, &filter)?, short_rows))
            })
            .await?;
        if let Some(rows) = short_rows {
            let next_offset = offset + rows.len();
            return Ok(with_onboarding(
                &args,
                json!({
                    "count": rows.len(),
                    "total": total,
                    "offset": offset,
                    "has_more": (next_offset as i64) < total,
                    "next_offset": next_offset,
                    "as_of": as_of,
                    "columns": super::compact::COLUMNS,
                    "rows": rows
                }),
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
            json!({
                "count": tasks.len(),
                "total": total,
                "offset": offset,
                "has_more": (next_offset as i64) < total,
                "as_of": as_of,
                "tasks": rows.collect::<Vec<_>>()
            }),
        ))
    }
}

/// A string argument where absent is untouched, null clears and text sets. Any other type
/// is an error, never a silent clear.
fn text_arg(args: &Value, key: &str) -> Result<Option<Option<String>>> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => bail!("{key} must be text, or null to clear it"),
    }
}

/// A boolean argument, or an error for any other type.
fn bool_arg(args: &Value, key: &str) -> Result<Option<bool>> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => bail!("{key} must be true or false"),
    }
}

/// Moving a task to blocked over MCP says why, so a blocked task is never a mystery.
fn require_block_reason(patch: &t::TaskPatch, previous: &t::Task) -> Result<()> {
    let stays_blocked = patch.status.as_deref().unwrap_or(&previous.status) == t::STATUS_BLOCKED;
    if !stays_blocked {
        return Ok(());
    }
    // What would be stored, not what was typed: a lone control or zero-width character is no reason.
    let stored = match &patch.blocked_reason {
        Some(Some(r)) => t::clean_block_text("blocked_reason", r)?,
        Some(None) => None,
        None => previous.blocked_reason.clone(),
    };
    if previous.status != t::STATUS_BLOCKED && stored.is_none() {
        bail!(
            "{} is being blocked: say why with blocked_reason (and what it waits on with waiting_on)",
            previous.display_id
        );
    }
    if previous.status == t::STATUS_BLOCKED && stored.is_none() && previous.blocked_reason.is_some()
    {
        bail!(
            "{} is blocked for a reason; unblock it, or replace the reason instead of clearing it",
            previous.display_id
        );
    }
    Ok(())
}

/// The `estimate_minutes` argument: absent is untouched, null clears, a whole number
/// sets. Anything else (a string, 30.5) is an error, never a silent clear or drop.
fn estimate_arg(args: &Value) -> Result<Option<Option<i64>>> {
    match args.get("estimate_minutes") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => match v.as_i64() {
            Some(minutes) => Ok(Some(Some(minutes))),
            None => {
                bail!("estimate_minutes must be a whole number of minutes, or null to clear it")
            }
        },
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
        value["lifecycle_events"] = json!(events);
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
        value["work_sessions"] = json!(sessions);
        if scoped {
            hide_work_details_from_tasks_scope(&mut value);
        }
        Ok(with_onboarding(&args, value))
    }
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

/// `if_version`: a whole number, or absent.
fn version_arg(args: &Value) -> Result<Option<i64>> {
    match args.get("if_version") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().filter(|n| *n >= 0).map(Some).ok_or_else(|| {
            anyhow::anyhow!("if_version must be the whole number `version` from task_get")
        }),
    }
}

// ─── task_update ────────────────────────────────────────────────────────

pub(super) struct TaskUpdateTool {
    pub(super) settings: TasksConfig,
    pub(super) vault_path: PathBuf,
    pub(super) db: Arc<Database>,
    pub(super) gh: Arc<dyn super::verify::GitHubRead>,
}

#[async_trait]
impl HqTool for TaskUpdateTool {
    fn name(&self) -> &str {
        "task_update"
    }
    fn description(&self) -> &str {
        "Update a task. Only fields present in the call change (null clears priority, dates, \
         estimate, parent). Set expected_status to make a status change claim-safe: if another agent \
         moved the task, the update is rejected, not overwritten. \
         Dependencies are soft: open ones only warn, and a task whose last blocker completes is unblocked."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Id or display id" },
                "title": { "type": "string" },
                "description": { "type": "string" },
                "status": { "type": "string", "enum": ["to_do", "in_progress", "blocked", "ready_for_review", "complete"] },
                "priority": { "type": ["string", "null"], "enum": ["urgent", "high", "normal", "low", null] },
                "due_date": { "type": ["string", "null"], "description": "YYYY-MM-DD" },
                "start_date": { "type": ["string", "null"], "description": "YYYY-MM-DD" },
                "estimate_minutes": { "type": ["integer", "null"], "minimum": 1, "description": "Planned minutes" },
                "blocked_reason": { "type": ["string", "null"], "description": "Required when moving to blocked" },
                "waiting_on": { "type": ["string", "null"], "description": "Person, task id or thing it waits on" },
                "long_horizon": { "type": "boolean", "description": "See task_create" },
                "parent_id": { "type": ["string", "null"], "description": "New parent; null makes it top level" },
                "add_depends_on": { "type": "array", "items": { "type": "string" } },
                "remove_depends_on": { "type": "array", "items": { "type": "string" } },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Replaces all tags" },
                "assignees": { "type": "array", "items": { "type": "string" }, "description": "Replaces all assignees" },
                "add_tags": { "type": "array", "items": { "type": "string" } },
                "remove_tags": { "type": "array", "items": { "type": "string" } },
                "add_assignees": { "type": "array", "items": { "type": "string" } },
                "remove_assignees": { "type": "array", "items": { "type": "string" } },
                "if_version": { "type": "integer", "minimum": 0, "description": "`version` from task_get; refused if it changed since" },
                "expected_status": { "type": "string", "description": "Apply only if still in this status" },
                "lease": { "type": "string", "description": "Lease token from task_claim" },
                "actor": { "type": "string", "description": "Your name when you have no lease" }
            },
            "required": ["id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("update task status/fields, optionally claim-safe")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let id = task_ref(&args)?;
        let scoped = crate::harness_session::is_tasks_scope(&args);
        if scoped {
            check_scoped_text(&args)?;
        }
        let scope_args = args.clone();
        // The goal of a linked session and the prompt of a launched one are built from a
        // task's title and description, so the tasks scope may rewrite them only on tasks it
        // filed itself. Status, priority, dates and comments stay open to it.
        let edits_text = args.get("title").is_some() || args.get("description").is_some();
        let patch = t::TaskPatch {
            title: args
                .get("title")
                .and_then(Value::as_str)
                .map(clean_title)
                .transpose()?,
            description: args
                .get("description")
                .and_then(|v| v.as_str())
                .map(String::from),
            status: args
                .get("status")
                .and_then(|v| v.as_str())
                .map(String::from),
            priority: args.get("priority").map(|v| v.as_str().map(String::from)),
            due_date: args.get("due_date").map(|v| v.as_str().map(String::from)),
            start_date: args.get("start_date").map(|v| v.as_str().map(String::from)),
            parent_task_id: args.get("parent_id").map(|v| v.as_str().map(String::from)),
            // The tasks scope cannot set tags or assignees: they are the owner's to choose.
            tags: if scoped {
                None
            } else {
                args.get("tags").map(|_| tags_from_args(&args, "tags"))
            },
            assignees: if scoped {
                None
            } else {
                args.get("assignees")
                    .map(|_| tags_from_args(&args, "assignees"))
            },
            estimate_minutes: estimate_arg(&args)?,
            blocked_reason: text_arg(&args, "blocked_reason")?,
            waiting_on: text_arg(&args, "waiting_on")?,
            long_horizon: bool_arg(&args, "long_horizon")?,
            if_version: version_arg(&args)?,
            add_tags: if scoped {
                Vec::new()
            } else {
                tags_from_args(&args, "add_tags")
            },
            remove_tags: if scoped {
                Vec::new()
            } else {
                tags_from_args(&args, "remove_tags")
            },
            add_assignees: if scoped {
                Vec::new()
            } else {
                tags_from_args(&args, "add_assignees")
            },
            remove_assignees: if scoped {
                Vec::new()
            } else {
                tags_from_args(&args, "remove_assignees")
            },
        };
        for (set, add, remove) in [
            ("tags", "add_tags", "remove_tags"),
            ("assignees", "add_assignees", "remove_assignees"),
        ] {
            if args.get(set).is_some() && (args.get(add).is_some() || args.get(remove).is_some()) {
                bail!(
                    "pass either {set} (replaces the set) or {add} and {remove} (change single entries), not both"
                );
            }
        }
        let expected_status = args
            .get("expected_status")
            .and_then(|v| v.as_str())
            .map(String::from);
        let add_deps = tags_from_args(&args, "add_depends_on");
        let remove_deps = tags_from_args(&args, "remove_depends_on");

        // Handing work over is the cheapest time to find what it produced.
        let mut handover_warning = None;
        if matches!(
            patch.status.as_deref(),
            Some(t::STATUS_READY_FOR_REVIEW | t::STATUS_COMPLETE)
        ) && let Some(current) = self
            .db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, {
                let id = id.clone();
                move |c| t::get_task(c, &id)
            })
            .await?
            && !matches!(
                current.status.as_str(),
                t::STATUS_READY_FOR_REVIEW | t::STATUS_COMPLETE
            )
        {
            match super::verify::check_release(
                &self.db,
                self.gh.as_ref(),
                &self.settings.verification,
                &self.vault_path,
                &current,
            )
            .await
            {
                super::verify::Checked::Refuse(message) => bail!(message),
                super::verify::Checked::Warn(message) => handover_warning = Some(message),
                super::verify::Checked::Fine => {}
            }
        }
        let id_for_update = id.clone();
        let hints = ActorHints::from_args(&args, "actor");
        let settings = self.settings.clone();
        let entering_in_progress = patch.status.as_deref() == Some(t::STATUS_IN_PROGRESS);
        // One transaction: the status and the dependency change commit together
        // or not at all, and "previous" is read under the same write lock.
        let (task, previous, lease_warning, queued, peer_review) = self.db.call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
            t::in_write_tx(c, |c| {
                let previous = t::get_task(c, &id_for_update)?
                    .ok_or_else(|| anyhow::anyhow!("task {id_for_update} not found"))?;
                // Asking for complete while completion is verified is asking for review: the
                // work is handed over and HQ completes it once it passes. An agent is never
                // refused for using the word.
                let mut patch = patch;
                let mut queued = patch.status.as_deref() == Some(t::STATUS_COMPLETE)
                    && previous.status != t::STATUS_COMPLETE
                    && t::completion_requires_verification(c, &previous)?;
                if queued {
                    patch.status = Some(t::STATUS_READY_FOR_REVIEW.to_string());
                }
                if scoped
                    && edits_text
                    && !crate::harness_session::is_own_scope_actor(&scope_args, &previous.created_by)
                {
                    bail!(
                        "this connection may edit the title and description only of tasks it created; \
                         add a comment to that task instead"
                    );
                }
                let actor = hints.resolve(c, &settings, Some(&previous.id))?;
                super::tools_lease::check_lease_lock(c, &settings, &scope_args, &previous, &actor.name)?;
                // With peer review on, an outside agent that worked a task does not finish it: a
                // different principal does, with task_verify.
                let mut peer_review = false;
                if patch.status.as_deref() == Some(t::STATUS_COMPLETE)
                    && previous.status != t::STATUS_COMPLETE
                    && super::tools_lease::is_outside_agent(&scope_args)
                    && t::verification_policy(c)?.peer_review_for_agents
                    && t::task_workers(c, &previous.id)?
                        .contains(&actor.name.trim().to_ascii_lowercase())
                {
                    patch.status = Some(t::STATUS_READY_FOR_REVIEW.to_string());
                    queued = true;
                    peer_review = true;
                }
                require_block_reason(&patch, &previous)?;
                let started = entering_in_progress && previous.status != t::STATUS_IN_PROGRESS;
                let lease_warning = lease_policy(
                    settings.require_lease,
                    started,
                    actor.holds(&previous.id),
                    &previous.display_id,
                )?;
                let mut task = t::update_task_as(
                    c,
                    &id_for_update,
                    &patch,
                    expected_status.as_deref(),
                    &actor.ctx(),
                )?;
                if edits_text && from_tainted_session(&scope_args) {
                    t::mark_origin_tainted(c, &task.id)?;
                }
                if !add_deps.is_empty() || !remove_deps.is_empty() {
                    apply_dependency_changes(c, &task.id, &add_deps, &remove_deps, &actor.name)?;
                    task = t::get_task(c, &task.id)?
                        .ok_or_else(|| anyhow::anyhow!("task vanished after update"))?;
                }
                super::field_ledger::record(c, &scope_args, &actor.name, &previous, &task);
                Ok((task, previous, lease_warning, queued, peer_review))
            })
        }).await?;
        let became_ready_for_review = task.status == t::STATUS_READY_FOR_REVIEW
            && previous.status != t::STATUS_READY_FOR_REVIEW;
        // A web-UI approval item with text the caller chose, one per task: not for the tasks scope.
        if became_ready_for_review && !scoped {
            notify_ready_for_review(self.vault_path.clone(), task.clone()).await;
        }
        let mut out = task_json_with_warnings(&task);
        if let Some(warning) = lease_warning {
            add_warning(&mut out, warning);
        }
        if let Some(warning) = handover_warning {
            add_warning(&mut out, warning);
        }
        if peer_review {
            out["verification_queued"] = json!(true);
            add_warning(
                &mut out,
                format!(
                    "{} is now ready_for_review, not complete: you worked on it, so a different agent has to \
                     check it and finish it with task_verify. Link the pull request or notes that show it is done.",
                    task.display_id
                ),
            );
        } else if queued {
            out["verification_queued"] = json!(true);
            add_warning(
                &mut out,
                format!(
                    "{} is now ready_for_review, not complete: completion is verified, and HQ completes \
                     it once it passes. Link the pull request or notes that show it is done.",
                    task.display_id
                ),
            );
        }
        Ok(with_onboarding(&args, out))
    }
}

// ─── task_delete ────────────────────────────────────────────────────────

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
