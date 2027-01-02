//! Agent session — drives the prompt-tool-call loop.
//!
//! Manages a conversation with an LLM, dispatching tool calls and handling
//! compaction when the context window fills up.

mod catalog;
mod compaction_memo;
pub mod context;
mod credits;
mod drop_output;
mod loaded_tools;
pub mod r#loop;
mod meter;
mod read_script;
mod repeats;
mod routes;
pub mod routing;
mod run_steps;
pub(crate) mod second_route;
mod skills;
mod steered_reply;
mod stream;
mod timing;
mod tool_pictures;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use hq_core::types::{ChatMessage, EnvelopeKind, EventSource, MessageRole, SessionEventEnvelope};
use hq_llm::provider::LlmProvider;

use crate::backend::{ApiBackend, SessionBackend};
use crate::governance::GovernedRegistry;

pub use context::estimate_token_count;

/// Configuration for an agent session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub model: String,
    pub context_window: usize,
    pub compaction_threshold: f64,
    pub max_retries: u32,
    pub retry_base_delay: Duration,
    pub preemptive_threshold: f64,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub fallback_model: Option<String>,
    pub self_healing: SelfHealingConfig,
    pub max_budget_usd: Option<f64>,
    /// Runaway guard: stop when input plus output tokens over every model call reach this. A
    /// loop guard for unattended runs, not a budget. `None` = no guard.
    pub max_total_tokens: Option<u64>,
    /// Wall-clock limit in seconds. None = unlimited. Default = 5 hours.
    pub max_duration_secs: Option<u64>,
    pub agent_name: String,
    /// Whether to run the post-session background review hook.
    pub background_review: bool,
    /// Whether a live user turn (chat, a just-received relay/Telegram/Discord
    /// message, CLI) is directly driving this session, as opposed to an
    /// autonomous/unattended trigger (daemon periodic task, mission engine
    /// step executor, or any future background job). Defaults to `false` —
    /// fail-safe: a session that doesn't explicitly claim liveness is
    /// treated as unattended. `ToolGuardian::build_registry` reads this
    /// (via `LiveUserTurn::from_session_config`) to hard-exclude any tool
    /// whose `requires_live_user_turn()` is `true`; `AgentSession::execute_tool`
    /// re-checks it as a backstop.
    pub is_live_user_turn: bool,
    /// HQ started this chat turn itself; only the spend ledger reads it.
    pub hq_started: bool,
    /// Which surface started this session, stored on each tool_usage row.
    pub tool_origin: &'static str,
    /// Emit `StepCredits` after each step served by Copilot (web chat only, since it costs one HTTP call per step).
    pub copilot_step_credits: bool,
    /// Append a short `[meter]` line after each tool step when the loop will call the model again.
    pub context_meter: bool,
}

/// Configuration for self-healing execution (AutoResearchClaw-inspired).
///
/// When enabled, failed or low-quality job outputs trigger a diagnosis step
/// followed by a repair attempt, up to `max_attempts` times.
#[derive(Debug, Clone)]
pub struct SelfHealingConfig {
    pub enabled: bool,
    pub max_attempts: u32,
    pub error_markers: Vec<String>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            model: "relay".to_string(),
            context_window: 200_000,
            compaction_threshold: 0.75,
            preemptive_threshold: 0.50,
            max_retries: 6,
            retry_base_delay: Duration::from_secs(2),
            temperature: None,
            max_tokens: None,
            fallback_model: None,
            self_healing: SelfHealingConfig::default(),
            max_budget_usd: None,
            max_total_tokens: None,
            max_duration_secs: Some(18_000),
            agent_name: "hq".to_string(),
            background_review: true,
            is_live_user_turn: false,
            hq_started: false,
            tool_origin: hq_db::tool_usage::ORIGIN_NATIVE_CHAT,
            copilot_step_credits: false,
            context_meter: true,
        }
    }
}

impl Default for SelfHealingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_attempts: 3,
            error_markers: vec![
                "Error:".to_string(),
                "FAILED".to_string(),
                "panic".to_string(),
                "stack overflow".to_string(),
                "out of memory".to_string(),
            ],
        }
    }
}

/// A pre-computed summary ready for instant compaction.
pub(super) struct PrecomputedSummary {
    pub text: String,
    /// The summary covers `messages[start..covers_up_to]`.
    pub start: usize,
    pub covers_up_to: usize,
    /// `compaction_generation` when the snapshot was taken. A compaction since then moved the
    /// messages, so the indices no longer name the same range and the summary is discarded.
    pub generation: u64,
}

/// Helper for accumulating streaming tool call deltas.
#[derive(Default)]
pub(super) struct ToolCallBuilder {
    pub id: String,
    pub name: String,
    pub arguments: String,
    /// A `ToolPreparing` event went out for this call.
    pub announced: bool,
}

