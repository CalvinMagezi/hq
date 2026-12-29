//! MCP tool registry setup: asks the one tool catalogue for the MCP surface.

use hq_core::config::{HqConfig, Profile};
use hq_db::Database;
use hq_tool_api::registry::ToolRegistry;
use hq_tool_catalogue::ToolServices;
use hq_tools_web::remote_mcp::REMOTE_MCP_CATEGORY;
use hq_vault::VaultClient;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// Create the default tool registry with all built-in tools.
///
/// `skills_dir` is `hq_core::skills_dir` of the vault and `agents_dir` is its `Agents/`. Which
/// tools exist, and which of them this surface carries, is `hq_tool_catalogue`'s list: nothing is
/// wired here.
pub fn create_default_registry(
    vault_client: Arc<VaultClient>,
    db: Arc<Database>,
    skills_dir: PathBuf,
    agents_dir: PathBuf,
    config: Option<&HqConfig>,
) -> ToolRegistry {
    create_registry_with(vault_client, db, skills_dir, agents_dir, config, None)
}

/// The same, in a process that runs the web server: `secret_intake` is the server's own pending
/// store, so a card an MCP tool files is one the owner's route can fulfil. Without it (a stdio
/// server) `lockbox_request` answers that it cannot ask.
pub fn create_registry_with(
    vault_client: Arc<VaultClient>,
    db: Arc<Database>,
    skills_dir: PathBuf,
    agents_dir: PathBuf,
    config: Option<&HqConfig>,
    secret_intake: Option<hq_tool_catalogue::SecretIntake>,
) -> ToolRegistry {
    let services = ToolServices::mcp(vault_client, db, skills_dir, agents_dir, config)
        .with_secret_intake(secret_intake);
    let tools = hq_tool_catalogue::build_tools(&services);

    let mut registry = ToolRegistry::new();
    for tool in tools {
        registry.register(tool);
    }
    if let Some(profile) = config.map(|c| c.profile) {
        // Mobile drops git and the self-updater; lite keeps tasks only; the other editions drop
        // nothing here. The chat agent's own builder asks the same question
        // (`Profile::drops_tool_category`).
        registry.retain(|t| keeps(profile, t.category()));
    }
    registry
}

/// Reads the settings in force. `HqConfig::load_cached`, except in tests.
type ReadConfig = Box<dyn Fn() -> anyhow::Result<HqConfig> + Send + Sync>;

/// The registry a long-running server hands out. A connected tool (`remote_mcp:`) can be added or
/// removed while it runs (Settings, Lockbox, or `remote_mcp_add`), so that part is built again when
/// the list changes. Every other tool is built once and kept, with whatever it holds.
pub struct LiveRegistry {
    current: Mutex<(String, Arc<ToolRegistry>)>,
    refresh: Option<Refresh>,
}

/// The registry again, with the connected tools as this config has them.
type Rebuild = Box<dyn Fn(&ToolRegistry, &HqConfig) -> ToolRegistry + Send + Sync>;

struct Refresh {
    read: ReadConfig,
    build: Rebuild,
}

impl LiveRegistry {
    /// A registry that never changes.
    pub fn fixed(registry: Arc<ToolRegistry>) -> Self {
        Self {
            current: Mutex::new((String::new(), registry)),
            refresh: None,
        }
    }

    /// `registry`, as `create_registry_with` built it from these, kept in step with `config.yaml`.
    pub fn following_config(
        registry: ToolRegistry,
        vault_client: Arc<VaultClient>,
        db: Arc<Database>,
        skills_dir: PathBuf,
        agents_dir: PathBuf,
        profile: Profile,
    ) -> Self {
        Self::following(
            registry,
            vault_client,
            db,
            skills_dir,
            agents_dir,
            profile,
            Box::new(HqConfig::load_cached),
        )
    }

