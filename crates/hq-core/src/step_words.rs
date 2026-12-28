//! What a reply did, in plain words. HQ decides the line for each tool call once, here; the web and
//! the phone only draw it. A line is a key and its names: the sentence is `step_{key}` (done) or
//! `live_step_{key}` (running) in `apps/strings/en.yaml`. A test fails when a key has no sentence.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One line of "What I did".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepWords {
    pub key: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

impl StepWords {
    fn plain(key: &str) -> Self {
        Self {
            key: key.to_string(),
            params: BTreeMap::new(),
        }
    }

    fn with(key: &str, params: &[(&str, &str)]) -> Self {
        Self {
            key: key.to_string(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }
}

/// Names are cut so a line fits on a phone.
const MAX_NAME: usize = 60;
const GOAL_MAX: usize = 80;
const SUMMARY_GOAL_MAX: usize = 32;
/// How many helpers a one-line summary names before "+N".
const SUMMARY_HELPERS: usize = 3;
/// `chat_helper_default_name` in the catalogue; a test keeps the two the same.
const HELPER_NAME: &str = "Helper";

/// Which argument names what a step touched.
#[derive(Clone, Copy)]
enum Slot {
    Query,
    Site,
    Note,
    Title,
}

/// Lines that name what they touched: the key with the name, the key without, and where the name is.
fn named(tool: &str) -> Option<(&'static str, &'static str, Slot)> {
    Some(match tool {
        "web_search" => ("web_search_for", "web_search", Slot::Query),
        "web_fetch" => ("web_fetch_site", "web_fetch", Slot::Site),
        "vault_search" | "find" => ("notes_search_for", "notes_search", Slot::Query),
        "vault_read" | "vault_read_section" | "vault_outline" => {
            ("note_read_named", "note_read", Slot::Note)
        }
        "vault_write_note" => ("note_saved_named", "note_saved", Slot::Note),
        "vault_append_note" | "vault_patch_section" | "vault_frontmatter_update" => {
            ("note_updated_named", "note_updated", Slot::Note)
        }
        "task_create" | "task_create_from_note" => ("task_added_named", "task_added", Slot::Title),
        _ => return None,
    })
}

fn plain(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "vault_find_similar" => "notes_search",
        "vault_batch_read" | "vault_list" | "vault_tags" | "vault_links" | "vault_backlinks"
        | "vault_log" | "vault_context" | "vault_inventory" | "context_packet" | "folder_list" => {
            "notes_looked"
        }
        "vault_move" => "note_moved",
        "vault_delete" => "note_deleted",
        "vault_import" => "notes_imported",
        "office_file" => "office_file",
        "vault_export" | "vault_export_pdf" | "convert_from_markdown" => "document_made",
        "convert_to_markdown" => "document_read",
        "ocr_extract_text" | "canvas_look" => "picture_read",
        "generate_image" | "canvas" => "picture_made",
        "task_list"
        | "task_get"
        | "task_next"
        | "task_related"
        | "task_stale"
        | "task_activity"
        | "task_decisions"
        | "task_time_report"
        | "task_comment_list"
        | "task_link_list"
        | "initiative_list"
        | "initiative_progress"
        | "space_list" => "tasks_checked",
        "task_create_many" => "tasks_added",
        "task_update" | "task_update_many" | "task_claim" | "task_release" | "task_restore"
        | "task_link_add" | "task_link_remove" | "initiative_create" | "space_create"
        | "space_update" => "tasks_updated",
        "task_comment_add" => "task_commented",
        "task_delete" => "task_removed",
        "memory_entity_graph" => "memory_checked",
        "vault_person_record_fact" => "memory_saved",
        "session_search" | "history_restore" => "chats_searched",
        "tool_output_read" => "earlier_result",
        "spawn_subagents" | "agent_delegate" => "helper_asked",
        "harness_session_spawn" => "helper_started",
        "list_agents" => "helper_checked",
        "host_fix" => "computer_fixed",
        "host_clean" => "computer_cleaned",
        "bash" | "run_command" | "host_terminal" => "command_ran",
        "read_file" | "list_dir" | "find_files" | "grep" | "document_symbols"
        | "workspace_symbols" | "goto_definition" | "find_references" | "hover" => "files_looked",
        "write_file" | "edit_file" | "file_edit_batch" | "rollback_file" | "host_file" => {
            "files_changed"
        }
        "git_status" | "git_diff" | "git_log" | "github_read" | "github_clone" => "code_looked",
        "git_commit" | "git_pr" | "github_write" => "code_saved",
        "google_workspace" => "google_used",
        "notify_owner" => "owner_notified",
        "watch_create" => "watch_set",
        "watch_cancel" => "watch_stopped",
        "watch_list" => "watch_checked",
        "load_skill" | "list_skills" => "skill_used",
        "skill_manage" => "skill_changed",
        "todo_write" => "plan_made",
        "report_progress" => "progress_shared",
        "system_info" | "budget_status" => "hq_checked",
        "prose_lint" => "writing_checked",
        _ => return None,
    })
}

/// Tools no table names still say roughly what they touched.
const PREFIXES: [(&str, &str); 11] = [
    ("vault_", "notes_worked"),
    ("task_", "tasks_worked"),
    ("initiative_", "tasks_worked"),
    ("space_", "tasks_worked"),
    ("harness_session_", "helper_checked"),
    ("host_", "helper_checked"),
    ("subagent_run_", "helper_checked"),
    ("git_", "code_worked"),
    ("github_", "code_worked"),
    ("web_", "web_worked"),
    ("self_update_", "hq_checked"),
];