/// Accumulated stats for a session.
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct SessionStats {
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_tokens: u64,
    /// Tokens served from the provider's prompt cache (cheaper than fresh input).
    pub total_cache_read_tokens: u64,
    /// Tokens written into the prompt cache this session.
    pub total_cache_write_tokens: u64,
    /// Fraction of input tokens served from cache (0.0 to 1.0).
    pub cache_hit_ratio: f64,
    pub total_cost: f64,
    pub tool_call_count: u32,
    pub message_count: u32,
}

/// One completed prompt, as memory extraction sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostTurn {
    /// The user message and the final reply, as `(role, content)` pairs.
    pub exchange: Vec<(String, String)>,
    /// Text from outside was in the model's view. The reply may repeat it, so only what the owner
    /// typed may be learned from this turn.
    pub tainted: bool,
}

/// Called once per completed prompt. Used for memory extraction.
pub type PostTurnCallback = Arc<dyn Fn(PostTurn) + Send + Sync>;

/// Brings up what HQ remembers that fits one message. Called once per prompt, before the message
/// is sent, and must be cheap and never fail: it answers `None` when nothing fits, when it ran
/// out of time, or when anything went wrong.
#[async_trait::async_trait]
pub trait TurnRecall: Send + Sync {
    /// The note to show the model for `message`. `prior_message` is the owner's previous message,
    /// for a short follow-up that cannot stand alone. `in_view` is the turn notes the model can
    /// still read, so nothing they already say is said again. The text is reference material
    /// about the owner, never an instruction.
    async fn recall(
        &self,
        message: &str,
        prior_message: Option<&str>,
        in_view: &[&str],
    ) -> Option<String>;

    /// The memory numbers shown by the last call to [`recall`](Self::recall), for the surface to
    /// say "remembered N notes". Empty when nothing was shown.
    fn last_shown(&self) -> Vec<i64> {
        Vec::new()
    }
}

/// What a look in the vault brought up for one message.
pub struct Looked {
    /// The note to show the model.
    pub block: String,
    /// Some of it is not the owner's own words, so the chat has read outside text.
    pub untrusted: bool,
}

/// Looks in the vault for one message before it is sent. Like [`TurnRecall`], it must be cheap
/// and never fail.
#[async_trait::async_trait]
pub trait TurnLookup: Send + Sync {
    /// Sections that fit `message`, held to the folder rules `gate` carries.
    async fn look(
        &self,
        message: &str,
        gate: Option<std::sync::Arc<hq_tools::egress_gate::Gate>>,
    ) -> Option<Looked>;
}

/// A subscriber over the correlated [`SessionEventEnvelope`] stream.
pub type EnvelopeSubscriber = Box<dyn Fn(SessionEventEnvelope) + Send + Sync>;

