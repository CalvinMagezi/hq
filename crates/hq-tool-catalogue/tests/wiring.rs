//! The catalogue is the only place tools are wired. These tests hold that line.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hq_core::config::{HqConfig, RemoteMcpServer, SelfUpdateConfig};
use hq_core::identity::RequestIdentity;
use hq_core::self_management::Provenance;
use hq_db::Database;
use hq_tool_api::registry::{HqTool, ToolRegistry};
use hq_tool_api::tool_rank::{RankDoc, rank};
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices, build_tools, catalogue};
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use hq_vault::VaultClient;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A configuration with every optional group switched on.
fn rich_config(vault: &Path) -> HqConfig {
    HqConfig {
        vault_path: vault.to_path_buf(),
        self_update: SelfUpdateConfig {
            enabled: true,
            ..SelfUpdateConfig::default()
        },
        topics: hq_core::config::TopicsConfig {
            enabled: true,
            ..Default::default()
        },
        remote_mcp: vec![RemoteMcpServer {
            name: "example".into(),
            url: "https://mcp.example.com/mcp".into(),
            api_key: None,
            live_user_turn_only: true,
        }],
        ..HqConfig::default()
    }
}

fn mcp_services<'a>(vault: &Path, config: &'a HqConfig) -> ToolServices<'a> {
    ToolServices::mcp(
        Arc::new(VaultClient::new(vault.to_path_buf()).unwrap()),
        Arc::new(Database::open_memory().unwrap()),
        vault.join("skills"),
        vault.join("Agents"),
        Some(config),
    )
}

fn chat_services<'a>(
    vault: &Path,
    config: &'a HqConfig,
    identity: Option<RequestIdentity>,
    provenance: Provenance,
) -> ToolServices<'a> {
    ToolServices::chat(
        vault,
        Some(Arc::new(Database::open_memory().unwrap())),
        config,
        ChatTurn {
            identity,
            provenance,
            allowed: Vec::new(),
        },
        "session-1",
        FileState {
            cache: FileStateCache::default(),
            history: FileHistory::default(),
        },
    )
}

fn names(services: &ToolServices) -> Vec<String> {
    build_tools(services)
        .iter()
        .map(|t| t.name().to_string())
        .collect()
}

#[test]
fn no_surface_builds_one_tool_twice() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    for (label, services) in [
        ("mcp", mcp_services(dir.path(), &config)),
        (
            "chat",
            chat_services(
                dir.path(),
                &config,
                Some(RequestIdentity::from_web_thread("th-1", false, false)),
                Provenance::OwnerTyped,
            ),
        ),
    ] {
        let mut seen = BTreeSet::new();
        for name in names(&services) {
            assert!(seen.insert(name.clone()), "{label} builds {name} twice");
        }
    }
}

fn chat_rank_docs(tools: &[Box<dyn HqTool>]) -> Vec<RankDoc<'_>> {
    tools
        .iter()
        .map(|tool| RankDoc {
            name: tool.name(),
            hint: tool.search_hint().unwrap_or_else(|| tool.description()),
            description: "",
            keywords: &[],
        })
        .collect()
}

#[test]
fn every_chat_catalogue_name_is_its_own_top_search_result() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut tools = build_tools(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::OwnerTyped,
    ));
    tools.sort_by(|a, b| a.name().cmp(b.name()));
    let docs = chat_rank_docs(&tools);
    let failures: Vec<_> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, doc)| (rank(&docs, doc.name, 1) != [i]).then_some(doc.name))
        .collect();
    assert!(
        failures.is_empty(),
        "exact chat search failed for {failures:?}"
    );
}

