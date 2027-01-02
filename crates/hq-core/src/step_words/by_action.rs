//! Lines that depend on more than the tool's name: which action it took and which computer it
//! reached. Kept as tables so the tests can walk every key.

use serde_json::Value;

use super::{StepWords, short, text};
use crate::command_words;

/// (tool, action, line naming the computer, line without). An action of `""` is any other one.
pub(super) const ON_COMPUTER: &[(&str, &str, &str, &str)] = &[
    ("host_run", "", "command_on", "command_ran"),
    (
        "host_terminal",
        "open",
        "terminal_opened_on",
        "terminal_opened",
    ),
    (
        "host_terminal",
        "type",
        "terminal_typed_on",
        "terminal_typed",
    ),
    (
        "host_terminal",
        "keys",
        "terminal_typed_on",
        "terminal_typed",
    ),
    (
        "host_terminal",
        "close",
        "terminal_closed_on",
        "terminal_closed",
    ),
    ("host_terminal", "", "terminal_read_on", "terminal_read"),
    (
        "desk_terminal",
        "take",
        "terminal_taken_on",
        "terminal_taken",
    ),
    (
        "desk_terminal",
        "start",
        "terminal_opened_on",
        "terminal_opened",
    ),
    (
        "desk_terminal",
        "type",
        "terminal_typed_on",
        "terminal_typed",
    ),
    (
        "desk_terminal",
        "keys",
        "terminal_typed_on",
        "terminal_typed",
    ),
    (
        "desk_terminal",
        "release",
        "terminal_closed_on",
        "terminal_closed",
    ),
    ("desk_terminal", "result", "job_waited_on", "job_waited"),
    ("desk_terminal", "", "terminal_read_on", "terminal_read"),
    ("host_read", "", "terminal_read_on", "terminal_read"),
    ("host_send", "", "helper_messaged_on", "helper_messaged"),
    ("host_file", "put", "file_sent_on", "file_sent"),
    ("host_file", "send", "file_sent_on", "file_sent"),
    ("host_file", "", "file_got_on", "file_got"),
    (
        "computer_screen",
        "computers",
        "computer_checked_on",
        "computers_looked",
    ),
    ("computer_screen", "act", "screen_used_on", "screen_used"),
    ("computer_screen", "unlock", "screen_used_on", "screen_used"),
    ("computer_screen", "stop", "screen_left_on", "screen_left"),
    ("computer_screen", "", "screen_seen_on", "screen_seen"),
    (
        "host_overview",
        "",
        "computer_checked_on",
        "computers_looked",
    ),
    ("host_list", "", "computer_checked_on", "computers_looked"),
    ("host_check", "", "computer_checked_on", "computers_looked"),
    (
        "device_state",
        "",
        "computer_checked_on",
        "computers_looked",
    ),
    ("device_apps", "", "apps_looked_on", "apps_looked"),
    ("host_agents", "", "helpers_open_on", "helpers_listed"),
    ("host_add", "", "computer_added_on", "computer_added"),
    (
        "host_lockdown",
        "",
        "helpers_all_stopped_on",
        "helpers_all_stopped",
    ),
    ("host_update", "apply", "hq_updated_on", "hq_updated"),
    ("host_update", "", "update_checked_on", "update_checked"),
    (
        "host_clean",
        "apply",
        "computer_cleaned_on",
        "computer_cleaned",
    ),
    ("host_clean", "", "space_looked_on", "space_looked"),
    ("host_fix", "look", "trouble_looked_on", "trouble_looked"),
    ("host_fix", "", "computer_fixed_on", "computer_fixed"),
    ("host_undo", "undo", "change_undone_on", "change_undone"),
    ("host_undo", "", "undo_looked_on", "undo_looked"),
    ("wait_for_host", "add", "set_aside_for", "set_aside"),
    (
        "wait_for_host",
        "",
        "set_aside_checked_on",
        "set_aside_checked",
    ),
    ("work_pass", "request", "pass_asked_on", "pass_asked"),
    ("work_pass", "run", "command_on", "command_ran"),
    ("work_pass", "", "command_checked_on", "command_checked"),
    ("full_pass", "request", "pass_asked_on", "pass_asked"),
    ("full_pass", "give", "pass_asked_on", "pass_asked"),
    ("full_pass", "run", "command_on", "command_ran"),
    ("full_pass", "send", "command_on", "command_ran"),
    ("full_pass", "", "command_checked_on", "command_checked"),
    (
        "helper_setup",
        "status",
        "helpers_setup_checked_on",
        "helpers_setup_checked",
    ),
    (
        "helper_setup",
        "check",
        "helpers_setup_checked_on",
        "helpers_setup_checked",
    ),
    ("helper_setup", "", "helpers_set_up_on", "helpers_set_up"),
];

