//! Contract tests: what a web-chat turn can do today. The orchestrator role
//! work must keep every name here callable for the Implementor role, and keep
//! the spawn and steer tools for the Orchestrator role too.

use super::*;
use crate::session::SessionConfig;
use hq_core::config::HqConfig;
use hq_core::types::PermissionMode;

/// Web chat runs a hosted model, which selects the Cloud tool preset.
const CLOUD_MODEL: &str = "claude-sonnet-5-5";

/// Tools a web-chat turn uses to spawn and steer coding sessions and children.
pub(super) const SPAWN_AND_STEER_TOOLS: &[&str] = &[
    "harness_session_spawn",
    "harness_session_handoff",
    "harness_session_attach",
    "harness_session_goal",
    "harness_session_mode",
    "harness_session_watch",
    "harness_session_link",
    "harness_session_send",
    "harness_session_status",
    "harness_session_list",
    "harness_session_logs",
    "harness_session_wait",
    "harness_session_resume",
    "harness_session_stop",
    "host_agents",
    "host_check",
    "host_list",
    "host_read",
    "host_send",
    "spawn_subagents",
    "report_progress",
    "subagent_run_status",
    "subagent_run_result",
    "subagent_run_list",
    "subagent_run_cancel",
    "subagent_run_review",
];

/// Planning, memory, task and reading tools an orchestrator relies on.
pub(super) const PLANNING_AND_READ_TOOLS: &[&str] = &[
    "vault_search",
    "vault_read",
    "vault_write_note",
    "vault_context",
    "vault_list",
    "vault_batch_read",
    "memory_entity_graph",
    "task_create",
    "task_update",
    "task_list",
    "task_get",
    "task_comment_add",
    "remind_create",
    "remind_list",
    "watch_create",
    "watch_list",
    "watch_cancel",
    "web_fetch",
    "web_search",
    "read_file",
    "grep",
    "find_files",
    "list_dir",
    "git_status",
    "git_log",
    "git_diff",
    "convert_from_markdown",
    "load_skill",
    "skill_manage",
    "host_add",
];

pub(super) async fn web_chat_tool_names() -> Vec<String> {
    tool_names_for(SessionRole::Implementor).await
}

pub(super) async fn tool_names_for(role: SessionRole) -> Vec<String> {
    let session = chat_session(role, PermissionMode::Default).await;
    let mut names = session.tool_names().await;
    names.sort();
    names
}

async fn chat_session(role: SessionRole, mode: PermissionMode) -> crate::session::AgentSession {
    chat_session_with(role, mode, |b| b).await
}

/// A chat session for `role`, with the builder adjusted first (an unattended turn, an ask).
async fn chat_session_with(
    role: SessionRole,
    mode: PermissionMode,
    adjust: impl FnOnce(SessionBuilder) -> SessionBuilder,
) -> crate::session::AgentSession {
    let vault = tempfile::TempDir::new().unwrap();
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: vault.path().to_path_buf(),
        ..HqConfig::default()
    };
    let cwd = vault.path().to_path_buf();
    adjust(SessionBuilder::from_config(&config))
        .role(role)
        .permission_mode(mode)
        .working_dir(cwd.clone())
        .session_config(SessionConfig {
            model: CLOUD_MODEL.to_string(),
            ..crate::session_presets::chat_session_config(&config)
        })
        .harness_instructions(crate::session_presets::chat_harness_instructions(&cwd))
        .build()
        .await
        .expect("web chat session builds without a network call")
}

#[tokio::test]
async fn both_chat_roles_are_told_to_plan_in_tasks_and_the_vault() {
    for role in [SessionRole::Implementor, SessionRole::Orchestrator] {
        let session = chat_session(role, PermissionMode::Default).await;
        let prompt = session.system_prompt().expect("chat has a system prompt");
        assert!(prompt.contains("## Planning"), "{role:?}");
    }
}

#[tokio::test]
async fn a_read_only_session_is_not_told_to_plan() {
    let session = chat_session(SessionRole::Implementor, PermissionMode::DontAsk).await;
    let prompt = session.system_prompt().expect("chat has a system prompt");
    assert!(!prompt.contains("## Planning"));
}

#[test]
fn only_a_top_level_session_with_the_tools_is_told_to_plan() {
    let all = [
        "task_list",
        "task_create",
        "task_update",
        "vault_write_note",
    ];
    let names: std::collections::HashSet<&str> = all.into_iter().collect();
    assert!(prompt::plans_in_hq(&names, 0, false));
    assert!(!prompt::plans_in_hq(&names, 1, false), "sub-agent");
    assert!(!prompt::plans_in_hq(&names, 0, true), "coding worker");
    for missing in all {
        let mut fewer = names.clone();
        fewer.remove(missing);
        assert!(!prompt::plans_in_hq(&fewer, 0, false), "without {missing}");
    }
}