#[test]
fn plain_language_tool_search_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut mcp = ToolRegistry::new();
    for tool in build_tools(&mcp_services(dir.path(), &config)) {
        mcp.register(tool);
    }
    let mut chat = build_tools(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::OwnerTyped,
    ));
    chat.sort_by(|a, b| a.name().cmp(b.name()));
    let docs = chat_rank_docs(&chat);
    let cases = [
        ("what did we talk about last week", "session_search"),
        ("what is my helper doing", "harness_session_status"),
        ("find notes about billing", "vault_search"),
        (
            "start a coding agent on my computer",
            "harness_session_spawn",
        ),
        ("show me task details by id", "task_get"),
        ("list open tasks", "task_list"),
        ("merge my pull request", "pr_merge"),
        ("run a command on my laptop", "host_run"),
        (
            "open a terminal on my laptop and keep it open",
            "host_terminal",
        ),
        (
            "copy a screenshot from my laptop into the chat",
            "host_file",
        ),
    ];
    let mut failures = Vec::new();
    for (query, expected) in cases {
        let discovered = mcp.discover(None, Some(query));
        let mcp_first = discovered.first().map(|tool| tool.name.as_str());
        let chat_first = rank(&docs, query, 1).first().map(|&idx| docs[idx].name);
        for (surface, first) in [("MCP", mcp_first), ("chat", chat_first)] {
            if first != Some(expected) {
                failures.push(format!(
                    "{surface} {query:?}: expected {expected}, got {first:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn every_group_has_a_unique_id() {
    let mut seen = BTreeSet::new();
    for spec in catalogue() {
        assert!(seen.insert(spec.id), "two groups are named {}", spec.id);
    }
}

#[test]
fn the_surfaces_differ_only_where_a_group_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mcp: BTreeSet<String> = names(&mcp_services(dir.path(), &config))
        .into_iter()
        .collect();
    let chat: BTreeSet<String> = names(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::OwnerTyped,
    ))
    .into_iter()
    .collect();
    // Both surfaces carry the common core.
    for core in [
        "vault_search",
        "task_create",
        "notify_owner",
        "git_status",
        "load_skill",
    ] {
        assert!(mcp.contains(core) && chat.contains(core), "{core} missing");
    }
    // What one surface has and the other does not is deliberate: it is a group's `surfaces`.
    for only_mcp in [
        "hq_presence",
        "agent_delegate",
        "list_skills",
        "web_search",
        "list_dir",
    ] {
        assert!(
            mcp.contains(only_mcp),
            "{only_mcp} should be in the MCP server"
        );
        assert!(
            !chat.contains(only_mcp),
            "{only_mcp} should not be in the chat"
        );
    }
    for only_chat in [
        "look_at_image",
        "settings_show",
        "remote_mcp_add",
        "browser",
    ] {
        assert!(
            chat.contains(only_chat),
            "{only_chat} should be in the chat"
        );
        assert!(!mcp.contains(only_chat), "{only_chat} should not be in MCP");
    }
}

#[test]
fn a_turn_nobody_typed_does_not_list_the_tools_that_change_hq() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let typed = names(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::OwnerTyped,
    ));
    let automated = names(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::Automated,
    ));
    // The groups marked `gated` leave a withheld tool out; the others are held back by governance.
    for tool in [
        "task_lifecycle_set",
        "model_switch",
        "settings_show",
        "config_edit",
        "routine",
    ] {
        assert!(
            typed.iter().any(|n| n == tool),
            "{tool} missing on a typed turn"
        );
        assert!(
            !automated.iter().any(|n| n == tool),
            "{tool} listed on an automated turn"
        );
    }
}

/// The two registries hold no tool wiring of their own: no factory call, no constructor of a
/// tool. A tool is added to a group in `hq-tool-catalogue`.
#[test]
fn the_registries_name_no_tool_factory() {
    let root = repo_root();
    for file in [
        "crates/hq-mcp/src/registry.rs",
        "crates/hq-agent/src/builder/tools.rs",
    ] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        // Production code only: the tests at the end of a file may build what they like.
        let production = text.split("#[cfg(test)]").next().unwrap();
        for (n, line) in production.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            assert!(
                !code.contains("::create_") && !code.contains("hq_tools::"),
                "{file}:{} wires a tool by hand: {line}. Put it in a group of hq-tool-catalogue.",
                n + 1
            );
        }
    }
}