/// (tool, action, line). An action of `""` is any other one.
pub(super) const BY_ACTION: &[(&str, &str, &str)] = &[
    // Helpers. "Checked on a helper" is only for looking at one that exists.
    ("harness_session_send", "", "helper_messaged"),
    ("session_message_send", "", "helper_messaged"),
    ("harness_session_answer", "", "helper_answered"),
    ("harness_session_wait", "", "helper_waited"),
    ("harness_session_list", "", "helpers_listed"),
    ("harness_fleet_status", "", "helpers_listed"),
    ("subagent_run_list", "", "helpers_listed"),
    ("team_roster", "", "helpers_listed"),
    ("harness_session_stop", "", "helper_stopped"),
    ("subagent_run_cancel", "", "helper_stopped"),
    ("harness_session_resume", "", "helper_resumed"),
    ("harness_session_failover", "", "helper_handed"),
    ("helper_handover", "", "helper_handed"),
    ("harness_session_logs", "", "helper_read"),
    ("harness_session_events", "", "helper_read"),
    ("subagent_run_result", "", "helper_read"),
    ("subagent_run_review", "", "helper_read"),
    ("harness_session_attach", "", "helper_updated"),
    ("harness_session_goal", "", "helper_updated"),
    ("harness_session_keep", "", "helper_updated"),
    ("harness_session_link", "", "helper_updated"),
    ("harness_session_subscribe", "", "helper_updated"),
    ("harness_session_unsubscribe", "", "helper_updated"),
    ("work_intake", "", "helper_started"),
    ("list_agents", "", "helpers_available"),
    ("helper_scorecard", "", "helpers_compared"),
    ("harness_session_stats", "", "helpers_compared"),
    ("lane_quotas", "", "usage_checked"),
    ("allowance", "", "usage_checked"),
    ("copilot_credits", "", "usage_checked"),
    ("harness_session_pr_checks", "", "tests_checked"),
    ("harness_session_publish", "", "pr_opened"),
    ("harness_session_request_merge", "", "merge_asked"),
    ("pr_watch", "create", "tests_watched"),
    ("pr_watch", "cancel", "watch_stopped"),
    ("pr_watch", "", "tests_checked"),
    ("pr_merge", "merge", "pr_merged"),
    ("pr_merge", "", "tests_checked"),
    // Asking the person.
    ("ask_owner", "check", "answer_checked"),
    ("ask_owner", "withdraw", "request_withdrawn"),
    ("ask_owner", "", "owner_asked"),
    ("owner_ask", "check", "answer_checked"),
    ("owner_ask", "", "owner_asked"),
    ("secret_request", "", "secret_asked"),
    ("lockbox_request", "", "secret_asked"),
    ("approval_status", "", "answer_checked"),
    ("approval_run", "", "approved_ran"),
    ("approval_withdraw", "", "request_withdrawn"),
    ("approvals_census", "", "approvals_counted"),
    ("sign_in_wait", "", "sign_in_waited"),
    ("job_card", "start", "job_asked"),
    ("job_card", "", "job_checked"),
    ("charter", "start", "job_asked"),
    ("charter", "", "job_checked"),
    ("epic_plan", "create", "plan_made"),
    ("epic_plan", "", "job_checked"),
    ("run_steps", "", "steps_run"),
    ("read_script", "", "facts_gathered"),
    // Reminders, routines and the calendar.
    ("remind_create", "", "reminder_set"),
    ("remind_list", "", "reminders_checked"),
    ("remind_update", "", "reminder_changed"),
    ("remind_cancel", "", "reminder_removed"),
    ("routine", "create", "watch_set"),
    ("routine", "remove", "watch_stopped"),
    ("routine", "list", "watch_checked"),
    ("routine", "", "watch_changed"),
    ("calendar_list_events", "", "calendar_looked"),
    ("calendar_create_event", "", "calendar_changed"),
    ("calendar_update_event", "", "calendar_changed"),
    ("calendar_delete_event", "", "calendar_changed"),
    ("contacts_search", "", "contact_looked"),
    ("finance_import_messages", "", "money_read"),
    ("sent_log", "", "sent_checked"),
    // Documents and files.
    ("office_create", "", "document_made"),
    ("office_export", "", "document_made"),
    ("office_edit", "", "document_edited"),
    ("office_open", "", "document_read"),
    ("office_check", "", "document_checked"),
    ("office_part", "", "document_edited"),
    ("pdf_form", "fill", "form_filled"),
    ("pdf_form", "", "document_read"),
    ("pdf_sign", "", "document_signed"),
    ("look_at_image", "", "picture_looked"),
    ("file_deliver", "", "file_delivered"),
    ("brand_assets_list", "", "brand_used"),
    ("brand_assets_add", "", "brand_saved"),
    ("handoff", "stage", "work_staged"),
    ("handoff", "", "work_staged_checked"),
    // Topics, the inbox and sending.
    ("send_to_devices", "", "text_sent"),
    ("send_to_topic", "", "topic_passed"),
    ("topic_read", "", "topic_read"),
    ("topic_manage", "", "topics_tidied"),
    ("inbox_clear", "review", "needs_looked"),
    ("inbox_clear", "", "needs_cleared"),
    // The Vault.
    ("vault_note", "", "note_saved"),
    ("vault_log", "", "log_written"),
    ("vault_bulk", "", "notes_changed_many"),
    ("vault_health", "", "notes_checked"),
    ("vault_pin", "", "note_pinned"),
    ("vault_changes", "", "notes_changes"),
    ("vault_state", "", "notes_changes"),
    ("vault_reindex", "", "notes_indexed"),
    ("note_history", "", "note_history"),
    ("note_provenance", "", "note_history"),
    ("note_review", "", "note_reviewed"),
    ("brief", "", "background_gathered"),
    ("brief_check", "", "background_gathered"),
    // Tasks.
    ("task_history", "", "tasks_checked"),
    ("task_overview", "", "tasks_checked"),
    ("task_inbox", "", "tasks_checked"),
    ("task_pickup", "", "tasks_checked"),
    ("task_job", "get", "tasks_checked"),
    ("task_job", "", "tasks_updated"),
    ("work_board", "", "board_looked"),
    ("task_verify", "", "task_verified"),
    ("task_heartbeat", "", "tasks_updated"),
    ("task_shelve", "", "tasks_tidied"),
    ("task_unshelve", "", "tasks_tidied"),
    ("task_shelve_completed", "", "tasks_tidied"),
    ("initiative_shelve", "", "tasks_tidied"),
    ("task_bulk", "", "tasks_tidied"),
    // HQ's own settings and tools.
    ("settings_show", "", "setting_shown"),
    ("config_edit", "set", "setting_changed"),
    ("config_edit", "", "setting_checked"),
    ("task_lifecycle_set", "set", "setting_changed"),
    ("task_lifecycle_set", "", "setting_checked"),
    ("model_switch", "", "model_changed"),
    ("copilot_models", "", "models_checked"),
    ("backends", "", "models_checked"),
    ("egress_report", "", "egress_checked"),
    ("lockbox", "", "keys_looked"),
    ("lockbox_call", "", "key_used"),
    ("lockbox_from_file", "", "keys_moved"),
    ("my_tool", "run", "own_tool_ran"),
    ("my_tool", "", "own_tool_worked"),
    ("remote_mcp_add", "", "apps_changed"),
    ("remote_mcp_remove", "", "apps_changed"),
    ("desktop_mod", "list", "desktop_looked"),
    ("desktop_mod", "", "desktop_changed"),
    ("identity_note", "learn", "you_noted"),
    ("identity_note", "", "you_read"),
    ("tool_search", "", "tool_looked"),
    ("drop_tool_output", "", "results_tidied"),
    ("trace", "", "records_checked"),
    ("trace_export", "", "records_checked"),
    ("trail_marks", "", "records_checked"),
    ("diagnose", "", "records_checked"),
    ("night_ready", "", "night_checked"),
    ("hq_advise", "", "second_opinion"),
    // Browsers and test runs.
    ("e2e", "", "web_tested"),
    ("web_check", "", "web_tested"),
    ("device_run", "start", "test_started"),
    ("device_run", "", "test_checked"),
    ("phone_adb", "", "phone_used"),
    ("phone_hotspot", "", "phone_used"),
];

