//! Session builder — centralizes `AgentSession` construction.
//!
//! Extracts the provider + tools + governance + context wiring that was previously
//! scattered across CLI commands and relay bots. All entry points
//! (CLI, relay, web API) should use `SessionBuilder` to create sessions.
//!
//! Context assembly uses the full 5-layer `ContextEngine` with token-budgeted
//! knapsack allocation and dynamic `MemoryQuerier` retrieval.

use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::info;

use hq_core::config::HqConfig;
use hq_core::types::{PermissionMode, PermissionPreset, SecurityProfile};
use hq_llm::provider::LlmProvider;

use crate::session::{AgentSession, SessionConfig};
use crate::tools::{AgentTool, MAX_BEHAVIORAL_NOTE_CHARS};

pub(crate) mod prompt;
mod provider;
mod tools;

#[cfg(test)]
use prompt::*;

/// The model provider a session built from `config` talks to, with no ledger attached, for
/// one-off checks such as `hq doctor`'s live model probe.
pub fn provider_for(config: &HqConfig) -> Result<Arc<dyn LlmProvider>> {
    Ok(provider::resolve_backends(config, None, None, provider::TurnKind::Live)?.provider)
}

/// Controls which tool tier is injected into a session.
///
/// `Weak` — only shortcut tools (Weak policy). For relay bots, local models,
///           free-budget sub-agents. Fewer tools = fewer reasoning steps.
/// `Standard` — all tools including shortcuts (Standard + Weak policies).
/// `Full` — every tool including destructive/complex ops (Full policy).
#[derive(Debug, Clone, Copy, Default)]
pub enum SessionProfile {
    Weak,
    #[default]
    Standard,
    Full,
}

impl SessionProfile {
    pub(crate) fn max_policy(&self) -> hq_tool_api::registry::ToolPolicy {
        match self {
            SessionProfile::Weak => hq_tool_api::registry::ToolPolicy::Weak,
            SessionProfile::Standard => hq_tool_api::registry::ToolPolicy::Standard,
            SessionProfile::Full => hq_tool_api::registry::ToolPolicy::Full,
        }
    }
}

// --- HqTool -> AgentTool adapter ------------------------------------------

/// Wraps an `hq_tools::HqTool` to implement `AgentTool`, bridging the
/// MCP tool interface with the agent session's tool interface.
pub(crate) struct HqToolAdapter {
    pub(crate) inner: Box<dyn hq_tools::HqTool>,
}

#[async_trait::async_trait]
impl AgentTool for HqToolAdapter {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn description(&self) -> &str {
        self.inner.description()
    }
    fn parameters(&self) -> serde_json::Value {
        self.inner.parameters()
    }
    fn category(&self) -> &str {
        self.inner.category()
    }
    fn is_read_only(&self) -> bool {
        self.inner.is_read_only()
    }
    fn is_destructive(&self) -> bool {
        // hq_tools::HqTool now has its own is_destructive() (default
        // !is_read_only(), the same proxy this adapter used to apply here
        // directly) — forward the tool's real answer instead of
        // re-deriving one, so a tool that overrides it (e.g. the crypto
        // tools' CryptoToolAdapter) is respected instead of guessed at.
        self.inner.is_destructive()
    }
    fn requires_live_user_turn(&self) -> bool {
        self.inner.requires_live_user_turn()
    }
    async fn validate(&self, args: &serde_json::Value) -> hq_core::types::ValidationResult {
        hq_tool_api::registry::check_before_asking(self.inner.as_ref(), args).await
    }
    async fn cannot_run_now(&self, args: &serde_json::Value) -> Option<String> {
        self.inner.cannot_run_now(args).await
    }
    async fn execute(
        &self,
        _id: &str,
        args: serde_json::Value,
    ) -> Result<hq_core::types::ToolResult> {
        let mut value =
            hq_tool_api::registry::validate_and_execute(self.inner.as_ref(), args).await?;
        // Only a tool on the picture list may hand over pictures (`hq_tool_api::pictures`).
        let pictures = hq_tool_api::pictures::take(self.inner.name(), &mut value);
        let text = match &value {
            serde_json::Value::String(s) => s.clone(),
            // Compact: the model reads this, and pretty printing adds about a quarter more tokens.
            other => serde_json::to_string(other).unwrap_or_default(),
        };
        let mut content = vec![hq_core::types::ToolResultContent {
            r#type: "text".into(),
            text,
        }];
        content.extend(
            pictures
                .iter()
                .map(|p| hq_core::types::ToolResultContent::image(p)),
        );
        Ok(hq_core::types::ToolResult {
            content,
            details: None,
            context_modifier: None,
        })
    }