    fn following(
        registry: ToolRegistry,
        vault_client: Arc<VaultClient>,
        db: Arc<Database>,
        skills_dir: PathBuf,
        agents_dir: PathBuf,
        profile: Profile,
        read: ReadConfig,
    ) -> Self {
        let seen = read().map(|c| connected_key(&c)).unwrap_or_default();
        let refresh = Refresh {
            read,
            build: Box::new(move |old, config| {
                let services = ToolServices::mcp(
                    vault_client.clone(),
                    db.clone(),
                    skills_dir.clone(),
                    agents_dir.clone(),
                    Some(config),
                );
                let mut tools = hq_tool_catalogue::build_group(REMOTE_MCP_CATEGORY, &services);
                tools.retain(|t| keeps(profile, t.category()));
                // The record of sends comes with the connected tools and goes with the last.
                let log = hq_tool_catalogue::WITH_THE_CONNECTED;
                let logs = tools.iter().any(|t| t.name() == log);
                let mut next = old.with_category(REMOTE_MCP_CATEGORY, tools);
                if !logs {
                    next.retain(|t| t.name() != log);
                }
                next
            }),
        };
        Self {
            current: Mutex::new((seen, Arc::new(registry))),
            refresh: Some(refresh),
        }
    }

    /// The registry as the settings have it now. A config that cannot be read changes nothing.
    pub fn current(&self) -> Arc<ToolRegistry> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(refresh) = &self.refresh
            && let Ok(config) = (refresh.read)()
        {
            let key = connected_key(&config);
            if key != current.0 {
                let next = (refresh.build)(&current.1, &config);
                *current = (key, Arc::new(next));
            }
        }
        current.1.clone()
    }
}

/// What the connected tools are built from, as one comparable word.
fn connected_key(config: &HqConfig) -> String {
    serde_json::to_string(&(&config.remote_mcp, config.governance.remote_mcp_ask))
        .unwrap_or_default()
}

/// Whether `profile` registers tools of `category`.
fn keeps(profile: Profile, category: &str) -> bool {
    if profile.is_lite() {
        LITE_CATEGORIES.contains(&category)
    } else {
        !profile.drops_tool_category(category)
    }
}