/// Lines this module builds from more than the tables.
#[cfg(test)]
pub(super) const OTHER_KEYS: &[&str] = &[
    "program_on",
    "command_to",
    "command_to_on",
    "job_given",
    "job_given_on",
    "browser_opened",
    "browser_used",
    "helper_checked",
    "helpers_listed",
    "mail_read",
    "mail_sent",
    "mail_worked",
    "drive_looked",
    "drive_worked",
    "calendar_looked",
    "calendar_changed",
    "gdoc_read",
    "gdoc_edited",
    "google_used",
    "github_looked",
    "github_changed",
    "app_used",
    "app_looked",
];

/// Shells and wrappers say nothing about what a command does, so they read as "a command".
const WRAPPERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "cmd",
    "powershell",
    "pwsh",
    "env",
    "sudo",
    "nohup",
    "timeout",
    "nice",
    "xargs",
];
const MAX_PROGRAM: usize = 20;

/// The program a command runs, when its name alone says something.
fn program(args: &Value) -> Option<String> {
    let first = args.get("argv")?.as_array()?.first()?.as_str()?;
    let name = first.rsplit(['/', '\\']).next()?;
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let plain = !name.is_empty()
        && name.len() <= MAX_PROGRAM
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    (plain && !WRAPPERS.contains(&name)).then(|| name.to_string())
}