/// The agent session — drives the prompt-tool-call loop.
pub struct AgentSession {
    pub(super) messages: Vec<ChatMessage>,
    pub(super) message_tokens: Vec<usize>,
    pub(super) tools: Arc<Mutex<GovernedRegistry>>,
    /// Utility LLM provider used for internal (non-turn) calls: compaction
    /// summaries and preemptive summarization. Turns are driven by [`backend`].
    pub(super) provider: Arc<dyn LlmProvider>,
    /// The explicit root execution backend for turns. Defaults to an
    /// [`ApiBackend`] adapter over [`provider`]; [`SessionBuilder`] installs a
    /// [`ProviderChain`](crate::backend::ProviderChain) when a chain is configured.
    /// Selection is explicit and fixed for the session — never adaptive per turn.
    pub(super) backend: Arc<dyn SessionBackend>,
    pub(super) config: SessionConfig,
    pub(super) system_prompt: Option<String>,
    pub(super) system_prompt_tokens: usize,
    /// Tool schemas sent with the last request; they fill the window too.
    pub(super) tool_schema_tokens: usize,
    pub(super) subscribers: Vec<Box<dyn Fn(hq_core::types::SessionEvent) + Send + Sync>>,
    /// Envelope subscribers receive every event wrapped with run correlation.
    /// The legacy `subscribers` list above is kept working as an adapter.
    pub(super) envelope_subscribers: Vec<EnvelopeSubscriber>,
    /// Monotonic per-session event sequence for envelope ordering.
    pub(super) event_seq: AtomicU64,
    /// Identifier of the currently-executing run (one per `prompt`/`prompt_stream`).
    pub(super) run_id: String,
    /// When set, [`begin_run`](Self::begin_run) pins this exact run id instead of
    /// minting a fresh UUID. The agent service uses this so a child session's
    /// emitted envelopes carry the same `run_id` it announced in its
    /// `ChildStarted` marker, keeping the correlated stream joinable.
    pub(super) pinned_run_id: Option<String>,
    /// Parent run id, set when this session is a child of another run. Reserved
    /// for the agent service; unused by the standalone session engine today.
    pub(super) parent_run_id: Option<String>,
    pub(super) total_input_tokens: u64,
    pub(super) total_output_tokens: u64,
    pub(super) total_cache_read_tokens: u64,
    pub(super) total_cache_write_tokens: u64,
    pub(super) total_cost: f64,
    pub(super) tool_call_count: u32,
    /// When each tool call of the current batch started and how long it ran, by call id, read
    /// by `process_tool_results` to emit `SessionEvent::Timing`.
    pub(super) tool_timings: std::sync::Mutex<std::collections::HashMap<String, (u64, u64)>>,
    /// The pictures a tool call returned, by call id, until `process_tool_results` puts them on
    /// the call's tool message (`tool_pictures`).
    pub(super) tool_pictures:
        std::sync::Mutex<std::collections::HashMap<String, Vec<hq_core::types::ImageAttachment>>>,
    pub(super) tool_count: usize,
    pub(super) precomputed: Arc<Mutex<Option<PrecomputedSummary>>>,
    /// Bumped by every compaction, so a background summary of an older layout is not applied.
    pub(super) compaction_generation: u64,
    /// Set when the messages start from a chat's saved history, so a summary of it is kept for
    /// that chat's next message.
    chat_memo: Option<compaction_memo::ChatMemo>,
    pub(super) preemptive_handle: Option<tokio::task::JoinHandle<()>>,
    pub(super) post_turn_callback: Option<PostTurnCallback>,
    /// Context gathered for this turn only (recent memories, matching concept pages), sent as
    /// a note just before the next user message instead of inside the system prompt, so the
    /// system prompt and history stay byte-identical from turn to turn and stay cached.
    pub(super) turn_context: Option<String>,
    /// List the deferred tools in the turn's note instead of at the end of the system message.
    /// The list changes with who is behind the turn and with what `tool_search` loaded, and the
    /// system message sits in front of the whole history in a provider's cache, so a change
    /// there costs the history. Set with `context_fold.stable_prompt`.
    pub(super) catalog_in_note: bool,
    /// Memories that fit the message being sent, looked up fresh for every prompt and added to
    /// the same note as `turn_context`, so they never touch the cached system prompt.
    pub(super) turn_recall: Option<Arc<dyn TurnRecall>>,
    /// Looks in the vault for every prompt, when this session is the owner's own chat.
    pub(super) turn_lookup: Option<Arc<dyn TurnLookup>>,
    /// Whether a big ask gets the "plan it first" note (`crate::plan_note`): the owner's own
    /// sessions that keep plans, never a sub-agent's.
    pub(crate) plan_notes: bool,
    /// Whether an ask to be shown gets the picture note (`crate::show_note`): the owner's own
    /// chat, where there is a canvas.
    pub(crate) show_notes: bool,
    /// What this run's message asked to be shown, for the check before it ends.
    pub(super) show_ask: Option<crate::show_note::ShowAsk>,
    /// The tools the last "tools that may fit" line named, so a later load of one of them can be
    /// counted as the hint being followed. Never sent anywhere.
    pub(super) last_hinted: Vec<String>,
    /// The hinted tool whose schema went with the hint, until it is used.
    pub(super) ready_hint: std::sync::Mutex<Option<String>>,
    /// Files made while the current message is worked on, so finishing one is not counted as
    /// editing a document (`hq_tools::capabilities::operation`).
    pub(super) turn_work: hq_tools::capabilities::operation::TurnWork,
    /// How each tool reached the model, for the call records (see `routes.rs`).
    routes: std::sync::Mutex<routes::Routes>,
    pub last_resolved_model: Option<String>,
    /// The backend that answered the current turn's last model call, which may be a fallback.
    /// Attested to tools (`hq_advise` asks a different model family than this one).
    pub(super) turn_backend: String,
    pub session_id: String,
    pub(super) telemetry_db: Option<Arc<hq_db::Database>>,
    /// Skill hint index, used to auto-load matching skills on the first user
    /// turn. Enrichment cannot happen at build time because it matches against
    /// the user's instruction, which does not exist yet.
    pub(super) skill_index: Option<Arc<hq_tools::skills::SkillHintIndex>>,
    /// Latches after the first turn enriches. Re-running per turn would
    /// rewrite the system prompt every turn and destroy the cached prefix.
    pub(super) skills_enriched: bool,
    /// Ids (not tokens) of the task leases this session was handed, oldest first. Passed to tools
    /// as an attested marker so a note the session writes can be tied to the task it is working
    /// on; the database says which of them are still live.
    pub(super) held_leases: std::sync::Mutex<Vec<String>>,
    /// Token ceiling for auto-loaded skill content.
    pub(super) max_skill_tokens: usize,
    /// `tool_call_count` at the last skill review or `skill_manage` call.
    pub(super) skill_review_mark: u32,
    /// Skills loaded or already suggested this session, so each is nudged at most once.
    pub(super) skills_in_play: std::collections::HashSet<String>,
    pub(super) vault_path: Option<std::path::PathBuf>,
    /// Offer the model `drop_tool_output` (see `drop_output.rs`). Fixed for the session, since the
    /// tool's schema is part of the cached request prefix. Off unless the builder turns it on.
    pub(super) drop_tool_output: bool,
    /// Offer the model `read_script` (see `read_script.rs`). Fixed for the session, like
    /// `drop_tool_output`.
    pub(super) read_script: bool,
    /// Leave the declared tools as they are when `tool_search` loads one, and have the model run it
    /// through `call_tool` (see `loaded_tools.rs`). Set with `context_fold.stable_tools`.
    pub(super) stable_tools: bool,
    /// The taint its governed tools share, so the skill review knows whether the session read
    /// text an outsider could have written. `None` (a session not built by `SessionBuilder`)
    /// counts as tainted.
    pub(super) taint: Option<crate::governance::TaintTracker>,
    /// The owner's own chat: a reply that gives up is asked for another route once
    /// (`second_route.rs`). Holds the computers that were up.
    pub(super) second_route: Option<Vec<String>>,
    /// The folder rules the governed tools obey, so memory capture can skip what they cover.
    pub(super) egress_gate: Option<std::sync::Arc<hq_tools::egress_gate::Gate>>,
    /// Wall-clock start time; set when the session is created.
    pub(crate) start_time: Instant,
    /// Set to true by relay !cancel command; loop checks this each turn.
    pub cancel: Arc<AtomicBool>,
    /// Text dropped in by a relay surface while this session has a turn in
    /// flight (a message that arrived mid-turn); drained at the same
    /// checkpoints as `cancel` and injected via `steer()`.
    pub pending_steer: Arc<std::sync::Mutex<Option<String>>>,
    /// Paths of files modified this session; used in cancel summary.
    pub(crate) files_touched: Vec<String>,
    step_credits: Option<credits::CreditTracker>,
}