    fn tool_policy(&self) -> hq_tool_api::registry::ToolPolicy {
        self.inner.tool_policy()
    }

    /// `HqTool::effective_hint` returns a `Cow`, which cannot satisfy this
    /// `-> &str` signature. Return the hand-written hint when there is one and
    /// let the caller derive from the description otherwise —
    /// `derive_search_hint` is idempotent, so applying it at format time to an
    /// already-short hint is a no-op.
    fn search_hint(&self) -> &str {
        self.inner
            .search_hint()
            .unwrap_or_else(|| self.inner.description())
    }

    fn timeout_ms(&self) -> Option<u64> {
        self.inner.timeout_ms()
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        self.inner.behavioral_prompt()
    }
}

/// Build a `DenialNotifier` that puts a hard tool denial in the owner's inbox. This is the one
/// place that turns a governance denial into something the owner sees; `governance` itself only
/// knows the callback type, so its unit tests never write to a database. One open item per tool:
/// an agent that keeps hitting the same wall says so once. Fire-and-forget: a write failure is
/// logged and swallowed, never allowed to affect the tool call it reports on.
pub fn inbox_denial_notifier(vault_path: PathBuf) -> crate::governance::DenialNotifier {
    Arc::new(move |tool_name: &str, reason: &str| {
        let vault_path = vault_path.clone();
        let item = hq_core::types::ValueItem::new(
            "governance",
            hq_core::types::ValueKind::Fyi,
            format!("HQ refused the tool '{tool_name}'"),
            format!("Tool '{tool_name}' was denied: {reason}"),
        )
        .with_dedup_key(format!("tool-denied-{tool_name}"));
        tokio::task::spawn_blocking(move || {
            if let Err(e) = hq_db::value_items::emit_at(&vault_path, &item) {
                tracing::warn!(error = %e, "failed to put a tool denial in the inbox");
            }
        });
    })
}

// ─── SessionBuilder ────────────────────────────────────────────

/// Builder for `AgentSession` that centralizes all wiring.
///
/// # Usage
///
/// ```ignore
/// let mut session = SessionBuilder::from_config(&config)
///     .system_prompt("You are a helpful agent.".into())
///     .build()
///     .await?;
/// let result = session.prompt("Hello").await?;
/// ```
pub struct SessionBuilder {
    config: HqConfig,
    system_prompt: Option<String>,
    /// Harness-specific instructions appended after the soul (not a replacement).
    /// Callers that built `soul + RELAY_INSTRUCTIONS` strings should switch to this.
    harness_instructions: Option<String>,
    extra_allowed_paths: Vec<PathBuf>,
    working_dir: Option<PathBuf>,
    provider_override: Option<Arc<dyn LlmProvider>>,
    session_config_override: Option<SessionConfig>,
    extra_tools: Vec<Box<dyn AgentTool>>,
    security_profile: SecurityProfile,
    /// Runtime permission mode. Independent of `security_profile` (which is
    /// the compile-time path/call-count floor); see `PermissionMode`.
    /// Defaults to `PermissionMode::Default`, matching the previous
    /// hardcoded `ToolGuardian::with_default_mode` behavior — set via
    /// `.permission_mode()` or the `.permission_preset()` convenience.
    permission_mode: PermissionMode,
    /// Where `PermissionMode::Default` asks the owner; set only for a chat the owner drives.
    owner_approval: Option<std::sync::Arc<crate::governance::OwnerApproval>>,
    /// For an automated turn nobody is in: where what needs the owner goes on a card instead of
    /// being refused (`governance::park_raiser`). Never set on a turn that has `owner_approval`.
    park_approval: Option<std::sync::Arc<crate::governance::OwnerApproval>>,
    /// Zero-knowledge pending secret request store, when the surface supports secret intake.
    secret_requests: Option<std::sync::Arc<hq_tools::secret_intake::SecretRequestStore>>,
    /// Optional notification hook when a secret request is created.
    on_secret_request: Option<crate::governance::SecretCreatedCallback>,
    /// If set, limits sub-agent spawning depth.
    subagent_depth: u32,
    /// Which interface this session serves.
    identity: Option<hq_core::identity::RequestIdentity>,
    /// Tool visibility profile for this session.
    /// Applied to the tool list in build() — wired in Task 9 (easy-action-tools plan).
    session_profile: SessionProfile,
    /// Tools whose name starts with one of these are left out of the session.
    tool_deny_prefixes: Vec<String>,
    /// Why the session counts as having read untrusted text before its first tool call.
    untrusted_input: Option<String>,
    /// Taint an earlier turn's reply left in the model's view; see [`Self::inherited_taint`].
    inherited_taint: Option<String>,
    seen_urls_thread: Option<String>,
    on_taint: Option<crate::governance::TaintSink>,
    on_read: Option<crate::governance::TaintSink>,
    /// Nobody is there to approve a call; see [`Self::unattended`].
    unattended: bool,
    /// The owner's answer to a parked request started this turn: it can ask, but nobody typed it.
    resumed_by_answer: bool,
    /// HQ wrote this turn's prompt; see [`Self::hq_prompted`].
    hq_prompted: bool,
    /// Tools of the calls the owner approved that a turn their answer started may list although
    /// the table withholds them (`resume_allows`).
    resume_allows: Vec<String>,
    /// Text the owner wrote themselves; see [`Self::owner_words`].
    owner_words: Vec<String>,
    /// Text that reached the chat from outside; see [`Self::seen_words`].
    seen_words: Vec<String>,
    /// A declared backend (or its model) the session's own turns run on, instead of the chain.
    pinned_model: Option<String>,
    /// Set once the session is pinned: its children then run on its provider, never on the
    /// chain's primary.
    pinned: bool,
    /// The one backend a pinned session talks to, for the owner's folder rules.
    pinned_backend: Option<String>,
    /// The owner's folder rules as this session's tools and pinned notes obey them.
    egress_gate: Option<Arc<hq_tools::egress_gate::Gate>>,
    /// Send full schemas only for the core tools and defer the rest behind `tool_search`. Nothing
    /// is removed: a deferred tool is listed by name and one search away.
    slim_tools: bool,
    /// Set by the surface for a turn that answers an outside question; see [`Self::provenance`].
    ask_turn: bool,
    /// Originating chat turn id (e.g. a `background_turns` row) copied into the
    /// `ChildExecContext` so non-blocking child completions can be routed back.
    child_parent_turn_id: Option<String>,
    /// Completion callback for non-blocking child plans. Surfaced by callers
    /// (relay native paths) that want async child results pushed to the chat.
    child_completion_sink: Option<crate::agents::CompletionSink>,
    /// Progress callback for the `report_progress` tool. Surfaced by callers
    /// (relay native paths) that want volunteered mid-turn notes pushed to the
    /// chat. `None` = the tool reports "not available" and never panics.
    child_progress_sink: Option<crate::native_hq::ProgressSink>,
    /// Internal repo event that triggered an automated turn (CI failure on an `hq/*` PR or
    /// `report_review` verdict on a tracked task), set by the runtime only.
    internal_repo_event: Option<crate::governance::InternalRepoEvent>,
}