/// What the command does, from the fixed phrases its permission card uses. A command that could
/// not be read through gets no phrase, so the line never says less than it does.
fn doing(args: &Value) -> Option<String> {
    let argv: Vec<String> = args
        .get("argv")?
        .as_array()?
        .iter()
        .map(|w| w.as_str().map(str::to_string))
        .collect::<Option<_>>()?;
    if argv.is_empty() {
        return None;
    }
    let plain = command_words::describe(&argv);
    (plain.effect != command_words::Effect::Unsure).then_some(plain.headline)
}

/// The computer a call names. `laptop:desk` is the desktop app's terminals on `laptop`, and
/// this device and "every one" are not names a sentence can use.
fn computer(args: &Value) -> Option<String> {
    let host = text(args, "host")?.trim();
    let host = host.strip_suffix(":desk").unwrap_or(host);
    (!matches!(host, "" | "all" | "local" | "native")).then(|| short(host))
}

/// The row for this action, else the row for any action.
fn row<'a, T>(
    table: &'a [T],
    tool: &str,
    action: &str,
    key: fn(&T) -> (&str, &str),
) -> Option<&'a T> {
    table
        .iter()
        .find(|r| key(r) == (tool, action))
        .or_else(|| table.iter().find(|r| key(r) == (tool, "")))
}

/// The Google Workspace method, as `service.resource.verb`, in plain words.
fn google(args: &Value) -> &'static str {
    let method = text(args, "method")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut parts = method.split('.');
    let service = parts.next().unwrap_or_default();
    let verb = parts.next_back().unwrap_or_default();
    let reads = ["get", "list", "search", "export", "query", "batchget"]
        .iter()
        .any(|r| verb.starts_with(r));
    match (service, reads) {
        ("gmail", true) => "mail_read",
        ("gmail", false) if verb == "send" => "mail_sent",
        ("gmail", false) => "mail_worked",
        ("drive", true) => "drive_looked",
        ("drive", false) => "drive_worked",
        ("calendar", true) => "calendar_looked",
        ("calendar", false) => "calendar_changed",
        ("docs" | "sheets" | "slides", true) => "gdoc_read",
        ("docs" | "sheets" | "slides", false) => "gdoc_edited",
        _ => "google_used",
    }
}