impl AgentSession {
    pub fn new(
        provider: Arc<dyn LlmProvider>,
        tools: GovernedRegistry,
        config: SessionConfig,
    ) -> Self {
        let tool_count = tools.len();
        let config_step_credits = config
            .copilot_step_credits
            .then(credits::CreditTracker::live);
        // Default root backend: adapt the provider through the same
        // `SessionBackend` contract the configured chain uses, so every turn
        // flows through one engine. Explicit and fixed for the session.
        let backend: Arc<dyn SessionBackend> = Arc::new(ApiBackend::new(
            provider.name().to_string(),
            provider.clone(),
        ));
        Self {
            messages: Vec::new(),
            message_tokens: Vec::new(),
            tools: Arc::new(Mutex::new(tools)),
            provider,
            backend,
            config,
            system_prompt: None,
            system_prompt_tokens: 0,
            tool_schema_tokens: 0,
            subscribers: Vec::new(),
            envelope_subscribers: Vec::new(),
            event_seq: AtomicU64::new(0),
            run_id: uuid::Uuid::new_v4().to_string(),
            pinned_run_id: None,
            parent_run_id: None,
            total_input_tokens: 0,
            total_output_tokens: 0,
            total_cache_read_tokens: 0,
            total_cache_write_tokens: 0,
            total_cost: 0.0,
            tool_call_count: 0,
            tool_timings: Default::default(),
            tool_pictures: Default::default(),
            tool_count,
            precomputed: Arc::new(Mutex::new(None)),
            compaction_generation: 0,
            chat_memo: None,
            preemptive_handle: None,
            post_turn_callback: None,
            turn_context: None,
            catalog_in_note: false,
            turn_recall: None,
            turn_lookup: None,
            plan_notes: false,
            show_notes: false,
            show_ask: None,
            last_hinted: Vec::new(),
            ready_hint: Default::default(),
            turn_work: Default::default(),
            routes: Default::default(),
            last_resolved_model: None,
            turn_backend: String::new(),
            session_id: uuid::Uuid::new_v4().to_string(),
            telemetry_db: None,
            skill_index: None,
            skills_enriched: false,
            held_leases: std::sync::Mutex::new(Vec::new()),
            max_skill_tokens: 3000,
            skill_review_mark: 0,
            skills_in_play: std::collections::HashSet::new(),
            vault_path: None,
            drop_tool_output: false,
            read_script: false,
            stable_tools: false,
            taint: None,
            second_route: None,
            egress_gate: None,
            start_time: Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            pending_steer: Arc::new(std::sync::Mutex::new(None)),
            files_touched: Vec::new(),
            step_credits: config_step_credits,
        }
    }

    /// Install an explicit root execution backend (e.g. a configured
    /// [`ProviderChain`](crate::backend::ProviderChain)) for driving turns.
    ///
    /// Replaces the default [`ApiBackend`] adapter created in [`new`](Self::new).
    /// The utility [`provider`](Self::provider) handle is left untouched — it
    /// still serves compaction/summarization calls.
    pub fn set_backend(&mut self, backend: Arc<dyn SessionBackend>) {
        self.backend = backend;
    }