impl SessionBuilder {
    /// Create a builder from an `HqConfig`.
    pub fn from_config(config: &HqConfig) -> Self {
        Self {
            config: config.clone(),
            system_prompt: None,
            harness_instructions: None,
            extra_allowed_paths: Vec::new(),
            working_dir: None,
            provider_override: None,
            session_config_override: None,
            extra_tools: Vec::new(),
            security_profile: SecurityProfile::Guarded,
            permission_mode: PermissionMode::Default,
            owner_approval: None,
            park_approval: None,
            secret_requests: None,
            on_secret_request: None,
            subagent_depth: 0,
            identity: None,
            session_profile: SessionProfile::Standard,
            tool_deny_prefixes: Vec::new(),
            untrusted_input: None,
            inherited_taint: None,
            seen_urls_thread: None,
            on_taint: None,
            on_read: None,
            unattended: false,
            resumed_by_answer: false,
            hq_prompted: false,
            resume_allows: Vec::new(),
            owner_words: Vec::new(),
            seen_words: Vec::new(),
            pinned_model: None,
            pinned: false,
            pinned_backend: None,
            egress_gate: None,
            slim_tools: false,
            ask_turn: false,
            child_parent_turn_id: None,
            child_completion_sink: None,
            child_progress_sink: None,
            internal_repo_event: None,
        }
    }

