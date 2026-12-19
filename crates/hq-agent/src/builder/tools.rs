//! Tool registration, profile and preset filtering, and governance for
//! `SessionBuilder::build`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hq_llm::provider::LlmProvider;
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices};

use super::{
    CAPABILITY_FLOOR, HqToolAdapter, SessionBuilder, SessionProfile, inbox_denial_notifier,
};
use crate::governance::{GovernedRegistry, ToolGuardian};
use crate::session::SessionConfig;
use crate::tools::AgentTool;

impl SessionBuilder {
    /// Paths the session's file tools may touch.
    pub(super) fn allowed_paths(&self, vault_path: &Path) -> Vec<PathBuf> {
        let mut allowed_paths = Vec::new();

        // Vault path is always allowed (already captured above for DB open).
        allowed_paths.push(vault_path.to_path_buf());

        // Working directory (if set)
        if let Some(ref wd) = self.working_dir {
            allowed_paths.push(wd.clone());
        }

        // Extra allowed paths
        allowed_paths.extend(self.extra_allowed_paths.iter().cloned());

        // System temp dir: scratch space bash can already reach unrestricted.
        allowed_paths.extend(crate::governance::system_temp_paths());
        allowed_paths
    }

    /// The native tool set: the shell, file and search tools that only the chat has, then every
    /// tool the one catalogue (`hq_tool_catalogue`) carries for the chat surface.
    pub(super) fn native_tools(
        &self,
        vault_path: &Path,
        shared_db: Option<Arc<hq_db::Database>>,
        session_id: &str,
    ) -> Vec<Box<dyn AgentTool>> {
        // One cache for the native read, write and edit tools and for `file_edit_batch`, so a
        // batch edit sees what they read and a rollback undoes what they wrote.
        let file_state = FileState {
            cache: hq_tools_coding::file_edit::FileStateCache::default(),
            history: hq_tools_coding::file_edit::FileHistory::default(),
        };
        let mut tools = self.coding_tools(vault_path, &file_state);
        let services = ToolServices::chat(
            vault_path,
            shared_db,
            &self.config,
            ChatTurn {
                identity: self.identity.clone(),
                provenance: self.provenance(),
            },
            session_id,
            file_state,
        );
        // The edition decides which categories exist at all (a phone has no `git`), the same way
        // the MCP registry does, so a chat turn never advertises a tool that cannot work.
        let profile = self.config.profile;
        for tool in hq_tool_catalogue::build_tools(&services) {
            if profile.drops_tool_category(tool.category()) {
                continue;
            }
            tools.push(Box::new(HqToolAdapter { inner: tool }));
        }

        // LSP tools (deferred, read-only)
        let lsp_manager = crate::lsp_tools::shared_lsp_manager();
        crate::lsp_tools::register_lsp_tools(&mut tools, lsp_manager);

        tools
    }

    /// `governance.bash` resolved against this session's writable roots.
    pub(super) fn bash_settings(&self, vault_path: &Path) -> crate::bash_sandbox::BashSettings {
        crate::bash_sandbox::BashSettings::from_config(
            &self.config.governance.bash,
            self.allowed_paths(vault_path),
        )
        .with_vault(vault_path)
    }

    /// The shell, file, search and web tools, sharing the session's file-state cache.
    fn coding_tools(&self, vault_path: &Path, state: &FileState) -> Vec<Box<dyn AgentTool>> {
        let state_cache = state.cache.clone();
        let history = state.history.clone();

        // Deliberately narrower than hq-mcp's create_default_registry() (the
        // full catalog for external MCP harnesses): this is curated for what
        // native sessions need. Invariant: a tool named in a daemon task's
        // prompt must be registered here too, or the call silently no-ops
        // (see the trello/clickup/remote_mcp/convert/git comments below).
        vec![
            Box::new(crate::coding::BashTool::new(self.bash_settings(vault_path))),
            Box::new(crate::coding::ReadTool::new(state_cache.clone())),
            Box::new(crate::coding::WriteTool::new(
                state_cache.clone(),
                history.clone(),
            )),
            Box::new(crate::coding::EditTool::new(
                state_cache.clone(),
                history.clone(),
            )),
            Box::new(crate::coding::RollbackTool::new(state_cache, history)),
            Box::new(crate::coding::FindTool),
            Box::new(crate::coding::GrepTool),
            Box::new(crate::coding::LsTool),
            Box::new(crate::web::WebSearchTool::new(
                self.config.searxng_url.clone(),
                self.config.brave_api_key.clone(),
                self.config.web_search_native,
            )),
            Box::new(crate::web::WebFetchTool),
        ]
    }