    /// The root execution backend's name (for diagnostics).
    pub fn backend_name(&self) -> &str {
        self.backend.name()
    }

    /// Install the skill index so the first user turn can auto-load matching
    /// skills.
    pub fn set_skill_index(
        &mut self,
        index: Arc<hq_tools::skills::SkillHintIndex>,
        max_skill_tokens: usize,
    ) {
        self.skill_index = Some(index);
        self.max_skill_tokens = max_skill_tokens;
    }

    pub fn set_telemetry_db(&mut self, db: Arc<hq_db::Database>) {
        self.telemetry_db = Some(db);
    }

    pub fn set_egress_gate(&mut self, gate: Option<std::sync::Arc<hq_tools::egress_gate::Gate>>) {
        self.egress_gate = gate;
    }

    /// Share the governed tools' taint tracker with the session's own hooks.
    pub fn set_taint(&mut self, taint: crate::governance::TaintTracker) {
        self.taint = Some(taint);
    }

    /// Turn on the second try for a reply that gives up. `computers` are those up now.
    pub fn set_second_route(&mut self, computers: Vec<String>) {
        self.second_route = Some(computers);
    }

    pub fn set_vault_path(&mut self, path: std::path::PathBuf) {
        self.vault_path = Some(path);
    }

    /// Build a `SessionContext` snapshot for scoping provider calls.
    pub(super) fn session_context(&self) -> hq_llm::SessionContext {
        hq_llm::SessionContext {
            session_id: self.session_id.clone(),
            turn_idx: self.tool_call_count as i64,
            origin: self.ledger_origin(),
        }
    }