/// Every tool type the sources define is built by some group, on some surface, or is on the short
/// list below with its reason. A tool nobody builds is dead code or a tool wired by hand.
#[test]
fn every_tool_type_in_the_source_is_in_the_catalogue() {
    let root = repo_root();
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut built: BTreeSet<String> = BTreeSet::new();
    let mut chat = chat_services(dir.path(), &config, None, Provenance::OwnerTyped);
    // The main chat, which is where `send_to_topic` is listed.
    let main = chat
        .db
        .as_ref()
        .unwrap()
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    chat.chat.as_mut().unwrap().identity =
        Some(RequestIdentity::from_web_thread(&main, false, false));
    // A relay chat, the only place the timed watch tools are built.
    let relay = chat_services(
        dir.path(),
        &config,
        Some(RequestIdentity::from_telegram(1)),
        Provenance::OwnerTyped,
    );
    let services = [mcp_services(dir.path(), &config), chat, relay];
    for services in &services {
        for tool in build_tools(services) {
            built.insert(base_name(tool.type_label()));
        }
    }
    let defined = tool_types_in_source(&root);
    let not_in_catalogue: BTreeMap<&str, &str> = NOT_IN_CATALOGUE.iter().copied().collect();
    let mut missing = Vec::new();
    for (ty, file) in &defined {
        if built.contains(ty) || not_in_catalogue.contains_key(ty.as_str()) {
            continue;
        }
        // Types behind a cargo feature this test run did not turn on.
        if ((file.contains("hq-tools-office") || ty == "DriveSaveTool") && !cfg!(feature = "suite"))
            || (ty == "GoogleWorkspaceTool" && !cfg!(feature = "gws"))
        {
            continue;
        }
        missing.push(format!("{ty} ({file})"));
    }
    assert!(
        missing.is_empty(),
        "tool types no group of hq-tool-catalogue builds: {missing:?}. Add them to a group, or to \
         NOT_IN_CATALOGUE with the reason."
    );
    for ty in not_in_catalogue.keys() {
        assert!(
            defined.contains_key(*ty),
            "NOT_IN_CATALOGUE names {ty}, which no source defines any more: remove the line"
        );
        assert!(
            !built.contains(*ty),
            "{ty} is in the catalogue now: remove it from NOT_IN_CATALOGUE"
        );
    }
}

/// Tool types the catalogue does not build, each with the reason. A new line needs a reason a
/// reviewer accepts.
const NOT_IN_CATALOGUE: &[(&str, &str)] = &[
    (
        "LaneQuotasTool",
        "the `lanes` view inside the `allowance` tool",
    ),
    (
        "CopilotCreditsTool",
        "the `copilot` view inside the `allowance` tool",
    ),
    (
        "BudgetStatusTool",
        "the hidden `spend` view inside the `allowance` tool",
    ),
];

fn base_name(type_label: &str) -> String {
    let no_generics = type_label.split('<').next().unwrap_or(type_label);
    no_generics
        .rsplit("::")
        .next()
        .unwrap_or(no_generics)
        .to_string()
}

/// Every `impl HqTool for X` outside test code: type name to file.
fn tool_types_in_source(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.join("crates")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name != "tests" && name != "target" && name != "benches" {
                    stack.push(path);
                }
                continue;
            }
            if !name.ends_with(".rs") || name == "tests.rs" || name.ends_with("_tests.rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let production = cut_at_test_module(&text);
            for ty in impl_hq_tool_for(production) {
                out.insert(
                    ty,
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .to_string(),
                );
            }
        }
    }
    out
}

fn cut_at_test_module(text: &str) -> &str {
    let mut at = text.len();
    let mut from = 0;
    while let Some(i) = text[from..].find("#[cfg(test)]") {
        let pos = from + i;
        let rest = text[pos + "#[cfg(test)]".len()..].trim_start();
        if rest.starts_with("mod ")
            || rest.starts_with("pub mod ")
            || rest.starts_with("pub(crate) mod ")
        {
            at = pos;
            break;
        }
        from = pos + 1;
    }
    &text[..at]
}

fn impl_hq_tool_for(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if !line.starts_with("impl") || !line.contains("HqTool for ") {
            continue;
        }
        let after = line.split("HqTool for ").nth(1).unwrap_or("");
        let ty: String = after
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !ty.is_empty() {
            out.push(ty);
        }
    }
    out
}

