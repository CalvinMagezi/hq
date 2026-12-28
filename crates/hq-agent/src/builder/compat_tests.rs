//! Contract tests: what a web-chat turn can do. The chat has one mode, so every name here stays
//! callable on the owner's own typed turn.

use super::*;
use crate::session::SessionConfig;
use hq_core::config::HqConfig;
use hq_core::types::PermissionMode;

/// Web chat runs a hosted model, which selects the Cloud tool preset.
const CLOUD_MODEL: &str = "claude-sonnet-5-5";

/// Tools a web-chat turn uses to spawn and steer coding sessions and children.
pub(super) const SPAWN_AND_STEER_TOOLS: &[&str] = &[
    "harness_session_spawn",
    "work_intake",
    "harness_session_failover",
    "harness_session_attach",
    "harness_session_goal",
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
    let session = chat_session(PermissionMode::Default).await;
    let mut names = session.tool_names().await;
    names.sort();
    names
}

async fn chat_session(mode: PermissionMode) -> crate::session::AgentSession {
    chat_session_with(mode, |b| b).await
}

/// A chat session with the builder adjusted first (an unattended turn, an ask).
async fn chat_session_with(
    mode: PermissionMode,
    adjust: impl FnOnce(SessionBuilder) -> SessionBuilder,
) -> crate::session::AgentSession {
    let vault = tempfile::TempDir::new().unwrap();
    let mut config = HqConfig {
        openrouter_api_key: Some("test-key-no-network".to_string()),
        vault_path: vault.path().to_path_buf(),
        ..HqConfig::default()
    };
    // The shell is offered whether or not the machine running the tests has a sandbox.
    config.governance.bash.sandbox = hq_core::config::BashSandboxMode::BestEffort;
    let cwd = vault.path().to_path_buf();
    adjust(SessionBuilder::from_config(&config))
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
async fn the_chat_is_told_to_plan_in_tasks_and_the_vault() {
    let session = chat_session(PermissionMode::Default).await;
    let prompt = session.system_prompt().expect("chat has a system prompt");
    assert!(prompt.contains("## Planning"));
}

#[tokio::test]
async fn a_read_only_session_is_not_told_to_plan() {
    let session = chat_session(PermissionMode::DontAsk).await;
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
    assert!(prompt::plans_in_hq(&names, 0));
    assert!(!prompt::plans_in_hq(&names, 1), "sub-agent");
    for missing in all {
        let mut fewer = names.clone();
        fewer.remove(missing);
        assert!(!prompt::plans_in_hq(&fewer, 0), "without {missing}");
    }
}

/// The web chat can do all of this.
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

/// The owner's chat has the file writers and the shell: nothing takes them away by role. Each one
/// that changes things outside the vault asks the owner first.
#[tokio::test]
async fn web_chat_has_the_writers_and_the_shell() {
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
}

fn implementor_block(can_build_self: bool) -> String {
    let derived = DerivedPromptBlocks {
        can_build_self,
        reads_code: true,
        ..Default::default()
    };
    let block = build_harness_block(
        Some("CALLER INSTRUCTIONS"),
        crate::tool_policy::Preset::Cloud,
        Some(std::path::Path::new("/work")),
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

#[tokio::test]
async fn the_phone_chat_is_not_told_to_use_code_tools_it_does_not_have() {
    use crate::builder::SessionProfile::Standard;
    for (mobile, coding) in [(true, false), (false, true)] {
        let session = super::tests::build_measurement_session_with(Standard, |c| {
            if mobile {
                c.profile = hq_core::config::Profile::Mobile;
            }
        })
        .await;
        let prompt = session.system_prompt().unwrap_or_default();
        for words in [
            "primary coding agent",
            "`edit_file`",
            "`spawn_subagents` for",
        ] {
            assert_eq!(
                prompt.contains(words),
                coding,
                "{words}, on a phone: {mobile}"
            );
        }
        assert!(prompt.contains("## Tool Usage\n\n"));
    }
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
/// add the tool to a group of `hq-tool-catalogue`.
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
         a group of hq-tool-catalogue, or add them to NOT_IN_NATIVE_CATALOGUE with a reason. Have: {names:?}"
    );
}

/// What changes HQ itself and that HQ's own chat lists today. Whether a turn has them depends on
/// who is behind it (`hq_core::self_management`).
const SELF_MANAGEMENT_IN_CHAT: &[&str] = &[
    "model_switch",
    "settings_show",
    "task_lifecycle_set",
    "skill_manage",
    "slash_command_manage",
    "host_add",
    "host_update",
    "helper_setup",
    "config_edit",
    "remote_mcp_add",
    "remote_mcp_remove",
];

/// The owner's own typed chat lists every one of them. (Before the role was removed, lead mode
/// dropped `task_lifecycle_set` and HQ could not say why.)
#[tokio::test]
async fn the_owners_typed_chat_lists_the_self_management_tools() {
    let names = web_chat_tool_names().await;
    for tool in SELF_MANAGEMENT_IN_CHAT {
        assert!(
            names.iter().any(|n| n == tool),
            "the owner's typed chat lost {tool}: {names:?}"
        );
    }
}

/// A turn the owner's answer started has someone to ask but nobody typed it: it lists what an
/// automated turn lists, which is no tool that changes HQ.
#[tokio::test]
async fn a_turn_an_answer_started_lists_no_tool_that_changes_hq() {
    use hq_core::self_management::{Provenance, withheld_names};
    let session = chat_session_with(PermissionMode::Default, |b| b.resumed_by_answer(true)).await;
    let names = session.tool_names().await;
    for tool in withheld_names(Provenance::Automated) {
        assert!(!names.iter().any(|n| n == tool), "still lists {tool}");
    }
}

/// The owner approved a `config_edit` that was parked, and the turn their answer started must be
/// able to make that call: the tool of an approved row is listed, no other tool that changes HQ is,
/// and the list means nothing on a turn the owner's answer did not start.
#[tokio::test]
async fn a_turn_an_answer_started_lists_the_tool_the_owner_approved() {
    use hq_core::self_management::{Provenance, withheld_names};
    let session = chat_session_with(PermissionMode::Default, |b| {
        b.resumed_by_answer(true)
            .resume_allows(vec!["config_edit".into()])
    })
    .await;
    let names = session.tool_names().await;
    assert!(names.iter().any(|n| n == "config_edit"), "{names:?}");
    for tool in withheld_names(Provenance::Automated) {
        if tool != "config_edit" {
            assert!(!names.iter().any(|n| n == tool), "also lists {tool}");
        }
    }
    // A watch or drive turn has no such list: the same names change nothing there.
    let unattended = chat_session_with(PermissionMode::Default, |b| {
        b.unattended(true).resume_allows(vec!["config_edit".into()])
    })
    .await;
    let names = unattended.tool_names().await;
    assert!(!names.iter().any(|n| n == "config_edit"), "{names:?}");
}

/// An automated turn and an outside question are not the owner typing: neither lists a tool that
/// changes HQ, and the table is the one place that says which.
#[tokio::test]
async fn an_automated_turn_and_an_ask_list_no_tool_that_changes_hq() {
    use hq_core::self_management::{Provenance, withheld_names};
    for (provenance, session) in [
        (
            Provenance::Automated,
            chat_session_with(PermissionMode::Default, |b| b.unattended(true)).await,
        ),
        (
            Provenance::Ask,
            chat_session_with(PermissionMode::Default, |b| b.ask_turn(true)).await,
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

/// Tool names a row may name though no surface of this build lists them: the phone app answers the
/// device actions, an in-process child agent has its own three, and the office and Google tools exist
/// only in a build with their cargo feature.
fn named_elsewhere(name: &str) -> Option<&'static str> {
    match name {
        "calendar_create_event"
        | "calendar_list_events"
        | "calendar_update_event"
        | "contacts_search" => Some("device action: the phone app answers it"),
        "document_outline" | "read_symbol" => Some("only an in-process child agent has it"),
        "web_check" => Some("only a confined coder child has it"),
        n if n.starts_with("office_") && !cfg!(feature = "suite") => {
            Some("needs the suite feature")
        }
        "google_workspace" => Some("only the MCP server has it, and only with the gws feature"),
        "sent_log" => Some("listed only where an app is connected"),
        _ => None,
    }
}

/// Every tool name either surface lists: the MCP server and the owner's typed chat, and the
/// chat on a phone.
async fn every_listed_tool_name() -> std::collections::BTreeSet<String> {
    use hq_core::self_management::Provenance;
    use hq_tool_catalogue::{ChatTurn, FileState, ToolServices, build_tools};
    use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
    let dir = tempfile::TempDir::new().unwrap();
    let mut config = HqConfig {
        vault_path: dir.path().to_path_buf(),
        self_update: hq_core::config::SelfUpdateConfig {
            enabled: true,
            ..Default::default()
        },
        topics: hq_core::config::TopicsConfig {
            enabled: true,
            ..Default::default()
        },
        ..HqConfig::default()
    };
    // The shell is offered whether or not the machine running the tests has a sandbox.
    config.governance.bash.sandbox = hq_core::config::BashSandboxMode::BestEffort;
    let mcp = ToolServices::mcp(
        std::sync::Arc::new(hq_vault::VaultClient::new(dir.path().to_path_buf()).unwrap()),
        std::sync::Arc::new(hq_db::Database::open_memory().unwrap()),
        dir.path().join("skills"),
        dir.path().join("Agents"),
        Some(&config),
    );
    let mut chat = ToolServices::chat(
        dir.path(),
        Some(std::sync::Arc::new(hq_db::Database::open_memory().unwrap())),
        &config,
        ChatTurn {
            identity: None,
            provenance: Provenance::OwnerTyped,
            allowed: Vec::new(),
        },
        "session",
        FileState {
            cache: FileStateCache::default(),
            history: FileHistory::default(),
        },
    );
    // The main chat, which is where `send_to_topic` is listed.
    let main = chat
        .db
        .as_ref()
        .unwrap()
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    chat.chat.as_mut().unwrap().identity = Some(
        hq_core::identity::RequestIdentity::from_web_thread(&main, false, false),
    );
    let mut names: std::collections::BTreeSet<String> =
        web_chat_tool_names().await.into_iter().collect();
    for tools in [build_tools(&mcp), build_tools(&chat)] {
        names.extend(tools.iter().map(|t| t.name().to_string()));
    }
    // Some tools need a chat to answer in, so only a relay chat lists them.
    chat.chat.as_mut().unwrap().identity =
        Some(hq_core::identity::RequestIdentity::from_telegram(1));
    names.extend(build_tools(&chat).iter().map(|t| t.name().to_string()));
    names
}

/// A tool nobody gave a row has never been asked what it is: which keys reach it, whether its
/// result taints a session, whether the owner must approve it. Declare it in
/// `crates/hq-tool-api/src/traits/table.rs`, with `&[]` when it is none of those.
#[tokio::test]
async fn every_tool_a_surface_lists_has_declared_traits() {
    let undeclared: Vec<String> = every_listed_tool_name()
        .await
        .into_iter()
        .filter(|n| !hq_tool_api::traits::declared(n))
        .collect();
    assert!(
        undeclared.is_empty(),
        "tools with no row in hq_tool_api::traits::table: {undeclared:?}"
    );
}

/// A row for a tool that no longer exists is a policy for nothing, and a name a later tool could
/// pick up by accident.
#[tokio::test]
async fn every_row_of_the_traits_table_names_a_tool() {
    let listed = every_listed_tool_name().await;
    let stale: Vec<&str> = hq_tool_api::traits::table()
        .iter()
        .map(|(name, _)| *name)
        .filter(|n| !listed.contains(*n) && named_elsewhere(n).is_none())
        .collect();
    assert!(
        stale.is_empty(),
        "rows in hq_tool_api::traits::table for tools no surface lists: {stale:?}"
    );
}

/// The scopes nest: the notes key is the read key plus tasks and note writes, so a tool in either of
/// those is in it, and the handoff key reads what the read key reads about sessions.
#[test]
fn the_notes_key_holds_everything_the_read_and_tasks_keys_hold() {
    use hq_tool_api::traits::{Trait, has, names};
    for t in names(Trait::KeyRead).iter().chain(names(Trait::KeyTasks)) {
        assert!(
            has(t, Trait::KeyNotes),
            "{t} is in a narrower key but not in notes"
        );
    }
    for t in names(Trait::KeyPresence) {
        assert!(
            has(t, Trait::KeyRead),
            "{t}: the read key lost the presence read"
        );
    }
}