    /// Set the resolved request identity for this session.
    ///
    /// Enables cross-interface conversation continuity: the merged thread
    /// loader prefixes messages from other interfaces, and the soul gains a
    /// line stating which interface the current conversation is on.
    pub fn with_identity(mut self, identity: hq_core::identity::RequestIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    /// Wire async child-completion delivery for non-blocking `spawn_subagents`
    /// plans: the originating chat turn id plus the sink that receives one
    /// [`ChildCompletionEvent`](crate::agents::ChildCompletionEvent) per child.
    pub fn child_completion(
        mut self,
        parent_turn_id: Option<String>,
        sink: crate::agents::CompletionSink,
    ) -> Self {
        self.child_parent_turn_id = parent_turn_id;
        self.child_completion_sink = Some(sink);
        self
    }

    /// Record the turn id children spawned in this session report as their
    /// parent, with or without a completion sink. A follow-up turn relies on
    /// it so the children it spawns inherit the follow-up depth.
    pub fn child_turn(mut self, parent_turn_id: Option<String>) -> Self {
        if parent_turn_id.is_some() {
            self.child_parent_turn_id = parent_turn_id;
        }
        self
    }

    /// Wire volunteered mid-turn progress delivery: the sink the
    /// `report_progress` tool fires into. The turn id rides on
    /// `child_parent_turn_id` (set via [`SessionBuilder::child_completion`] or
    /// repeated here when no completion sink is needed).
    pub fn child_progress(
        mut self,
        parent_turn_id: Option<String>,
        sink: crate::native_hq::ProgressSink,
    ) -> Self {
        if parent_turn_id.is_some() {
            self.child_parent_turn_id = parent_turn_id;
        }
        self.child_progress_sink = Some(sink);
        self
    }

    /// Set the system prompt (overrides context-assembled prompt).
    pub fn system_prompt(mut self, prompt: String) -> Self {
        self.system_prompt = Some(prompt);
        self
    }

    /// Add extra paths the agent is allowed to access.
    pub fn allow_path(mut self, path: PathBuf) -> Self {
        self.extra_allowed_paths.push(path);
        self
    }

    /// Set the working directory for file operations.
    pub fn working_dir(mut self, dir: PathBuf) -> Self {
        self.working_dir = Some(dir);
        self
    }

    /// Override the LLM provider (instead of constructing from config).
    pub fn provider(mut self, provider: Arc<dyn LlmProvider>) -> Self {
        self.provider_override = Some(provider);
        self
    }

    /// Override the session config.
    pub fn session_config(mut self, config: SessionConfig) -> Self {
        self.session_config_override = Some(config);
        self
    }

    /// Register additional tools beyond the defaults.
    #[cfg(test)]
    pub fn add_tool(mut self, tool: Box<dyn AgentTool>) -> Self {
        self.extra_tools.push(tool);
        self
    }

    /// Offers every device tool (the calendar's four today) in this session. Only a chat turn that
    /// came from the owner's phone has a link to give; every other session never calls this.
    pub fn device_actions(
        mut self,
        link: std::sync::Arc<hq_tools::device_actions::DeviceLink>,
    ) -> Self {
        for spec in hq_tools::device_actions::offered() {
            self.extra_tools
                .push(Box::new(crate::device_tool::DeviceActionTool::new(
                    spec,
                    link.clone(),
                )));
        }
        self
    }

    /// Set the security profile for governance.
    pub fn security_profile(mut self, profile: SecurityProfile) -> Self {
        self.security_profile = profile;
        self
    }

    /// Whether this session may only look (`DontAsk`).
    pub(crate) fn only_reads(&self) -> bool {
        self.permission_mode == PermissionMode::DontAsk
    }

    /// Set the runtime permission mode for governance (independent of
    /// `security_profile`). See `PermissionMode`.
    pub fn permission_mode(mut self, mode: PermissionMode) -> Self {
        self.permission_mode = mode;
        self
    }

    /// Ask the owner through their inbox before a call that needs them (see
    /// `governance::needs_owner`), while the session is in `PermissionMode::Default`.
    pub fn owner_approval(
        mut self,
        approval: Option<std::sync::Arc<crate::governance::OwnerApproval>>,
    ) -> Self {
        self.owner_approval = approval;
        self
    }

    /// Lets an automated turn put a call that needs the owner on a card (a chat the owner can
    /// resume), where without it the call would only be refused. Set by the runtime only.
    pub fn park_approval(
        mut self,
        approval: Option<std::sync::Arc<crate::governance::OwnerApproval>>,
    ) -> Self {
        self.park_approval = approval;
        self
    }

    /// Attach the zero-knowledge secret request store for `secret_request`.
    pub fn secret_requests(
        mut self,
        store: Option<std::sync::Arc<hq_tools::secret_intake::SecretRequestStore>>,
        on_created: Option<crate::governance::SecretCreatedCallback>,
    ) -> Self {
        self.secret_requests = store;
        self.on_secret_request = on_created;
        self
    }

    /// Set both `security_profile` and `permission_mode` from a single named
    /// [`PermissionPreset`] — the CLI/chat-command-facing convenience so a
    /// caller picks one name instead of two raw flags.
    pub fn permission_preset(mut self, preset: PermissionPreset) -> Self {
        let (profile, mode) = preset.profile_and_mode();
        self.security_profile = profile;
        self.permission_mode = mode;
        self
    }

    /// Set the sub-agent depth (for nested agent spawning).
    pub fn subagent_depth(mut self, depth: u32) -> Self {
        self.subagent_depth = depth;
        self
    }

    /// Set harness-specific instructions that are appended after the soul.
    ///
    /// Unlike `system_prompt()` which replaces the entire system prompt,
    /// this appends context-specific instructions (relay rules, coding
    /// guidelines, etc.) after the soul. The soul is always loaded from
    /// `_system/SOUL.md` by the context engine.
    ///
    /// Callers that previously built their own `soul + RELAY_INSTRUCTIONS`
    /// string should switch to this method with only the instructions part.
    pub fn harness_instructions(mut self, instructions: String) -> Self {
        self.harness_instructions = Some(instructions);
        self
    }

    /// Set the session profile controlling which tool tier is visible.
    ///
    /// Use `Weak` for relay sessions and sub-agents running on local/free models.
    /// Leave out every tool whose name starts with one of `prefixes`, whatever
    /// the profile or policy would otherwise allow.
    pub fn deny_tool_prefixes(mut self, prefixes: Vec<String>) -> Self {
        self.tool_deny_prefixes = prefixes;
        self
    }

    /// Run the session's own turns on one declared backend, named by the backend or the model it
    /// serves, as a sub-agent's `model` override does. An unknown name fails the build.
    pub fn pinned_model(mut self, model: impl Into<String>) -> Self {
        self.pinned_model = Some(model.into());
        self
    }

    /// Start the session tainted, as if `source` had already returned untrusted text: for a turn
    /// whose prompt points at text an outsider may have written.
    pub fn untrusted_input(mut self, source: impl Into<String>) -> Self {
        self.untrusted_input = Some(source.into());
        self
    }

    /// Start the session tainted by a mark an earlier turn's reply left in the model's view
    /// (`fold::view_taint`, a reply stamped after a read). Unlike [`Self::untrusted_input`] this
    /// turn read nothing itself, so [`TaintTracker::is_fresh`] stays false until it does. Every
    /// rule that asks `is_tainted` treats the two alike.
    pub fn inherited_taint(mut self, source: impl Into<String>) -> Self {
        self.inherited_taint = Some(source.into());
        self
    }

    /// Carry the addresses earlier turns of one chat thread saw arrive from outside, and record
    /// the ones this turn sees. Taint itself is not carried: a turn starts tainted only from what
    /// its history puts in the model's view (`hq_agent::fold::view_taint`, passed in as
    /// [`Self::untrusted_input`]).
    pub fn thread_seen_urls(mut self, thread_id: impl Into<String>) -> Self {
        self.seen_urls_thread = Some(thread_id.into());
        self
    }

    /// Called once, with the source, when this session (or a sub-agent sharing its tracker) is
    /// first tainted, including a start from [`Self::untrusted_input`]. A chat surface uses it to
    /// stamp the reply this turn writes, so a later turn knows the reply may carry outside text.
    pub fn on_taint(mut self, hook: crate::governance::TaintSink) -> Self {
        self.on_taint = Some(hook);
        self
    }

    /// Called with the source each time this session (or a sub-agent sharing its tracker) takes in
    /// outside text itself, not for a mark [`Self::inherited_taint`] carried in
    /// ([`crate::governance::TaintTracker::on_read`]).
    pub fn on_read(mut self, hook: crate::governance::TaintSink) -> Self {
        self.on_read = Some(hook);
        self
    }

    /// Mark a turn nobody is there to approve (a watch firing, a turn the web driver or a
    /// follow-up started). Once it reads outside text, it runs nothing that needs the owner.
    pub fn unattended(mut self, unattended: bool) -> Self {
        self.unattended = unattended;
        self
    }

    /// Attach the internal repository event that triggered an automated turn (CI failure on an
    /// `hq/*` PR or `report_review` verdict on a tracked task). Set by the runtime only.
    pub fn internal_repo_event(mut self, event: crate::governance::InternalRepoEvent) -> Self {
        self.internal_repo_event = Some(event);
        self
    }

    /// Mark a turn the owner's answer to a parked request started. It has an owner to ask, so it
    /// is not [`Self::unattended`], but nobody typed it, so every rule that withholds something
    /// from a turn nobody typed applies (`TaintTracker::is_not_typed`, `Provenance::Automated`).
    pub fn resumed_by_answer(mut self, resumed: bool) -> Self {
        self.resumed_by_answer = resumed;
        self
    }

    /// Mark a turn whose prompt HQ wrote, so its task writes are held to the claim rules.
    pub fn hq_prompted(mut self, prompted: bool) -> Self {
        self.hq_prompted = prompted;
        self
    }

    /// The tools of the calls the owner approved, on a turn their answer started. Those tools are
    /// listed although `hq_core::self_management` withholds them from a turn nobody typed: the
    /// approved call is made again by this turn, and without the tool in its list the approval could
    /// never be spent. Set by the runtime from the parked rows, never from the model, and read only
    /// when [`Self::resumed_by_answer`] is set. Every call still goes through the gate, which runs
    /// only the arguments that were approved.
    pub fn resume_allows(mut self, tools: Vec<String>) -> Self {
        self.resume_allows = tools;
        self
    }

    /// Text the owner wrote themselves (their messages, a watch they created). Hosts named in
    /// it stay reachable from `web_fetch` after the session reads outside text.
    pub fn owner_words(mut self, words: impl IntoIterator<Item = String>) -> Self {
        self.owner_words.extend(words);
        self
    }

    /// Text in the model's view that arrived from outside: files the owner attached, what an
    /// earlier message quoted. Addresses in it count as seen, so `web_fetch` may open exactly
    /// those, but it names no host as the owner's.
    pub fn seen_words(mut self, words: impl IntoIterator<Item = String>) -> Self {
        self.seen_words.extend(words);
        self
    }

    pub fn session_profile(mut self, profile: SessionProfile) -> Self {
        self.session_profile = profile;
        self
    }

    /// This turn answers a question from outside the chat (`hq_ask`, the connector). Set by the
    /// runtime only; it takes self-management tools off the list.
    pub fn ask_turn(mut self, ask: bool) -> Self {
        self.ask_turn = ask;
        self
    }

    /// Who is behind this session, from what the runtime set: never from the model. It decides
    /// which self-management tools are listed (`hq_core::self_management`).
    pub(crate) fn provenance(&self) -> hq_core::self_management::Provenance {
        use hq_core::self_management::Provenance;
        if self.subagent_depth > 0 {
            Provenance::SubAgent
        } else if self.ask_turn {
            Provenance::Ask
        } else if self.unattended || self.resumed_by_answer {
            Provenance::Automated
        } else {
            Provenance::OwnerTyped
        }
    }

    /// Ship only the core tools' schemas and defer the others behind `tool_search`, as the phone
    /// edition always does. This cuts a request's size without taking a tool away, which a
    /// session profile does.
    pub fn slim_tools(mut self, slim: bool) -> Self {
        self.slim_tools = slim;
        self
    }

    /// Points the provider and the session's model at the backend that serves `model`. Without a
    /// `backends:` chain the legacy router resolves the name itself, so only the model is set.
    fn pin_to(&mut self, model: &str) -> Result<()> {
        let turn = provider::TurnKind::of(
            &self.session_config_override.clone().unwrap_or_default(),
            self.subagent_depth,
        );
        let registry = crate::backend::registry::BackendRegistry::for_turn(
            &self.config,
            turn != provider::TurnKind::Live,
        );
        self.pin_with(model, registry)
    }

    fn pin_with(
        &mut self,
        model: &str,
        registry: std::result::Result<
            crate::backend::registry::BackendRegistry,
            crate::backend::registry::BackendRegistryError,
        >,
    ) -> Result<()> {
        use crate::backend::registry::BackendRegistryError;
        let registry = match registry {
            Ok(registry) => registry,
            Err(BackendRegistryError::NotConfigured) => {
                self.session_config_override
                    .get_or_insert_with(|| provider::session_config_from_hq_config(&self.config))
                    .model = model.to_string();
                return Ok(());
            }
            Err(e) => anyhow::bail!("cannot run on '{model}': {e}"),
        };
        let Some((name, backend)) = registry.resolve_model(model) else {
            anyhow::bail!(
                "model '{model}' is not served by any configured backend. Available: {}",
                registry.model_listing()
            );
        };
        if !backend.capabilities().tools {
            anyhow::bail!("backend '{name}' cannot drive a tool loop");
        }
        let (Some(provider), Some(pinned)) = (backend.utility_provider(), backend.pinned_model())
        else {
            anyhow::bail!("backend '{name}' cannot serve a session of its own");
        };
        self.provider_override = Some(provider);
        self.pinned = true;
        self.pinned_backend = Some(name.to_string());
        self.session_config_override
            .get_or_insert_with(|| provider::session_config_from_hq_config(&self.config))
            .model = pinned;
        Ok(())
    }

    /// Build the `AgentSession`.
    pub async fn build(mut self) -> Result<AgentSession> {
        if let Some(model) = self.pinned_model.take() {
            self.pin_to(&model)?;
        }
        // Opened first so the outcome sink is attached before any LLM call.
        // A missing DB is non-fatal: the session runs without telemetry.
        let vault_path = self.config.vault_path.clone();
        let shared_db = hq_db::Database::open(&vault_path.join("_data/vault.db"))
            .ok()
            .map(Arc::new);
        let mut session_config =
            provider::resolve_session_config(&self.config, self.session_config_override.take())
                .await;
        let turn = provider::TurnKind::of(&session_config, self.subagent_depth);
        let backends = provider::resolve_backends(
            &self.config,
            self.provider_override.take(),
            shared_db.as_ref(),
            turn,
        )?;
        backends.warm();
        // Sub-agents report to a parent whose own review covers the work.
        if self.subagent_depth > 0 {
            session_config.background_review = false;
        }
        let allowed_paths = self.allowed_paths(&vault_path);
        // Minted before the tools so `load_skill` logs under the id the post-session skill review
        // later reads back.
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut tools = self.native_tools(&vault_path, shared_db.clone(), &session_id);
        // One taint flag for this session and every sub-agent it spawns.
        let taint = start_taint(
            self.on_taint.clone(),
            self.on_read.clone(),
            self.untrusted_input.as_deref(),
            self.inherited_taint.as_deref(),
        );
        if let Some(thread_id) = &self.seen_urls_thread {
            carry_seen_urls(&taint, shared_db.as_ref(), thread_id);
        }
        if self.unattended {
            taint.set_unattended();
        }
        if let Some(event) = self.internal_repo_event.take() {
            taint.set_internal_repo_event(event);
        }
        if self.resumed_by_answer {
            taint.set_resumed_by_answer();
        }
        if self.hq_prompted {
            taint.set_hq_prompted();
        }
        if self
            .identity
            .as_ref()
            .is_some_and(|i| i.is_session_driver_turn())
        {
            taint.set_driver_turn();
        }
        for words in &self.owner_words {
            taint.note_owner_words(words);
        }
        for words in &self.seen_words {
            taint.note_seen_text(words);
        }
        self.egress_gate = Some(Arc::new(hq_tools::egress_gate::Gate::new(
            self.config.egress.clone(),
            hq_core::config::model_audience(&self.config, self.pinned_backend.as_deref()),
            vault_path.clone(),
            shared_db.clone(),
        )));
        tools.extend(self.subagent_tools(
            &backends.provider,
            &vault_path,
            &allowed_paths,
            &session_config,
            shared_db.clone(),
            &taint,
            &session_id,
        ));
        tools.extend(std::mem::take(&mut self.extra_tools));
        let (governed_registry, preset) = self.govern_tools(
            tools,
            &vault_path,
            &allowed_paths,
            &session_config,
            taint.clone(),
            shared_db.clone(),
        );
        let tool_count = governed_registry.len();

        // Derived here, before the registry moves into `AgentSession::new`.
        // The post-governance `AgentTool` view is the only one that reflects
        // the profile filter, the preset filter, and governance denies — i.e.
        // the tools the model can actually call. Deriving from the `HqTool`
        // registry instead would advertise tools this session does not have.
        let tool_notes = {
            let block = governed_registry.behavioral_block(MAX_BEHAVIORAL_NOTE_CHARS);
            (!block.is_empty()).then_some(block)
        };
        // The person's own sessions hear what HQ can do on this install, so the model can offer
        // something when it fits. Built without reading usage: adoption data stays on the device.
        // Sub-agents and custom prompts do not get it.
        let capability_block = (self.subagent_depth == 0
            && self.system_prompt.is_none()
            && session_config.agent_name == hq_db::adoption::OWNER_AGENT)
            .then(|| {
                let names: std::collections::HashSet<&str> = governed_registry.names().collect();
                prompt::capability_block(&self.config, &names)
            })
            .flatten();
        // A read-only session cannot write a plan, so it is not told to.
        let plans_in_hq = self.permission_mode != PermissionMode::DontAsk
            && prompt::plans_in_hq(&governed_registry.names().collect(), self.subagent_depth);
        let plan_notes = plans_in_hq
            && self.system_prompt.is_none()
            && session_config.agent_name == hq_db::adoption::OWNER_AGENT;
        let sent = governed_registry.active_definitions();
        let reads_code = prompt::reads_code(sent.iter().map(|d| d.name.as_str()));
        let draws = governed_registry.names().any(|n| n == "canvas");
        let weak_catalog = matches!(self.session_profile, SessionProfile::Weak)
            .then(|| governed_registry.catalog_block_by_category())
            .filter(|b| !b.is_empty());

        info!(
            tools = tool_count,
            model = %session_config.model,
            "SessionBuilder: built session"
        );

        let mut session = AgentSession::new(
            backends.provider.clone(),
            governed_registry,
            session_config.clone(),
        );
        session.session_id = session_id;
        session.set_taint(taint);
        if let Some(computers) = self.second_route_computers(&shared_db) {
            session.set_second_route(computers);
        }
        session.set_egress_gate(self.egress_gate.clone());

        // Explicit root backend: when the versioned `backends` chain is
        // configured (see `provider::resolve_backends`) *and no `.provider(...)` override was
        // given*, drive turns through the ProviderChain (primary + ordered
        // fallbacks). An explicit provider override takes precedence: turns run
        // through the single `ApiBackend` adapter `AgentSession::new` created over
        // that provider (which also serves utility calls), matching the
        // documented contract that `.provider(...)` overrides turn execution.
        // Otherwise the legacy provider is adapted into a deterministic
        // single-backend chain by `AgentSession::new`, so behavior is unchanged
        // for existing configs. Selection is explicit and fixed for the session.
        if !backends.has_override
            && let Some(chain) = backends.chain
        {
            session.set_backend(chain);
        }

        if let Some(ref db) = shared_db {
            session.set_telemetry_db(db.clone());
        }
        session.set_vault_path(vault_path.clone());
        session.set_drop_tool_output(self.config.context_fold.drop_tool_output);
        session.set_read_script(self.config.agent.read_script);
        session.set_stable_tools(self.config.context_fold.stable_tools);
        session.set_plan_notes(plan_notes);
        session.set_show_notes(
            draws
                && self.is_owner_chat()
                && self.permission_mode != PermissionMode::DontAsk
                && self.system_prompt.is_none()
                && session_config.agent_name == hq_db::adoption::OWNER_AGENT,
        );

        self.apply_system_prompt(
            &mut session,
            prompt::PromptInputs {
                vault_path: &vault_path,
                shared_db,
                preset,
                tool_notes: tool_notes.as_deref(),
                weak_catalog: weak_catalog.as_deref(),
                capability_block,
                plans_in_hq,
                reads_code,
                draws,
                context_window: session_config.context_window,
                identity: hq_core::config::runtime_identity_block(&self.config),
            },
        )
        .await;
        // What this chat still waits on the owner for, so a card that is no longer needed is closed.
        if let Some(note) = self
            .owner_approval
            .as_ref()
            .and_then(|a| a.open_cards_note())
        {
            session.append_turn_context(note);
        }

        Ok(session)
    }
}

#[cfg(test)]
impl SessionBuilder {
    /// Test-only accessors: no production code needs to read these back off
    /// the builder (they only matter once threaded into `ToolGuardian` at
    /// `build()` time), so keep the getters test-scoped rather than adding
    /// public API surface.
    fn test_security_profile(&self) -> &SecurityProfile {
        &self.security_profile
    }