/// A call to GitHub's API: a `GET` or a GraphQL query only looks.
fn github(args: &Value) -> &'static str {
    let looks = match text(args, "query") {
        Some(query) => !query.trim_start().starts_with("mutation"),
        None => text(args, "method")
            .is_none_or(|m| m.eq_ignore_ascii_case("get") || m.eq_ignore_ascii_case("head")),
    };
    match looks {
        true => "github_looked",
        false => "github_changed",
    }
}

/// A connected app's gateway, `hq_zoho_call` or `notion_discover`, read as the app's name.
fn connected_app(tool: &str) -> Option<StepWords> {
    let (app, key) = tool
        .strip_suffix("_call")
        .map(|a| (a, "app_used"))
        .or_else(|| tool.strip_suffix("_discover").map(|a| (a, "app_looked")))?;
    let app = app.strip_prefix("hq_").unwrap_or(app).replace('_', " ");
    let mut letters = app.trim().chars();
    let name: String = letters
        .next()?
        .to_uppercase()
        .chain(letters)
        .collect::<String>();
    Some(StepWords::with(key, &[("app", &short(&name))]))
}

pub(super) fn words(tool: &str, args: &Value) -> Option<StepWords> {
    // A tool that names no action takes its first one, which is the `""` row.
    let action = text(args, "action").unwrap_or_default();
    match tool {
        "host_run" => {
            if let Some(action) = doing(args) {
                return Some(match computer(args) {
                    Some(host) => {
                        StepWords::with("command_to_on", &[("action", &action), ("host", &host)])
                    }
                    None => StepWords::with("command_to", &[("action", &action)]),
                });
            }
            if let (Some(program), Some(host)) = (program(args), computer(args)) {
                return Some(StepWords::with(
                    "program_on",
                    &[("program", &program), ("host", &host)],
                ));
            }
        }
        "desk_terminal" if action == "delegate" => {
            let name = text(args, "tool").map_or_else(|| "a helper".to_string(), short);
            return Some(match computer(args) {
                Some(host) => StepWords::with("job_given_on", &[("name", &name), ("host", &host)]),
                None => StepWords::with("job_given", &[("name", &name)]),
            });
        }
        "desk_terminal" if action == "list" => return Some(StepWords::plain("helpers_listed")),
        "host_terminal" if action == "list" => return Some(StepWords::plain("helpers_listed")),
        "browser" | "helper_browser" => {
            return Some(match text(args, "url").and_then(super::site) {
                Some(site) if action == "open" => {
                    StepWords::with("browser_opened", &[("site", &short(&site))])
                }
                _ => StepWords::plain("browser_used"),
            });
        }
        // Asked without naming one, it is a look over all of them, and there may be none.
        "harness_session_status"
        | "harness_session_pending"
        | "harness_session_watch"
        | "subagent_run_status" => {
            let named = ["session_id", "id", "run_id"]
                .iter()
                .any(|k| text(args, k).is_some());
            return Some(StepWords::plain(if named {
                "helper_checked"
            } else {
                "helpers_listed"
            }));
        }
        "google" => return Some(StepWords::plain(google(args))),
        "github" => return Some(StepWords::plain(github(args))),
        _ => {}
    }
    if let Some((_, _, on, without)) = row(ON_COMPUTER, tool, action, |r| (r.0, r.1)) {
        return Some(match computer(args) {
            Some(host) => StepWords::with(on, &[("host", &host)]),
            None => StepWords::plain(without),
        });
    }
    if let Some((_, _, key)) = row(BY_ACTION, tool, action, |r| (r.0, r.1)) {
        return Some(StepWords::plain(key));
    }
    // `lockbox_call` and `hq_call` are HQ's own and are handled before this.
    if tool != "hq_call" {
        return connected_app(tool);
    }
    None
}