    /// Delegation tools, unless this session is already at max sub-agent depth.
    pub(super) fn subagent_tools(
        &self,
        provider: &Arc<dyn LlmProvider>,
        vault_path: &Path,
        allowed_paths: &[PathBuf],
        session_config: &SessionConfig,
        shared_db: Option<Arc<hq_db::Database>>,
        taint: &crate::governance::TaintTracker,
    ) -> Vec<Box<dyn AgentTool>> {
        let mut tools: Vec<Box<dyn AgentTool>> = Vec::new();
        // Sub-agent tools (if not at max depth)
        let max_depth = self.config.collaboration.max_subagent_depth;
        let timeout_secs = self.config.collaboration.subagent_timeout_secs;
        if self.subagent_depth < max_depth {
            // `spawn_subagents` (the unified AgentService surface) is the single
            // delegation tool registered on the standard build path — it
            // replaces registering the legacy `spawn_subagent` + `coordinate`
            // pair so the model sees exactly one delegation surface. The
            // escalation catalog below now routes through the *same*
            // `AgentService` instance, so every delegation path shares one
            // governed runtime.

            // The unified child-execution runtime, backed by the configured
            // external backends (when any) for backend-selection policy.
            // A pinned session's children stay on its backend instead of the chain's primary.
            let service_registry = (!self.pinned)
                .then(|| crate::backend::BackendRegistry::from_config(&self.config).ok())
                .flatten()
                .map(Arc::new);
            let agent_service = Arc::new(
                crate::agents::AgentService::new(
                    provider.clone(),
                    vault_path.to_path_buf(),
                    allowed_paths.to_vec(),
                    session_config.clone(),
                    self.security_profile.clone(),
                    self.subagent_depth,
                    max_depth,
                    std::time::Duration::from_secs(timeout_secs),
                )
                .with_backend_registry(service_registry)
                .with_db(shared_db.clone())
                .with_bash_settings(self.bash_settings(vault_path))
                .with_permission_mode(self.permission_mode.clone())
                .with_owner_approval(self.owner_approval.clone())
                .with_taint(taint.clone()),
            );

            let child_ctx = crate::agents::ChildExecContext {
                parent_turn_id: self.child_parent_turn_id.clone(),
                completion_sink: self.child_completion_sink.clone(),
                progress_sink: self.child_progress_sink.clone(),
                origin: self
                    .identity
                    .as_ref()
                    .and_then(hq_tool_catalogue::run_origin),
                auto_followup: self.config.collaboration.supervision_followup,
                ..Default::default()
            };
            tools.push(Box::new(
                crate::agents::SpawnSubagentsTool::new(agent_service.clone())
                    .with_context(child_ctx.clone()),
            ));
            tools.push(Box::new(
                crate::agents::ReportProgressTool::new().with_context(child_ctx.clone()),
            ));
        }
        // Only a session the owner drives from a chat has an approval store, so only it can ask.
        if let Some(approval) = &self.owner_approval {
            tools.push(Box::new(crate::governance::AskOwnerTool::new(
                approval.clone(),
                taint.clone(),
            )));
            // The old yes/no name, kept for a release as an alias of `ask_owner`.
            tools.push(Box::new(crate::governance::OwnerAskTool::new(
                approval.clone(),
                taint.clone(),
            )));
            if let Some(secret_store) = &self.secret_requests {
                tools.push(Box::new(crate::governance::SecretRequestTool::new(
                    secret_store.clone(),
                    approval.clone(),
                    taint.clone(),
                    self.on_secret_request.clone(),
                )));
            }
        }
        tools
    }