/// Today's web chat can do all of this. The orchestrator role must not take any of it away.
#[tokio::test]
async fn web_chat_keeps_spawn_steer_and_planning_tools() {
    let names = web_chat_tool_names().await;
    for required in SPAWN_AND_STEER_TOOLS.iter().chain(PLANNING_AND_READ_TOOLS) {
        assert!(
            names.iter().any(|n| n == required),
            "web chat lost {required}: {names:?}"
        );
    }
}

/// The writers the orchestrator role is meant to remove exist today, so the removal is a real change.
#[tokio::test]
async fn web_chat_today_has_the_writers_the_role_will_remove() {
    let names = web_chat_tool_names().await;
    for writer in [
        "edit_file",
        "write_file",
        "file_edit_batch",
        "rollback_file",
        "git_commit",
        "git_pr",
        "bash",
    ] {
        assert!(
            names.iter().any(|n| n == writer),
            "{writer} missing: {names:?}"
        );
    }
    assert!(
        !names.iter().any(|n| n == "config_manage"),
        "config_manage is MCP-only today; if it reached native sessions the role must remove it"
    );
}

fn implementor_block(can_build_self: bool) -> String {
    let derived = DerivedPromptBlocks {
        can_build_self,
        ..Default::default()
    };
    let block = build_harness_block(
        Some("CALLER INSTRUCTIONS"),
        crate::tool_policy::Preset::Cloud,
        Some(std::path::Path::new("/work")),
        100,
        derived,
    );
    // Platform and date vary per machine and day.
    block
        .lines()
        .filter(|l| !l.starts_with("- Platform:"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn implementor_prompt_block_is_pinned() {
    let block = implementor_block(false);
    assert!(block.contains("## Self-Management\n\nYour vault is your working memory"));
    assert!(block.contains("## Tool Usage\n\nYou are the primary coding agent."));
    assert!(block.contains("**Delegation:** `spawn_subagents` for parallel research."));
    assert!(block.trim_end().ends_with("CALLER INSTRUCTIONS"));
    let building = implementor_block(true);
    assert!(building.contains("Development work on your own source"));
}

#[test]
fn orchestrator_prompt_block_has_no_coding_framing() {
    let derived = DerivedPromptBlocks {
        can_build_self: true,
        role: SessionRole::Orchestrator,
        ..Default::default()
    };
    let block = build_harness_block(
        Some("CALLER INSTRUCTIONS"),
        crate::tool_policy::Preset::Cloud,
        None,
        100,
        derived,
    );
    assert!(block.contains("You are the HQ orchestrator."));
    for banned in [
        "primary coding agent",
        "Self-Management",
        "Development work on your own source",
    ] {
        assert!(!block.contains(banned), "{banned} leaked into: {block}");
    }
    assert!(block.contains("**Delegation:** `spawn_subagents`"));
    assert!(block.trim_end().ends_with("CALLER INSTRUCTIONS"));
}

/// The role takes away exactly the named writers (and the shell only when no sandbox can contain it).
#[tokio::test]
async fn orchestrator_catalog_is_today_minus_the_removal_set() {
    let today = web_chat_tool_names().await;
    let orchestrator = tool_names_for(SessionRole::Orchestrator).await;
    let mut expected_gone: Vec<&str> = ORCHESTRATOR_REMOVED_TOOLS
        .iter()
        .copied()
        .filter(|t| today.iter().any(|n| n == t))
        .collect();
    if crate::bash_sandbox::available_backend_for(false).is_none() {
        expected_gone.push("bash");
    }
    let mut gone: Vec<&str> = today
        .iter()
        .filter(|n| !orchestrator.contains(n))
        .map(String::as_str)
        .collect();
    gone.sort_unstable();
    expected_gone.sort_unstable();
    assert_eq!(gone, expected_gone);
    let added: Vec<&String> = orchestrator.iter().filter(|n| !today.contains(n)).collect();
    assert!(added.is_empty(), "the role must not add tools: {added:?}");
}

#[tokio::test]
async fn orchestrator_keeps_spawn_steer_and_planning_tools() {
    let names = tool_names_for(SessionRole::Orchestrator).await;
    for required in SPAWN_AND_STEER_TOOLS.iter().chain(PLANNING_AND_READ_TOOLS) {
        assert!(
            names.iter().any(|n| n == required),
            "orchestrator lost {required}: {names:?}"
        );
    }
}

async fn orchestrator_session(vault: &std::path::Path) -> crate::session::AgentSession {
    let config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: vault.to_path_buf(),
        ..HqConfig::default()
    };
    SessionBuilder::from_config(&config)
        .role(SessionRole::Orchestrator)
        .working_dir(vault.to_path_buf())
        .session_config(SessionConfig {
            model: CLOUD_MODEL.to_string(),
            ..SessionConfig::default()
        })
        .build()
        .await
        .unwrap()
}

fn result_text(result: &hq_core::types::ToolResult) -> String {
    result.content.iter().map(|c| c.text.as_str()).collect()
}

#[tokio::test]
async fn an_orchestrator_calling_a_removed_tool_is_routed_to_delegation() {
    let vault = tempfile::TempDir::new().unwrap();
    let session = orchestrator_session(vault.path()).await;
    let reply = session
        .call_tool_for_test(
            "edit_file",
            serde_json::json!({"file_path": "x", "old_string": "a", "new_string": "b"}),
        )
        .await
        .unwrap();
    let text = result_text(&reply);
    assert!(
        text.contains("not available in the orchestrator role"),
        "{text}"
    );
    assert!(text.contains("harness_session_spawn"), "{text}");
    let unknown = session
        .call_tool_for_test("no_such_tool", serde_json::json!({}))
        .await;
    assert!(unknown.is_err(), "other unknown tools still fail as before");
}

/// Needs a sandbox backend; skipped where none exists (the shell is absent there anyway).
#[tokio::test]
async fn an_orchestrators_shell_cannot_write_and_says_where_to_go() {
    if crate::bash_sandbox::available_backend_for(false).is_none() {
        eprintln!("skipped: no sandbox backend on this host");
        return;
    }
    let vault = tempfile::TempDir::new().unwrap();
    let session = orchestrator_session(vault.path()).await;
    let probe = format!("hq-orch-probe-{}", std::process::id());
    let home_probe = dirs::home_dir().unwrap().join(&probe);
    let command = format!("touch ./{probe} '{}'", home_probe.display());
    let reply = session
        .call_tool_for_test("bash", serde_json::json!({"command": command}))
        .await
        .unwrap();
    let leaked = std::env::current_dir().unwrap().join(&probe).exists() || home_probe.exists();
    let _ = std::fs::remove_file(std::env::current_dir().unwrap().join(&probe));
    let _ = std::fs::remove_file(&home_probe);
    assert!(!leaked, "orchestrator bash wrote to disk");
    let text = result_text(&reply);
    assert!(
        text.contains("harness_session_spawn"),
        "no routing hint: {text}"
    );
}

#[tokio::test]
async fn an_orchestrator_cannot_export_a_document_outside_notebooks() {
    let vault = tempfile::TempDir::new().unwrap();
    // The temp directory is an allowed root, so the refused target lives in the home directory.
    let outside = dirs::home_dir()
        .unwrap()
        .join(format!("hq-orch-probe-{}", std::process::id()));
    let session = orchestrator_session(vault.path()).await;
    let target = outside.join("x.html");
    let reply = session
        .call_tool_for_test(
            "convert_from_markdown",
            serde_json::json!({"content": "hi", "format": "html", "output": target.display().to_string()}),
        )
        .await
        .unwrap();
    assert!(
        result_text(&reply).contains("may only write under"),
        "{}",
        result_text(&reply)
    );
    let written = outside.exists();
    let _ = std::fs::remove_dir_all(&outside);
    assert!(
        !written,
        "the refused export still created {}",
        outside.display()
    );
}

#[tokio::test]
async fn an_orchestrator_cannot_point_a_note_export_outside_notebooks() {
    let vault = tempfile::TempDir::new().unwrap();
    let session = orchestrator_session(vault.path()).await;
    let outside = dirs::home_dir()
        .unwrap()
        .join(format!("hq-orch-export-{}", std::process::id()));
    for tool in ["vault_export", "vault_export_pdf"] {
        let reply = session
            .call_tool_for_test(
                tool,
                serde_json::json!({"path": "Notebooks/a.md", "format": "md", "output": outside.join("x.md").display().to_string()}),
            )
            .await
            .unwrap();
        assert!(
            result_text(&reply).contains("may only write under"),
            "{tool}: {}",
            result_text(&reply)
        );
    }
    assert!(!outside.exists());
}

/// Names that look like a tool (`word_word`) in a built-in skill's `hints:` line.
fn skill_hint_tool_names() -> Vec<String> {
    let mut out = Vec::new();
    for skill in hq_tools::skill_model::shipped::BUILTIN_SKILLS {
        for (_, text) in skill.files {
            let Some(line) = text.lines().find(|l| l.starts_with("hints:")) else {
                continue;
            };
            let list = line.trim_start_matches("hints:").trim();
            let list = list.trim_start_matches('[').trim_end_matches(']');
            for h in list.split(',').map(str::trim) {
                if h.contains('_')
                    && h.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                    && !h.starts_with('_')
                {
                    out.push(h.to_string());
                }
            }
        }
    }
    out
}

/// Tools the capabilities list or a skill names that a native chat session does not carry, each
/// with the reason. A new entry here needs a reason a reviewer accepts; the usual fix is to
/// register the tool in `hq_tool_catalog`.
const NOT_IN_NATIVE_CATALOGUE: &[(&str, &str)] = &[
    (
        "finance_import_messages",
        "device action: the phone app answers it and posts the messages to HQ's ledger route",
    ),
    (
        "calendar_create_event",
        "device action: the phone app answers it, the host has no calendar",
    ),
    (
        "calendar_delete_event",
        "device action: the phone app answers it",
    ),
    (
        "calendar_list_events",
        "device action: the phone app answers it",
    ),
    (
        "calendar_update_event",
        "device action: the phone app answers it",
    ),
    ("contacts_search", "device action: the phone app answers it"),
    (
        "depends_on",
        "a task field a skill names in its hints, not a tool",
    ),
    (
        "google_workspace",
        "gws CLI tool the MCP registry carries; not yet in the native catalogue",
    ),
];

/// The capabilities list and the built-in skills promise tools to the owner. A promise the native
/// chat session cannot keep is how "make a spreadsheet" once failed with "the tools are
/// unavailable": the tools existed over MCP only.
#[tokio::test]
async fn every_advertised_tool_is_in_the_native_catalogue() {
    let names = web_chat_tool_names().await;
    let mut wanted: Vec<String> = hq_tools::capabilities::catalog()
        .iter()
        .flat_map(|c| c.tools.iter().cloned())
        .collect();
    wanted.extend(skill_hint_tool_names());
    wanted.sort();
    wanted.dedup();
    let missing: Vec<&String> = wanted
        .iter()
        // The office tools come with the `suite` feature, which `hq-cli` turns on by default.
        .filter(|w| cfg!(feature = "suite") || !w.starts_with("office_"))
        .filter(|w| !names.contains(w))
        .filter(|w| !NOT_IN_NATIVE_CATALOGUE.iter().any(|(n, _)| n == w))
        .collect();
    assert!(
        missing.is_empty(),
        "advertised but not in the native session catalogue: {missing:?}. Register them in \
         hq_tool_catalog, or add them to NOT_IN_NATIVE_CATALOGUE with a reason. Have: {names:?}"
    );
}

/// What changes HQ itself and that HQ's own chat lists today. Whether a turn has them depends on
/// who is behind it (`hq_core::self_management`), never on the role.
const SELF_MANAGEMENT_IN_CHAT: &[&str] = &[
    "model_switch",
    "task_lifecycle_set",
    "skill_manage",
    "slash_command_manage",
    "watch_create",
    "host_add",
    "host_update",
    "helper_setup",
];

/// Fails before the role stopped removing `task_lifecycle_set`: the owner's own typed chat in lead
/// mode could not set a task setting, and HQ could not say why.
#[tokio::test]
async fn the_owners_typed_chat_lists_the_self_management_tools_in_either_role() {
    for role in [SessionRole::Implementor, SessionRole::Orchestrator] {
        let names = tool_names_for(role).await;
        for tool in SELF_MANAGEMENT_IN_CHAT {
            assert!(
                names.iter().any(|n| n == tool),
                "{role:?}: the owner's typed chat lost {tool}: {names:?}"
            );
        }
    }
}

/// An automated turn and an outside question are not the owner typing: neither lists a tool that
/// changes HQ, and the table is the one place that says which.
#[tokio::test]
async fn an_automated_turn_and_an_ask_list_no_tool_that_changes_hq() {
    use hq_core::self_management::{Provenance, withheld_names};
    for (provenance, session) in [
        (
            Provenance::Automated,
            chat_session_with(SessionRole::Implementor, PermissionMode::Default, |b| {
                b.unattended(true)
            })
            .await,
        ),
        (
            Provenance::Ask,
            chat_session_with(SessionRole::Implementor, PermissionMode::Default, |b| {
                b.ask_turn(true)
            })
            .await,
        ),
    ] {
        let names = session.tool_names().await;
        let withheld = withheld_names(provenance);
        assert!(withheld.contains(&"task_lifecycle_set"), "{provenance:?}");
        for tool in withheld {
            assert!(
                !names.iter().any(|n| n == tool),
                "{provenance:?} still lists {tool}"
            );
        }
        // Everything else is untouched: the turn still has its helpers, tasks and notes.
        for tool in ["harness_session_spawn", "task_create", "vault_search"] {
            assert!(
                names.iter().any(|n| n == tool),
                "{provenance:?} lost {tool}"
            );
        }
    }
}

/// Every self-management tool the chat lists is in the table, so a new one cannot be added
/// without saying who may have it.
#[test]
fn every_self_management_tool_in_chat_has_a_row() {
    for tool in SELF_MANAGEMENT_IN_CHAT {
        assert!(
            hq_core::self_management::entry(tool).is_some(),
            "{tool} has no row in hq_core::self_management::TOOLS"
        );
    }
}