    /// Which kind of work this session's LLM calls are filed under in the spend ledger.
    pub(super) fn ledger_origin(&self) -> &'static str {
        if self.parent_run_id.is_some() {
            hq_llm::origin::SUBAGENT
        } else if self.config.hq_started {
            hq_llm::origin::CHAT_AUTO
        } else if self.config.is_live_user_turn {
            hq_llm::origin::CHAT
        } else {
            hq_llm::origin::BACKGROUND
        }
    }

    pub fn system_prompt(&self) -> Option<&str> {
        self.system_prompt.as_deref()
    }

    pub fn tool_count(&self) -> usize {
        self.tool_count
    }

    /// Names of every registered tool, sorted.
    ///
    /// `tool_count` counts deferred tools too, so it cannot tell you whether a
    /// specific capability survived the profile and policy filters.
    #[cfg(test)]
    pub async fn tool_names(&self) -> Vec<String> {
        let registry = self.tools.lock().await;
        let mut names: Vec<String> = registry.names().map(str::to_string).collect();
        names.sort_unstable();
        names
    }

    /// Each tool schema sent on a turn and its serialized size in bytes, largest first.
    #[cfg(test)]
    pub async fn tool_schema_sizes(&self) -> Vec<(String, usize)> {
        let registry = self.tools.lock().await;
        let mut sizes: Vec<(String, usize)> = registry
            .active_definitions()
            .iter()
            .map(|d| {
                (
                    d.name.clone(),
                    serde_json::to_string(d).map_or(0, |s| s.len()),
                )
            })
            .collect();
        sizes.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
        sizes
    }

    /// Bytes of the first turn's request as the model receives it: serialized tool schemas, and
    /// the system message (which carries the deferred-tool catalog).
    #[cfg(test)]
    pub async fn first_request_bytes(&self) -> (usize, usize) {
        let request = self.build_turn_request(true).await;
        let tools = serde_json::to_string(&request.tools).map_or(0, |s| s.len());
        let system = request
            .messages
            .iter()
            .filter(|m| m.role == hq_core::types::MessageRole::System)
            .map(|m| m.content.len())
            .sum();
        (tools, system)
    }

    /// The request the next model call would send, as the provider receives it.
    #[cfg(test)]
    pub async fn next_request(&self) -> hq_llm::provider::ChatRequest {
        self.build_turn_request(true).await
    }

    /// Deferred tools as `(name, hint)`, i.e. those whose schemas are loaded
    /// on demand via `tool_search` instead of shipping every turn.
    #[cfg(test)]
    pub async fn deferred_tool_catalog(&self) -> Vec<(String, String)> {
        self.tools.lock().await.deferred_catalog()
    }

    /// Loaded tools as `(name, hint)`, those whose schema is sent.
    #[cfg(test)]
    pub async fn loaded_tool_catalog(&self) -> Vec<(String, String)> {
        self.tools.lock().await.loaded_catalog()
    }

    /// Definitions actually sent to the model each turn (deferred excluded).
    #[cfg(test)]
    pub async fn active_tool_definitions(&self) -> Vec<hq_core::types::ToolDefinition> {
        self.tools.lock().await.active_definitions()
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    pub fn set_model(&mut self, model: impl Into<String>) {
        self.config.model = model.into();
    }

    pub fn total_input_tokens(&self) -> u64 {
        self.total_input_tokens
    }

    pub fn total_output_tokens(&self) -> u64 {
        self.total_output_tokens
    }

    pub fn total_cost(&self) -> f64 {
        self.total_cost
    }

    pub fn context_window(&self) -> usize {
        self.config.context_window
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    pub fn set_post_turn_callback(&mut self, callback: PostTurnCallback) {
        self.post_turn_callback = Some(callback);
    }

    /// Context for the next prompt only; see the `turn_context` field.
    pub fn set_turn_context(&mut self, context: String) {
        self.turn_context = (!context.trim().is_empty()).then_some(context);
    }

    /// Puts `text` before what the next prompt's note already says.
    pub(crate) fn prepend_turn_context(&mut self, text: String) {
        let note = match self.turn_context.take() {
            Some(existing) => format!("{text}\n{existing}"),
            None => text,
        };
        self.set_turn_context(note);
    }

    /// Puts `text` after what the next prompt's note already says.
    pub(crate) fn append_turn_context(&mut self, text: String) {
        let note = match self.turn_context.take() {
            Some(existing) => format!("{existing}\n{text}"),
            None => text,
        };
        self.set_turn_context(note);
    }

    /// Show, do not only tell; see the `show_notes` field.
    pub fn set_show_notes(&mut self, on: bool) {
        self.show_notes = on;
    }

    /// Give a big ask the "plan it first" note; see the `plan_notes` field.
    pub fn set_plan_notes(&mut self, on: bool) {
        self.plan_notes = on;
    }

    /// Keep the deferred-tool list out of the system message; see the `catalog_in_note` field.
    pub fn set_catalog_in_note(&mut self, on: bool) {
        self.catalog_in_note = on;
    }

    /// Look in the vault for every prompt from now on; see the `turn_lookup` field.
    pub fn set_turn_lookup(&mut self, lookup: Arc<dyn TurnLookup>) {
        self.turn_lookup = Some(lookup);
    }

    /// Look up what HQ remembers for every prompt from now on; see the `turn_recall` field.
    pub fn set_turn_recall(&mut self, recall: Arc<dyn TurnRecall>) {
        self.turn_recall = Some(recall);
    }

    /// The owner's latest message, leaving out the context notes HQ adds before it.
    pub(super) fn previous_owner_message(&self) -> Option<String> {
        self.messages
            .iter()
            .rev()
            .find(|m| {
                m.role == hq_core::types::MessageRole::User
                    && !m.content.starts_with(hq_core::types::TURN_CONTEXT_HEADER)
                    && !hq_core::types::is_context_meter_message(m)
                    && !m.content.starts_with("[HQ]")
            })
            .map(|m| m.content.clone())
    }

    /// The turn notes still in the conversation. One that compaction dropped is not among them.
    pub(super) fn notes_in_view(&self) -> Vec<&str> {
        self.messages
            .iter()
            .filter(|m| {
                m.role == hq_core::types::MessageRole::User
                    && m.content.starts_with(hq_core::types::TURN_CONTEXT_HEADER)
            })
            .map(|m| m.content.as_str())
            .collect()
    }

    /// The context the next prompt will carry, if any.
    pub fn turn_context(&self) -> Option<&str> {
        self.turn_context.as_deref()
    }

    pub fn set_system_prompt(&mut self, prompt: String) {
        self.system_prompt_tokens = estimate_token_count(&prompt);
        self.system_prompt = Some(prompt);
    }

    /// Push a message and cache its token estimate in lockstep.
    pub fn push_message(&mut self, msg: ChatMessage) {
        let tokens = message_token_estimate(&msg);
        self.messages.push(msg);
        self.message_tokens.push(tokens);
    }

    /// Insert a message at an arbitrary index and cache its token estimate.
    pub(super) fn insert_message(&mut self, index: usize, msg: ChatMessage) {
        let tokens = message_token_estimate(&msg);
        self.messages.insert(index, msg);
        self.message_tokens.insert(index, tokens);
    }

    pub fn on_event(
        &mut self,
        callback: impl Fn(hq_core::types::SessionEvent) + Send + Sync + 'static,
    ) {
        self.subscribers.push(Box::new(callback));
    }

    /// Subscribe to the correlated [`SessionEventEnvelope`] stream.
    ///
    /// Every event the session emits reaches both legacy `on_event` subscribers
    /// (unwrapped) and envelope subscribers (wrapped with run id, sequence, and
    /// source). Run/child lifecycle envelopes (`RunStarted`/`RunFinished`) are
    /// delivered here only.
    pub fn on_envelope(&mut self, callback: impl Fn(SessionEventEnvelope) + Send + Sync + 'static) {
        self.envelope_subscribers.push(Box::new(callback));
    }

    /// Set this session's parent run id (marks it a child run). Reserved for the
    /// agent service; the standalone engine does not consult it.
    pub fn set_parent_run_id(&mut self, parent_run_id: Option<String>) {
        self.parent_run_id = parent_run_id;
    }

    /// Pin the run id [`begin_run`](Self::begin_run) will use for the next run,
    /// instead of minting a fresh UUID. The agent service sets this so a child
    /// session's forwarded envelopes share the `run_id` it announced in its
    /// `ChildStarted` marker.
    pub fn set_run_id(&mut self, run_id: impl Into<String>) {
        let id = run_id.into();
        self.pinned_run_id = Some(id.clone());
        self.run_id = id;
    }

    /// The current run's id.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Inject a message the owner sent while the reply was running, as the newest user turn, and say
    /// so on the event stream so a screen can show that HQ now has it. The model is told to keep the
    /// work already done unless the message says to undo it: a correction is not a restart.
    pub fn steer(&mut self, message: &str) {
        self.push_message(ChatMessage {
            image_parts: Vec::new(),
            role: hq_core::types::MessageRole::User,
            content: format!(
                "[STEERING] The owner sent this while you were working: {message}\n\
                 Take it into account from this step on. Keep the work already done unless it says to undo it, and carry on."
            ),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        });
        self.emit(hq_core::types::SessionEvent::Steered {
            text: message.to_string(),
        });
    }

    /// Next envelope sequence number (monotonic per session).
    fn next_seq(&self) -> u64 {
        self.event_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub fn emit(&self, event: hq_core::types::SessionEvent) {
        // Session-generated lifecycle/accounting events originate from the engine.
        self.emit_from(EventSource::Session, event);
    }

    /// Emit a [`SessionEvent`] tagged with an explicit [`EventSource`].
    ///
    /// Backend-origin events (streamed model text/reasoning, backend progress) use
    /// [`EventSource::Backend`] with the *selected* backend's identity so a chain
    /// fallback is observable on the envelope stream; session-generated
    /// lifecycle/accounting events keep [`EventSource::Session`] via [`emit`](Self::emit).
    /// Legacy `on_event` subscribers see the unwrapped event either way.
    pub(super) fn emit_from(&self, source: EventSource, event: hq_core::types::SessionEvent) {
        for subscriber in &self.subscribers {
            subscriber(event.clone());
        }
        if !self.envelope_subscribers.is_empty() {
            let envelope = SessionEventEnvelope::session(
                self.run_id.clone(),
                self.parent_run_id.clone(),
                self.next_seq(),
                source,
                event,
            );
            for subscriber in &self.envelope_subscribers {
                subscriber(envelope.clone());
            }
        }
    }

    /// Emit a lifecycle envelope (run/child markers) to envelope subscribers.
    /// Legacy `on_event` subscribers do not see these (they carry no
    /// [`SessionEvent`]).
    pub(super) fn emit_lifecycle(&self, source: EventSource, kind: EnvelopeKind) {
        if self.envelope_subscribers.is_empty() {
            return;
        }
        let envelope = SessionEventEnvelope::lifecycle(
            self.run_id.clone(),
            self.parent_run_id.clone(),
            self.next_seq(),
            source,
            kind,
        );
        for subscriber in &self.envelope_subscribers {
            subscriber(envelope.clone());
        }
    }

    /// Begin a new correlated run: assign a fresh run id and announce it.
    pub(super) fn begin_run(&mut self) {
        // A pinned run id (set by the agent service for child sessions) keeps the
        // child's emitted envelopes joinable with the `ChildStarted` marker; only
        // mint a fresh UUID when no id was pinned.
        self.run_id = self
            .pinned_run_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.emit_lifecycle(
            EventSource::Backend(self.backend.name().to_string()),
            EnvelopeKind::RunStarted {
                model: self.config.model.clone(),
            },
        );
    }

    /// Announce the terminal outcome of the current run.
    pub(super) fn end_run(&self, result: &anyhow::Result<hq_core::types::SessionResult>) {
        let outcome = match result {
            Ok(r) => r.outcome_label().to_string(),
            Err(_) => "error".to_string(),
        };
        credits::COPILOT_RUNS.ended(&self.session_id);
        self.emit_lifecycle(EventSource::Session, EnvelopeKind::RunFinished { outcome });
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    #[cfg(test)]
    pub fn stats(&self) -> SessionStats {
        SessionStats {
            total_input_tokens: self.total_input_tokens,
            total_output_tokens: self.total_output_tokens,
            total_tokens: self.total_input_tokens + self.total_output_tokens,
            total_cache_read_tokens: self.total_cache_read_tokens,
            total_cache_write_tokens: self.total_cache_write_tokens,
            cache_hit_ratio: if self.total_input_tokens > 0 {
                self.total_cache_read_tokens as f64 / self.total_input_tokens as f64
            } else {
                0.0
            },
            total_cost: self.total_cost,
            tool_call_count: self.tool_call_count,
            message_count: self.messages.len() as u32,
        }
    }

    /// Returns a clone of the cancel flag handle so the relay can set it.
    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Returns a clone of the steer inbox handle so the relay can drop a
    /// mid-turn redirect message into it.
    pub fn steer_handle(&self) -> Arc<std::sync::Mutex<Option<String>>> {
        Arc::clone(&self.pending_steer)
    }

    /// What a run that did not get to its end leaves behind: what it wrote between its steps, then
    /// `last_words`, then the files it changed. The oldest text goes first when there is too much.
    pub(crate) fn unfinished_work(&self, last_words: &str) -> String {
        const MAX_CHARS: usize = 8_000;
        let last_words = last_words.trim();
        let mut parts: Vec<&str> = Vec::new();
        let mut size = last_words.chars().count();
        if !last_words.is_empty() {
            parts.push(last_words);
        }
        for m in self.messages.iter().rev() {
            let text = m.content.trim();
            if m.role != MessageRole::Assistant || text.is_empty() || last_words.contains(text) {
                continue;
            }
            size += text.chars().count();
            if size > MAX_CHARS && !parts.is_empty() {
                break;
            }
            parts.push(text);
        }
        parts.reverse();
        let mut report = parts.join("\n\n");
        if !self.files_touched.is_empty() {
            if !report.is_empty() {
                report.push_str("\n\n");
            }
            report.push_str("Files changed: ");
            report.push_str(&self.files_touched.join(", "));
        }
        report
    }

    /// Builds a human-readable summary of what the session accomplished before cancellation.
    pub fn build_cancel_summary(&self) -> String {
        let after = spell_duration(self.start_time.elapsed());
        if self.files_touched.is_empty() {
            format!("Stopped after {after}. No files were changed.")
        } else {
            format!(
                "Stopped after {after}. Files changed: {}",
                self.files_touched.join(", ")
            )
        }
    }
}

/// A length of time in words, as long as it needs to be: "45 seconds", "3 minutes", "5 hours".
fn spell_duration(d: Duration) -> String {
    let secs = d.as_secs();
    let (n, unit) = match secs {
        0..60 => (secs, "second"),
        60..3600 => (secs / 60, "minute"),
        _ => (secs / 3600, "hour"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// A reply that is stopped by dropping its task takes the summary being written ahead with it.
impl Drop for AgentSession {
    fn drop(&mut self) {
        if let Some(handle) = self.preemptive_handle.take() {
            handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_len_matches_to_string() {
        for v in [
            serde_json::json!(null),
            serde_json::json!({"path": "a/b.rs", "n": [1, 2.5, "é\n"], "ok": true}),
            serde_json::json!("plain"),
        ] {
            assert_eq!(json_len(&v), v.to_string().len() as u64);
        }
    }

    #[test]
    fn session_config_default_has_no_turn_field_and_a_five_hour_wall_clock() {
        // FR-056: `SessionConfig` has no `max_turns` (or equivalent) member —
        // there is no application-level turn-count ceiling to set. The
        // wall-clock and budget caps are distinct, legitimate controls and
        // stay.
        let cfg = SessionConfig::default();
        assert_eq!(cfg.max_duration_secs, Some(18_000));
        assert_eq!(cfg.max_budget_usd, None);
    }
}

/// Byte length of `value` serialized as compact JSON, without building the string. Equal to
/// `value.to_string().len()`; a `write` or `edit` call can carry a very large body.
pub(super) fn json_len(value: &serde_json::Value) -> u64 {
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len() as u64;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// Content plus tool-call names and arguments, which the model reads back each turn.
pub(super) fn message_token_estimate(msg: &ChatMessage) -> usize {
    let calls: usize = msg
        .tool_calls
        .iter()
        .map(|c| estimate_token_count(&c.name) + estimate_token_count(&c.arguments.to_string()))
        .sum();
    estimate_token_count(&msg.content) + calls + msg.image_parts.len() * PICTURE_TOKENS
}

/// What a picture is counted as. Services charge by size, from a few hundred to a few thousand.
const PICTURE_TOKENS: usize = 1_500;

#[cfg(test)]
mod token_estimate_tests {
    use super::*;
    use hq_core::types::{MessageRole, ToolCall};

    #[test]
    fn tool_call_arguments_count_toward_the_window() {
        let call = ToolCall {
            id: "1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({ "command": "x".repeat(300) }),
        };
        let msg = ChatMessage {
            role: MessageRole::Assistant,
            content: String::new(),
            tool_calls: vec![call],
            tool_call_id: None,
            reasoning_content: None,
            image_parts: Vec::new(),
        };
        assert!(message_token_estimate(&msg) > estimate_token_count(&msg.content) + 90);
    }
}
