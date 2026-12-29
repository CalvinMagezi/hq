//! Tool registration, profile and preset filtering, and governance for
//! `SessionBuilder::build`.

use hq_tool_api::traits::{self, Trait};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::provider;
use hq_llm::provider::LlmProvider;
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices};

use super::{HqToolAdapter, SessionBuilder, SessionProfile, inbox_denial_notifier};
use crate::governance::{GovernedRegistry, ToolGuardian};
use crate::session::SessionConfig;
use crate::tools::AgentTool;

/// What an explorer child looks things up with besides files. Every one only reads.
const LOOKUP_TOOLS: [&str; 6] = [
    "find",
    "vault_read",
    "vault_list",
    "task_get",
    "task_list",
    "github_read",
];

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
        let mut tools = self.coding_tools(vault_path, &file_state, shared_db.as_ref());
        let services = ToolServices::chat(
            vault_path,
            shared_db,
            &self.config,
            ChatTurn {
                identity: self.identity.clone(),
                provenance: self.provenance(),
                allowed: if self.resumed_by_answer {
                    self.resume_allows.clone()
                } else {
                    Vec::new()
                },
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

        tools
    }

    /// HQ's own reading tools for an explorer child ([`LOOKUP_TOOLS`]), built when one starts.
    pub(super) fn lookup_tools(
        &self,
        vault_path: &Path,
        shared_db: Option<Arc<hq_db::Database>>,
        session_id: &str,
    ) -> crate::agents::LookupTools {
        let config = self.config.clone();
        let identity = self.identity.clone();
        let vault_path = vault_path.to_path_buf();
        let session_id = session_id.to_string();
        Arc::new(move || {
            let turn = ChatTurn {
                identity: identity.clone(),
                provenance: hq_core::self_management::Provenance::SubAgent,
                allowed: Vec::new(),
            };
            let services = ToolServices::chat(
                &vault_path,
                shared_db.clone(),
                &config,
                turn,
                &session_id,
                FileState {
                    cache: Default::default(),
                    history: Default::default(),
                },
            );
            hq_tool_catalogue::build_tools(&services)
                .into_iter()
                .filter(|tool| LOOKUP_TOOLS.contains(&tool.name()))
                .filter(|tool| !config.profile.drops_tool_category(tool.category()))
                .map(|inner| Box::new(HqToolAdapter { inner }) as Box<dyn AgentTool>)
                .collect()
        })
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
    fn coding_tools(
        &self,
        vault_path: &Path,
        state: &FileState,
        db: Option<&Arc<hq_db::Database>>,
    ) -> Vec<Box<dyn AgentTool>> {
        let state_cache = state.cache.clone();
        let history = state.history.clone();

        // Deliberately narrower than hq-mcp's create_default_registry() (the
        // full catalog for external MCP harnesses): this is curated for what
        // native sessions need. Invariant: a tool named in a daemon task's
        // prompt must be registered here too, or the call silently no-ops
        // (see the trello/clickup/remote_mcp/convert/git comments below).
        let mut tools: Vec<Box<dyn AgentTool>> = Vec::new();
        // Not on a device that has no sandbox to run it in (`BashTool::if_usable`).
        if let Some(bash) = crate::coding::BashTool::if_usable(self.bash_settings(vault_path)) {
            tools.push(Box::new(bash));
        }
        tools.extend::<Vec<Box<dyn AgentTool>>>(vec![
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
            Box::new(crate::web::WebFetchTool::new(vault_path, db)),
        ]);
        tools
    }

    /// Delegation tools, unless this session is already at max sub-agent depth.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn subagent_tools(
        &self,
        provider: &Arc<dyn LlmProvider>,
        vault_path: &Path,
        allowed_paths: &[PathBuf],
        session_config: &SessionConfig,
        shared_db: Option<Arc<hq_db::Database>>,
        taint: &crate::governance::TaintTracker,
        session_id: &str,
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
            let unattended = provider::TurnKind::of(session_config, self.subagent_depth)
                != provider::TurnKind::Live;
            let service_registry = (!self.pinned)
                .then(|| crate::backend::BackendRegistry::for_turn(&self.config, unattended).ok())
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
                .with_taint(taint.clone())
                .with_egress_gate(self.egress_gate.clone())
                .with_web_search(crate::agents::WebSearchSettings {
                    searxng_url: self.config.searxng_url.clone(),
                    brave_api_key: self.config.brave_api_key.clone(),
                    native: self.config.web_search_native,
                })
                .with_lookup_tools(self.lookup_tools(
                    vault_path,
                    shared_db.clone(),
                    session_id,
                )),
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
            tools.push(Box::new(crate::governance::RunStepsTool));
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
        guardian.set_park_raiser(self.park_approval.clone());
        guardian.set_note_provenance(note_provenance);
        guardian.set_allowed_repos(Some(self.config.github_write.repos.clone()));
        if let Some(thread) = self.identity.as_ref().and_then(|i| i.web_thread()) {
            guardian.set_job_scope(Some(format!("web:{thread}")));
        }
        let mut tools = tools;
        if let Some(approval) = &self.owner_approval {
            crate::governance::add_sign_in_wait(&mut tools, approval, &taint);
        }
        guardian.set_taint(taint);
        guardian.set_egress_gate(self.egress_gate.clone());

        // Apply session profile: drop tools whose policy exceeds the profile tier.
        // This ensures Weak sessions see only shortcut tools, Standard sessions see
        // Standard + Weak, and Full sessions see everything.
        let profile_policy = self.session_profile.max_policy();
        let tools = tools
            .into_iter()
            .filter(|t| {
                t.tool_policy() <= profile_policy || traits::has(t.name(), Trait::CapabilityFloor)
            })
            // A model that can call `find`, `vault_note` and `vault_log` by name has no use
            // for the alias that forwards to them, and its schema and note ride in every request.
            .filter(|t| {
                matches!(self.session_profile, SessionProfile::Weak)
                    || !traits::has(t.name(), Trait::WeakOnly)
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
            .filter(|t| {
                !hq_core::self_management::is_withheld(t.name(), provenance)
                    || (self.resumed_by_answer && self.resume_allows.iter().any(|a| a == t.name()))
            })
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
            governed_registry.keep_eager_only(
                traits::names(Trait::EagerPhone)
                    .iter()
                    .map(|n| n.to_string()),
            );
        } else if self.slim_tools {
            // Off the phone the file and shell tools stay in full: a message the keyword rule
            // called vault-shaped may still need them, and they are five small schemas.
            governed_registry.keep_eager_only(
                traits::names(Trait::EagerPhone)
                    .iter()
                    .chain(traits::names(Trait::CapabilityFloor))
                    .map(|n| n.to_string()),
            );
        }
        (governed_registry, preset)
    }
}