/// The tool categories `profile: lite` keeps: tasks only. The note tools are out too, since they
/// could read `_system` and the other hidden folders. Everything else (the
/// shell and file tools, coding-agent sessions, hosts, web search and fetch, image generation,
/// email, GitHub, remote MCP servers, sub-agents and the chat agent's own tools) is not
/// registered, so no transport can reach it.
pub const LITE_CATEGORIES: &[&str] = &["tasks"];

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::RemoteMcpServer;

    /// A tool connected while the server runs is there on the next ask, and a removed one is gone.
    #[test]
    fn the_connected_tools_follow_the_config() {
        let vault = tempfile::TempDir::new().unwrap();
        let vault_path = vault.path().to_path_buf();
        let client = Arc::new(VaultClient::new(vault_path.clone()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        let config = Arc::new(Mutex::new(HqConfig::default()));
        let seen = config.clone();
        let live = LiveRegistry::following(
            create_default_registry(
                client.clone(),
                db.clone(),
                vault_path.join("skills"),
                vault_path.join("agents"),
                Some(&HqConfig::default()),
            ),
            client,
            db,
            vault_path.join("skills"),
            vault_path.join("agents"),
            Profile::Full,
            Box::new(move || Ok(seen.lock().unwrap().clone())),
        );
        let before = live.current();
        assert!(before.get("wiki_call").is_none());

        config.lock().unwrap().remote_mcp = vec![RemoteMcpServer {
            name: "wiki".into(),
            url: "https://example.com/mcp".into(),
            api_key: None,
            live_user_turn_only: true,
        }];
        let with = live.current();
        assert!(with.get("wiki_call").is_some() && with.get("wiki_discover").is_some());
        assert!(with.get("sent_log").is_some());
        assert_eq!(with.len(), before.len() + 3);

        config.lock().unwrap().remote_mcp.clear();
        let after = live.current();
        assert!(after.get("wiki_call").is_none());
        assert_eq!(after.len(), before.len());
    }

    fn real_registry(vault: &tempfile::TempDir) -> ToolRegistry {
        let vault_path = vault.path().to_path_buf();
        create_default_registry(
            Arc::new(VaultClient::new(vault_path.clone()).unwrap()),
            Arc::new(Database::open_memory().unwrap()),
            vault_path.join("skills"),
            vault_path.join("agents"),
            None,
        )
    }

    /// The self-updater's tools exist only when `self_update.enabled` is set, so the profile tests
    /// turn it on; otherwise "mobile drops them" would hold for the wrong reason.
    fn registry_for(vault: &tempfile::TempDir, profile: hq_core::config::Profile) -> ToolRegistry {
        let vault_path = vault.path().to_path_buf();
        let config = HqConfig {
            profile,
            self_update: hq_core::config::SelfUpdateConfig {
                enabled: true,
                ..hq_core::config::SelfUpdateConfig::default()
            },
            ..HqConfig::default()
        };
        create_default_registry(
            Arc::new(VaultClient::new(vault_path.clone()).unwrap()),
            Arc::new(Database::open_memory().unwrap()),
            vault_path.join("skills"),
            vault_path.join("agents"),
            Some(&config),
        )
    }

    /// A phone has no `git` and no binary self-updater, so neither is reachable through any
    /// transport; the chat agent, vault, tasks and web tools stay, and so do the coding-agent
    /// tools, because a phone instance drives sessions on hosts elsewhere.
    #[test]
    fn the_mobile_registry_drops_git_and_the_self_updater_and_keeps_the_rest() {
        use hq_core::config::Profile;
        let vault = tempfile::TempDir::new().unwrap();
        let full = registry_for(&vault, Profile::Full).categories();
        let mobile = registry_for(&vault, Profile::Mobile).categories();
        for removed in hq_core::config::MOBILE_REMOVED_TOOL_CATEGORIES {
            assert!(
                full.iter().any(|c| c == removed),
                "{removed} missing from full, so mobile dropping it proves nothing"
            );
            assert!(
                !mobile.iter().any(|c| c == removed),
                "{removed} still on mobile"
            );
        }
        for kept in ["tasks", "vault", "web", "harness"] {
            assert!(mobile.iter().any(|c| c == kept), "{kept} missing on mobile");
        }
        assert!(mobile.len() < full.len());
    }

    /// Lite stays narrower than mobile, and a mobile instance is never made narrower than Lite.
    #[test]
    fn mobile_keeps_more_than_lite() {
        use hq_core::config::Profile;
        let vault = tempfile::TempDir::new().unwrap();
        let lite = registry_for(&vault, Profile::Lite).list().len();
        let mobile = registry_for(&vault, Profile::Mobile).list().len();
        assert!(mobile > lite, "mobile {mobile} vs lite {lite}");
    }

    /// A typo or a renamed tool would silently drop a confirmation, so every entry must be a
    /// real tool. Two are registered only with config or a build feature.
    #[test]
    fn every_connector_confirm_tool_exists() {
        const OPTIONAL: &[&str] = &[
            "google_workspace",
            "self_update_install",
            "self_update_rollback",
        ];
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);
        let missing: Vec<_> = crate::gateway::connector_confirm_tools()
            .iter()
            .filter(|name| registry.get(name).is_none() && !OPTIONAL.contains(name))
            .collect();
        assert!(missing.is_empty(), "not registered tools: {missing:?}");
    }

    /// An old tool name is answered by the gateway, never registered: a catalogue that listed
    /// both names would put two tools in front of the model for one job.
    #[test]
    fn renamed_tools_are_registered_once_under_the_new_name() {
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);

        for alias in hq_tool_api::aliases::ALIASES {
            assert!(
                registry.get(alias.old).is_none(),
                "{} is registered, so a catalogue would list it beside {}",
                alias.old,
                alias.new
            );
            if registry.get(alias.new).is_none() {
                // Tools only the chat session builds (settings, models) are checked there.
                continue;
            }
        }
        for name in [
            "session_message_send",
            "work_intake",
            "helper_handover",
            "context_find",
            "allowance",
        ] {
            assert!(registry.get(name).is_some(), "{name} is not registered");
        }
        for (name, _) in hq_tool_api::aliases::RETIRED {
            assert!(registry.get(name).is_none(), "{name} is retired");
        }
    }

    /// Agents reaching HQ over MCP can set reminders, and the writers are not read-only.
    #[test]
    fn the_reminder_tools_are_registered_in_their_own_category() {
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);
        for name in [
            "remind_create",
            "remind_list",
            "remind_update",
            "remind_cancel",
        ] {
            let tool = registry
                .get(name)
                .unwrap_or_else(|| panic!("{name} is not registered"));
            assert_eq!(tool.category(), "reminders", "{name}");
            assert_eq!(tool.is_read_only(), name == "remind_list", "{name}");
        }
        assert!(registry.categories().contains(&"reminders".to_string()));
    }

    /// Agents reaching HQ over MCP can notify the owner.
    #[test]
    fn notify_owner_is_registered_and_not_read_only() {
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);
        let tool = registry
            .get("notify_owner")
            .expect("notify_owner is registered");
        assert!(!tool.is_read_only());
        assert_eq!(tool.category(), "notifications");
    }

    /// A read-only chat turn denies every tool that does not say it only reads, so a
    /// vault read tool missing the flag would leave that turn unable to look anything up.
    #[test]
    fn vault_reads_are_marked_read_only_and_vault_writes_are_not() {
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);
        for name in [
            "vault_read",
            "vault_outline",
            "vault_read_section",
            "vault_context",
            "vault_list",
            "vault_batch_read",
            "vault_search",
            "vault_find_similar",
            "vault_backlinks",
            "vault_links",
            "vault_tags",
            "vault_inventory",
            "memory_entity_graph",
            "context_packet",
            "context_orient",
            "context_search",
            "context_read",
            "context_expand",
            "context_related",
            "context_find",
            "list_agents",
            "load_agent",
        ] {
            let tool = registry
                .get(name)
                .unwrap_or_else(|| panic!("{name} is not registered"));
            assert!(tool.is_read_only(), "{name} only reads and must say so");
        }
        for name in [
            "vault_write_note",
            "vault_append_note",
            "vault_patch_section",
            "vault_import",
            "vault_reindex",
            "context_note_write",
            "hq_ask",
        ] {
            let tool = registry
                .get(name)
                .unwrap_or_else(|| panic!("{name} is not registered"));
            assert!(
                !tool.is_read_only(),
                "{name} changes state and must not be read-only"
            );
        }
    }

    /// `hq_read` goes by the tool's trait, and the folder rules (`egress.rules`), the ledger and a
    /// read-only turn go by what the tool says of itself. A tool the two disagree on would be
    /// handed out by one and not held to the rules of the other.
    #[test]
    fn the_read_only_trait_and_the_tools_own_word_agree() {
        use hq_tool_api::traits::{Trait, names};
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);
        let wrong: Vec<_> = names(Trait::ReadOnly)
            .iter()
            .filter(|name| registry.get(name).is_some_and(|t| !t.is_read_only()))
            .collect();
        assert!(
            wrong.is_empty(),
            "read-only by trait, not by their own word: {wrong:?}"
        );
    }

    /// An allowlist entry that names no tool is a scope that silently grants less
    /// than documented, and a typo can hide a tool that was meant to stay out.
    #[test]
    fn every_scoped_allowlist_name_is_a_registered_tool() {
        let vault = tempfile::TempDir::new().unwrap();
        let registry = real_registry(&vault);

        for (scope, list) in [
            ("spark", crate::gateway::spark_readonly_allowlist()),
            ("handoff", crate::gateway::handoff_allowlist()),
            ("tasks", crate::gateway::tasks_allowlist()),
            ("notes", crate::gateway::notes_allowlist()),
            ("agent", crate::gateway::agent_allowlist()),
            ("presence", crate::gateway::presence_allowlist()),
        ] {
            for name in list {
                assert!(
                    registry.get(name).is_some(),
                    "{scope} allows unknown tool {name}"
                );
            }
        }
    }
    /// The end-to-end check for the tasks scope against the real tools: filing a task with
    /// tags on that scope sets none, and the vault tools are out of reach entirely.
    #[tokio::test]
    async fn the_tasks_scope_files_tasks_without_touching_the_vault() {
        let vault = tempfile::TempDir::new().unwrap();
        std::fs::write(vault.path().join("secret.md"), "private note").unwrap();
        let registry = real_registry(&vault);
        let db = Database::open_memory().unwrap();
        let tasks = Some(crate::gateway::tasks_allowlist());

        let call = |tool: &str, args: serde_json::Value| {
            serde_json::json!({"tool": tool, "args": args})
                .as_object()
                .unwrap()
                .clone()
        };

        let filed = crate::gateway::handle_call(
            &registry,
            Some(&call(
                "task_create",
                serde_json::json!({"title": "from an editor agent", "tags": ["relay", "agent-worker", "claude-code"]}),
            )),
            &db,
            tasks,
        )
        .await
        .unwrap();
        let text = format!("{filed:?}");
        assert!(
            text.contains("mcp:tasks"),
            "attributed to the scope, not a name the caller chose: {text}"
        );

        assert!(
            !vault.path().join("_mailboxes").exists(),
            "the tasks scope writes no mailbox"
        );

        for (tool, args) in [
            ("vault_read", serde_json::json!({"path": "secret.md"})),
            ("vault_search", serde_json::json!({"query": "private"})),
            (
                "harness_session_spawn",
                serde_json::json!({"harness": "claude-code", "cwd": "/tmp"}),
            ),
        ] {
            let denied =
                crate::gateway::handle_call(&registry, Some(&call(tool, args)), &db, tasks).await;
            assert!(denied.is_err(), "{tool} must be refused on the tasks scope");
        }

        // task_update and task_comment_add go through the same gateway marker.
        // The created task's id, read out of the tool result (Debug-escaped JSON text).
        let id = text
            .split("\\\"id\\\":\\\"")
            .nth(1)
            .and_then(|rest| rest.split('\\').next())
            .unwrap_or("")
            .to_string();
        assert!(id.len() > 5, "found the filed task's id in {text}");
        let moved = crate::gateway::handle_call(
            &registry,
            Some(&call(
                "task_update",
                serde_json::json!({"id": id, "status": "in_progress", "tags": ["relay"]}),
            )),
            &db,
            tasks,
        )
        .await
        .unwrap();
        assert!(
            !format!("{moved:?}").contains("isError: Some(true)"),
            "{moved:?}"
        );
        let commented = crate::gateway::handle_call(
            &registry,
            Some(&call(
                "task_comment_add",
                serde_json::json!({"task_id": id, "body": "hello", "author": "the owner"}),
            )),
            &db,
            tasks,
        )
        .await
        .unwrap();
        assert!(
            format!("{commented:?}").contains("mcp:tasks"),
            "{commented:?}"
        );
        assert!(
            !vault.path().join("_mailboxes").exists(),
            "update and comment write no mailbox either"
        );
    }
    #[test]
    fn the_lite_profile_registers_only_tasks() {
        let vault = tempfile::TempDir::new().unwrap();
        let vault_path = vault.path().to_path_buf();
        let build = |lite: bool| {
            let cfg = HqConfig {
                profile: if lite {
                    hq_core::config::Profile::Lite
                } else {
                    hq_core::config::Profile::Full
                },
                ..HqConfig::default()
            };
            create_default_registry(
                Arc::new(VaultClient::new(vault_path.clone()).unwrap()),
                Arc::new(Database::open_memory().unwrap()),
                vault_path.join("skills"),
                vault_path.join("agents"),
                Some(&cfg),
            )
        };
        let (full, lite) = (build(false), build(true));
        assert!(full.len() > lite.len() && lite.len() >= 2);
        assert_eq!(lite.categories(), ["tasks"]);
        assert!(lite.get("task_create").is_some());
        for gone in [
            // The note tools would read `_system` and the other hidden folders.
            "vault_read",
            "vault_batch_read",
            "vault_list",
            "vault_outline",
            "vault_search",
            "vault_context",
            "bash",
            "harness_session_spawn",
            "host_send",
            "web_fetch",
            "web_search",
            "imagegen",
            "hq_ask",
            "session_message_send",
            "config_edit",
            "gws",
        ] {
            assert!(
                lite.get(gone).is_none(),
                "{gone} must not be registered in Lite"
            );
        }
        // The full profile still has them, so the assertion above is not an empty registry.
        assert!(full.get("harness_session_spawn").is_some() && full.get("web_fetch").is_some());
    }
}