#[tokio::test]
async fn explain_tool_visibility_says_where_a_tool_is_built_and_who_reaches_it() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let services = mcp_services(dir.path(), &config);
    let tools = build_tools(&services);
    let explain = tools
        .iter()
        .find(|t| t.name() == "explain_tool_visibility")
        .expect("the MCP surface carries the explain call");
    let out = explain
        .execute(serde_json::json!({"tool": "vault_search"}))
        .await
        .unwrap();
    assert_eq!(out["built_for_mcp_by"], "vault");
    assert_eq!(out["built_for_chat_by"], "vault");
    assert_eq!(out["result_taints_a_session"], true);
    assert!(
        out["scoped_keys_that_reach_it"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "notes")
    );
    assert_eq!(out["phone_schema"], "eager: its schema goes out every turn");

    // An old name resolves to the new tool, and a chat-only tool is not an MCP one.
    let old = explain
        .execute(serde_json::json!({"tool": "context_ask_hq"}))
        .await
        .unwrap();
    assert_eq!(old["tool"], "context_find");
    let chat_only = explain
        .execute(serde_json::json!({"tool": "settings_show"}))
        .await
        .unwrap();
    assert!(chat_only["built_for_mcp_by"].is_null());
    assert_eq!(chat_only["built_for_chat_by"], "settings_show");
    assert_eq!(chat_only["owner_approval"], "none");
    let git = explain
        .execute(serde_json::json!({"tool": "git_commit"}))
        .await
        .unwrap();
    assert_eq!(git["owner_approval"], "zone B: the owner's tap");
    assert_eq!(git["dropped_on_a_phone_install"], true);
}

#[test]
fn only_a_typed_turn_in_the_main_chat_can_pass_work_to_a_topic() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = rich_config(dir.path());
    config.topics.enabled = true;
    let mut services = chat_services(dir.path(), &config, None, Provenance::OwnerTyped);
    let main = services
        .db
        .as_ref()
        .unwrap()
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    let mut listed = |thread: &str, provenance| {
        let chat = services.chat.as_mut().unwrap();
        chat.identity = Some(RequestIdentity::from_web_thread(thread, false, false));
        chat.provenance = provenance;
        names(&services).iter().any(|n| n == "send_to_topic")
    };
    assert!(listed(&main, Provenance::OwnerTyped));
    assert!(!listed("a-topic-chat", Provenance::OwnerTyped));
    for provenance in [Provenance::Automated, Provenance::Ask, Provenance::SubAgent] {
        assert!(!listed(&main, provenance), "{provenance:?}");
    }
}

#[test]
fn only_a_typed_turn_in_the_main_chat_can_split_work() {
    let dir = tempfile::tempdir().unwrap();
    // Jobs beside the chat do not need Topics.
    let config = rich_config(dir.path());
    let mut services = chat_services(dir.path(), &config, None, Provenance::OwnerTyped);
    let main = services
        .db
        .as_ref()
        .unwrap()
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    let mut listed = |thread: &str, provenance| {
        let chat = services.chat.as_mut().unwrap();
        chat.identity = Some(RequestIdentity::from_web_thread(thread, false, false));
        chat.provenance = provenance;
        names(&services).iter().any(|n| n == "split_work")
    };
    assert!(listed(&main, Provenance::OwnerTyped));
    assert!(!listed("a-job-beside-it", Provenance::OwnerTyped));
    for provenance in [Provenance::Automated, Provenance::Ask, Provenance::SubAgent] {
        assert!(!listed(&main, provenance), "{provenance:?}");
    }
}