/// The gateway's `hq_call` carries the real tool in its arguments.
fn unwrap<'a>(name: &'a str, args: &'a Value) -> (&'a str, &'a Value) {
    if name != "hq_call" {
        return (name, args);
    }
    let Some(inner) = text(args, "tool").or_else(|| text(args, "name")) else {
        return (name, args);
    };
    let inner_args = args
        .get("args")
        .or_else(|| args.get("arguments"))
        .unwrap_or(&Value::Null);
    (inner, inner_args)
}

/// A non-blank string argument.
fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)?.as_str().filter(|s| !s.trim().is_empty())
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max - 1).collect();
    format!("{}…", head.trim_end())
}

fn short(s: &str) -> String {
    clip(
        &s.split_whitespace().collect::<Vec<_>>().join(" "),
        MAX_NAME,
    )
}

/// "https://www.example.com/a/b" reads as "example.com".
fn site(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => host.split(':').next()?,
    }
    .to_lowercase();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

/// "Projects/Plan.md" reads as "Plan".
fn note_name(path: &str) -> Option<String> {
    let last = path.split('/').rfind(|p| !p.trim().is_empty())?;
    let name = last.strip_suffix(".md").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_string())
}

fn pick(slot: Slot, args: &Value) -> Option<(&'static str, String)> {
    let (name, value) = match slot {
        Slot::Query => ("query", text(args, "query").map(str::to_string)),
        Slot::Site => ("site", text(args, "url").and_then(site)),
        Slot::Note => ("note", text(args, "path").and_then(note_name)),
        Slot::Title => ("title", text(args, "title").map(str::to_string)),
    };
    let value = short(&value?);
    (!value.is_empty()).then_some((name, value))
}

/// The first line of a string argument.
fn first_line<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        let line = args.get(k)?.as_str()?.trim().lines().next()?.trim();
        (!line.is_empty()).then_some(line)
    })
}

/// The helpers one call asked, as (name, goal).
fn helpers(tool: &str, args: &Value) -> Vec<(String, String)> {
    let one = |item: &Value| {
        item.is_object().then(|| {
            let name = first_line(item, &["role", "id", "agent"]).unwrap_or(HELPER_NAME);
            let goal = first_line(item, &["prompt", "goal", "task"])
                .map(|g| clip(g, GOAL_MAX))
                .unwrap_or_default();
            (name.to_string(), goal)
        })
    };
    if tool == "agent_delegate" {
        return one(args).into_iter().collect();
    }
    let single = args.get("task").and_then(one);
    let list = args.get("tasks").and_then(Value::as_array);
    single
        .into_iter()
        .chain(list.into_iter().flatten().filter_map(one))
        .collect()
}

fn helper_line(tool: &str, args: &Value) -> Option<StepWords> {
    let asked = helpers(tool, args);
    match asked.as_slice() {
        [] => None,
        [(name, goal)] if goal.is_empty() => Some(StepWords::with("helper_one", &[("name", name)])),
        [(name, goal)] => Some(StepWords::with(
            "helper_one_goal",
            &[("name", name), ("goal", goal)],
        )),
        many => {
            let mut parts: Vec<String> = many
                .iter()
                .take(SUMMARY_HELPERS)
                .map(|(name, goal)| {
                    if goal.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({})", clip(goal, SUMMARY_GOAL_MAX))
                    }
                })
                .collect();
            if many.len() > SUMMARY_HELPERS {
                parts.push(format!("+{}", many.len() - SUMMARY_HELPERS));
            }
            Some(StepWords::with(
                "helpers_many",
                &[
                    ("n", &many.len().to_string()),
                    ("summary", &parts.join(", ")),
                ],
            ))
        }
    }
}

/// The plain line for one tool call.
pub fn words(tool_name: &str, arguments: &Value) -> StepWords {
    let (name, args) = unwrap(tool_name, arguments);
    if name == "watcher" {
        return StepWords::plain(match args.get("action").and_then(Value::as_str) {
            Some("create") => "watch_set",
            Some("stop") => "watch_stopped",
            _ => "watch_checked",
        });
    }
    if matches!(name, "spawn_subagents" | "agent_delegate")
        && let Some(line) = helper_line(name, args)
    {
        return line;
    }
    if let Some((with, without, slot)) = named(name) {
        return match pick(slot, args) {
            Some((param, value)) => StepWords::with(with, &[(param, &value)]),
            None => StepWords::plain(without),
        };
    }
    if let Some(key) = plain(name) {
        return StepWords::plain(key);
    }
    if let Some((_, key)) = PREFIXES.iter().find(|(p, _)| name.starts_with(p)) {
        return StepWords::plain(key);
    }
    let spoken = name.replace('_', " ");
    let spoken = spoken.trim();
    StepWords::with(
        "used",
        &[("tool", if spoken.is_empty() { name } else { spoken })],
    )
}

/// Saved steps (`meta.tool_steps`) from before HQ sent words get them as they are served.
pub fn fill_steps(meta: &mut Value) {
    let Some(steps) = meta.get_mut("tool_steps").and_then(Value::as_array_mut) else {
        return;
    };
    for step in steps {
        let Some(step) = step.as_object_mut() else {
            continue;
        };
        if step.contains_key("step") {
            continue;
        }
        let Some(name) = step.get("name").and_then(Value::as_str) else {
            continue;
        };
        let args = step
            .get("args")
            .and_then(Value::as_str)
            .and_then(|a| serde_json::from_str(a).ok())
            .unwrap_or(Value::Null);
        let line = words(name, &args);
        if let Ok(line) = serde_json::to_value(line) {
            step.insert("step".into(), line);
        }
    }
}

#[cfg(test)]
mod tests;