    fn test_permission_mode(&self) -> &PermissionMode {
        &self.permission_mode
    }
}

#[cfg(test)]
mod cache_prefix_tests;
#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod routing_asks;
#[cfg(all(test, feature = "suite"))]
mod scenarios;
#[cfg(test)]
mod tests;

/// The session's tracker: the hook first, so a turn that starts tainted reports it too, then the
/// starting mark.
fn start_taint(
    on_taint: Option<crate::governance::TaintSink>,
    on_read: Option<crate::governance::TaintSink>,
    untrusted_input: Option<&str>,
    inherited: Option<&str>,
) -> crate::governance::TaintTracker {
    let taint = crate::governance::TaintTracker::new();
    if let Some(hook) = on_taint {
        taint.on_first_mark(Box::new(move |source| hook(source)));
    }
    if let Some(hook) = on_read {
        taint.on_read(Box::new(move |source| hook(source)));
    }
    if let Some(source) = untrusted_input {
        taint.mark(source);
    } else if let Some(source) = inherited {
        taint.mark_inherited(source);
    }
    taint
}

/// Starts `taint` with the addresses earlier turns of the thread saw, and records new ones.
fn carry_seen_urls(
    taint: &crate::governance::TaintTracker,
    db: Option<&Arc<hq_db::Database>>,
    thread_id: &str,
) {
    let Some(db) = db else { return };
    match db.with_conn(|conn| hq_db::thread_seen_urls::load(conn, thread_id)) {
        Ok(urls) => taint.load_seen(urls),
        Err(e) => {
            tracing::warn!(%e, "seen addresses unreadable; fetches that need one will be refused")
        }
    }
    let (seen_db, seen_thread) = (db.clone(), thread_id.to_string());
    taint.on_new_urls(Box::new(move |urls| {
        if let Err(e) =
            seen_db.with_conn(|conn| hq_db::thread_seen_urls::add(conn, &seen_thread, urls))
        {
            tracing::warn!(%e, "could not record the addresses this chat saw");
        }
    }));
}