/// A `\` at the end of a line that is itself escaped sends the model a backslash, a newline and the
/// indent of the source, on every turn.
#[test]
fn no_tool_text_carries_the_layout_of_the_source() {
    fn texts(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|v| texts(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| texts(v, out)),
            _ => {}
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut bad = Vec::new();
    for tool in build_tools(&mcp_services(dir.path(), &config)) {
        let mut all = vec![tool.description().to_string()];
        texts(&tool.parameters(), &mut all);
        for text in all {
            if text.contains("\\\n") || text.contains("     ") {
                bad.push(format!("{}: {text:.80}", tool.name()));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The owner is never shown a card for a call that could not run. A tool that changes HQ itself,
/// or types into a helper, and needs arguments says so itself when they are missing, before anyone is asked.
#[tokio::test]
async fn a_tool_the_owner_approves_refuses_an_empty_call_before_asking() {
    use hq_core::types::ValidationResult;
    use hq_tool_api::traits::{Trait, has};
    // Asked about after outside text by name (`tainted_calls`), not by a trait.
    const ALSO: [&str; 2] = ["harness_session_send", "host_send"];
    // `my_tool` asks only for the actions that change something, so an empty call asks nobody. The
    // two self-update tools belong to the updater and are not covered yet.
    const LEFT_OUT: [&str; 3] = ["my_tool", "self_update_install", "self_update_rollback"];
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut silent = Vec::new();
    for tool in build_tools(&mcp_services(dir.path(), &config)) {
        let name = tool.name();
        let needs = tool.parameters()["required"]
            .as_array()
            .is_some_and(|r| !r.is_empty());
        if needs
            && (ALSO.contains(&name) || has(name, Trait::ZoneC))
            && !LEFT_OUT.contains(&name)
            && matches!(
                hq_tool_api::registry::check_before_asking(tool.as_ref(), &serde_json::json!({}))
                    .await,
                ValidationResult::Ok
            )
        {
            silent.push(name.to_string());
        }
    }
    assert!(
        silent.is_empty(),
        "these would ask the owner about a call with nothing in it; return true from \
         `checks_arguments`: {silent:?}"
    );
}

/// A tool connected with the owner's sign-in opens for a caller from outside only through the door
/// `google` and `lockbox_call` use, and for a change not at all without a yes to that call.
#[tokio::test]
async fn a_connected_tool_is_guarded_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let config = HqConfig {
        remote_mcp: vec![hq_core::config::RemoteMcpServer {
            name: "garden".into(),
            url: "https://mcp.example.com/mcp".into(),
            api_key: Some("lockbox:garden".into()),
            live_user_turn_only: false,
        }],
        ..rich_config(dir.path())
    };
    let tools = build_tools(&mcp_services(dir.path(), &config));
    let call = tools.iter().find(|t| t.name() == "garden_call").unwrap();
    let said = call
        .execute(serde_json::json!({"tool": "delete_page", "args": {}, "_hq_actor": "agent:x"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        said.starts_with(hq_tools::lockbox::door::NOT_FROM_HERE),
        "{said}"
    );
}

/// Asks about a screen, a phone or a board must reach the tool that does it. HQ's chat names at
/// most three tools on its own (`tool_hint`), so the right one has to be among them.
#[test]
fn a_device_ask_finds_the_device_tool() {
    let dir = tempfile::tempdir().unwrap();
    let config = rich_config(dir.path());
    let mut chat = build_tools(&chat_services(
        dir.path(),
        &config,
        None,
        Provenance::OwnerTyped,
    ));
    chat.sort_by(|a, b| a.name().cmp(b.name()));
    let docs = chat_rank_docs(&chat);
    let cases = [
        (
            "open the app on my phone and tap the settings button",
            "computer_screen",
        ),
        ("tap allow on my Note", "computer_screen"),
        (
            "click the permission dialog on my laptop",
            "computer_screen",
        ),
        ("take a screenshot of my phone", "computer_screen"),
        ("what is on my laptop screen right now", "computer_screen"),
        ("is my ESP32 board plugged in", "device_state"),
        ("check the battery on the air", "device_state"),
        ("flash the esp32 firmware", "host_run"),
        ("read the serial log from the board", "host_terminal"),
        ("change the brightness on my phone", "phone_adb"),
        ("send this file to my laptop", "host_file"),
    ];
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|(query, expected)| {
            let top: Vec<&str> = rank(&docs, query, 3)
                .iter()
                .map(|&i| docs[i].name)
                .collect();
            (!top.contains(expected))
                .then(|| format!("{query:?}: expected {expected}, got {top:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