    /// Session-profile filter, per-model or named-agent preset, then
    /// governance. Returns the registry and the preset the prompt describes.
    pub(super) fn govern_tools(
        &self,
        tools: Vec<Box<dyn AgentTool>>,
        vault_path: &Path,
        allowed_paths: &[PathBuf],
        session_config: &SessionConfig,
        taint: crate::governance::TaintTracker,
        note_provenance: Option<Arc<hq_db::Database>>,
    ) -> (GovernedRegistry, crate::tool_policy::Preset) {
        let mut guardian = ToolGuardian::new(
            allowed_paths.to_vec(),
            self.security_profile.clone(),
            self.permission_mode.clone(),
        );
        guardian.set_denial_notifier(inbox_denial_notifier(vault_path.to_path_buf()));
        guardian.protect_vault(vault_path);
        guardian.set_owner_approval(self.owner_approval.clone());
        guardian.set_note_provenance(note_provenance);
        guardian.set_allowed_repos(Some(self.config.github_write.repos.clone()));
        if let Some(thread) = self.identity.as_ref().and_then(|i| i.web_thread()) {
            guardian.set_job_scope(Some(format!("web:{thread}")));
        }
        guardian.set_taint(taint);

        // Apply session profile: drop tools whose policy exceeds the profile tier.
        // This ensures Weak sessions see only shortcut tools, Standard sessions see
        // Standard + Weak, and Full sessions see everything.
        let profile_policy = self.session_profile.max_policy();
        let tools = tools
            .into_iter()
            .filter(|t| t.tool_policy() <= profile_policy || CAPABILITY_FLOOR.contains(&t.name()))
            // A model that can call `vault_find`, `vault_note` and `vault_log` by name has no use
            // for the alias that forwards to them, and its schema and note ride in every request.
            .filter(|t| {
                matches!(self.session_profile, SessionProfile::Weak)
                    || !WEAK_ONLY_TOOLS.contains(&t.name())
            })
            .collect::<Vec<_>>();
        let tools = tools
            .into_iter()
            .filter(|t| {
                !self
                    .tool_deny_prefixes
                    .iter()
                    .any(|p| t.name().starts_with(p.as_str()))
            })
            .collect::<Vec<_>>();
        // Whatever the table says this kind of turn does not have, wherever the tool came from.
        let provenance = self.provenance();
        let tools = tools
            .into_iter()
            .filter(|t| !hq_core::self_management::is_withheld(t.name(), provenance))
            .collect::<Vec<_>>();
        let slim = self.config.sends_slim_prompt();
        if tools.is_empty() {
            tracing::warn!(
                profile = ?self.session_profile,
                "session profile filter left 0 tools — shortcuts not registered yet?"
            );
        }

        // Apply per-model tool policy before governance wraps everything.
        // Named agents (depth == 0, not the root "hq" session) get their own
        // capability profile if one is registered, otherwise fall back to the
        // model-based preset.
        let preset = {
            let agent_name = &session_config.agent_name;
            if agent_name != "hq" && self.subagent_depth == 0 {
                let profile = crate::tool_policy::load_vault_profile(vault_path, agent_name);
                if let Some(p) = profile {
                    crate::tool_policy::Preset::Named(p)
                } else {
                    crate::tool_policy::Preset::for_model(
                        &session_config.model,
                        self.subagent_depth,
                    )
                }
            } else {
                crate::tool_policy::Preset::for_model(&session_config.model, self.subagent_depth)
            }
        };
        let tools = crate::tool_policy::filter(tools, preset.clone());

        let mut governed_registry = guardian.build_registry(
            tools,
            crate::governance::LiveUserTurn::from_session_config(session_config),
        );
        if slim {
            governed_registry.keep_eager_only(MOBILE_EAGER_TOOLS.iter().map(|n| n.to_string()));
        } else if self.slim_tools {
            // Off the phone the file and shell tools stay in full: a message the keyword rule
            // called vault-shaped may still need them, and they are five small schemas.
            governed_registry.keep_eager_only(
                MOBILE_EAGER_TOOLS
                    .iter()
                    .chain(super::CAPABILITY_FLOOR)
                    .map(|n| n.to_string()),
            );
        }
        (governed_registry, preset)
    }
}

/// Tools only a weak session gets: they point a small model at tools a standard one calls by name.
const WEAK_ONLY_TOOLS: &[&str] = &["hq"];

/// On a phone, the tools whose schemas go out with every turn: the daily work of reading and
/// writing notes, tasks, the web and running sessions. Every other tool is listed by name and
/// loaded with `tool_search` when needed, which keeps the fixed prompt small for a phone's
/// connection and, later, for a model on the phone itself.
const MOBILE_EAGER_TOOLS: &[&str] = &[
    "vault_search",
    "vault_read",
    "vault_write_note",
    "vault_append_note",
    "vault_patch_section",
    "vault_list",
    "vault_find",
    "task_list",
    "task_get",
    "task_create",
    "task_update",
    "task_comment_add",
    "task_next",
    "web_search",
    "web_fetch",
    "harness_session_list",
    "harness_session_status",
    "harness_session_send",
    "harness_session_logs",
    "load_skill",
    "notify_owner",
    "remind_create",
    "remind_list",
    "report_progress",
    "background_turn_status",
    // Every fold block names history_restore, so the model calls it without a search first.
    "session_search",
    "history_restore",
    // Only a weak session has it (`WEAK_ONLY_TOOLS`); kept here so that one stays eager.
    "hq",
];
