//! Tool governance — security profiles, path-based access control, permission
//! modes, and denial tracking.
//!
//! # Architecture (distilled from claude-code)
//!
//! Governance is layered:
//!
//! 1. **SecurityProfile** — compile-time floor. Enforced at `ToolGuardian`
//!    construction; cannot be overridden at runtime.
//! 2. **PermissionMode** — runtime interaction mode. Controls whether the
//!    executor prompts for approval, auto-approves read-only tools, or
//!    bypasses all checks.
//! 3. **DenialTracker** — tracks per-tool consecutive and total denials.
//!    After `MAX_CONSECUTIVE_DENIALS` consecutive denials or `MAX_TOTAL_DENIALS`
//!    total, surfaces a suggestion to create a permanent allow/deny rule.
//!    Distilled from claude-code's `denialTracking.ts`.
//! 4. **Path checks** — filesystem tools restricted to `allowed_paths`.
//! 5. **Injection policy** — credential files are never reachable, and once
//!    an untrusted-content tool has run (`TaintTracker`), project secrets and
//!    outbound network from bash are denied too.
//! 6. **Validation gate** — runs each tool's `validate()` before execution.

use hq_core::types::{PermissionMode, SecurityProfile};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing::debug;

use crate::tools::{AgentTool, ToolRegistry};

pub mod approval_census;
mod approval_rules;
mod ask_owner;
mod batch;
#[cfg(test)]
mod bypass_corpus_tests;
mod card_close;
mod charter_cover;
mod composed;
mod egress;
mod everyday_cover;
mod fleet_s1;
pub mod folder_scope;
mod governed_tool;
mod injection;
mod local_reads;
mod markers;
mod open_cover;
mod owner_approval;
mod owner_ask;
pub mod park_raiser;
pub mod parked;
mod paths;
mod ready;
mod secret_request;
pub(crate) mod secrets;
pub mod seen_urls;
mod sign_in_wait;
mod skip_permissions;
mod taint;
mod tainted_calls;
mod trackers;

pub use ask_owner::{ASK_OWNER_TOOL, AskOwnerTool};
pub(crate) use batch::{Batch, RunStepsTool};
use governed_tool::GovernedTool;
pub use owner_approval::{
    AskedBecause, FolderCover, OwnerApproval, Raised, STREAK_NUDGE_AT, STREAK_WINDOW_SECS, Zone,
    approval_scope, needs_owner, owner_approval_prefix, ring_answer_bell, zone_of,
};
pub use owner_ask::{OWNER_ASK_TOOL, OwnerAskTool};
pub use paths::system_temp_paths;
use paths::{expand_with_canonical_forms, sensitive_denied_paths};
pub use secret_request::{SECRET_REQUEST_TOOL, SecretCreatedCallback, SecretRequestTool};
pub use secrets::{SecretTier, always_denied_roots, classify_path};
pub(crate) use sign_in_wait::add_to as add_sign_in_wait;
pub use sign_in_wait::{SIGN_IN_WAIT_TOOL, SignInPages, SignInWaitTool, Timing as SignInTiming};
pub use taint::{
    AutoFixRoundTracker, INTERNAL_CI_FAILURE_SOURCE, INTERNAL_REVIEW_VERDICT_SOURCE,
    InternalRepoEvent, MAX_AUTO_FIX_ROUNDS, SOFT_SOURCE, TaintProvenance, TaintSink, TaintTracker,
    classify_source_provenance, is_hq_branch, is_own_computer_source, is_soft_source,
    is_untrusted_source, keep_worst_source, source_gives_way,
};
pub use tainted_calls::fetch_site;
pub use trackers::{DenialTracker, RepeatCallTracker};

// ─── Security floor ─────────────────────────────────────────────

/// Minimum security profile allowed. Profiles below this floor are
/// rejected at ToolGuardian construction time. This constant is
/// enforced in code and cannot be overridden by configuration.
const MIN_SECURITY_FLOOR: SecurityProfile = SecurityProfile::Standard;

/// Returns true if `profile` meets or exceeds the minimum security floor.
fn meets_security_floor(profile: &SecurityProfile) -> bool {
    let level = |p: &SecurityProfile| -> u8 {
        match p {
            SecurityProfile::Minimal => 0,
            SecurityProfile::Standard => 1,
            SecurityProfile::Guarded => 2,
            SecurityProfile::Admin => 3,
        }
    };
    level(profile) >= level(&MIN_SECURITY_FLOOR)
}
// ─── GovernedRegistry ───────────────────────────────────────────

/// A tool registry that has passed through governance checks.
///
/// This type can only be constructed via [`ToolGuardian::build_registry`],
/// ensuring that all tools are wrapped with path checking and call limits.
/// `AgentSession::new()` requires this type, making it impossible to
/// create an ungoverned session.
pub struct GovernedRegistry {
    inner: ToolRegistry,
}

impl std::ops::Deref for GovernedRegistry {
    type Target = ToolRegistry;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl GovernedRegistry {
    /// See [`ToolRegistry::keep_eager_only`].
    pub fn keep_eager_only<I: IntoIterator<Item = String>>(&mut self, names: I) {
        self.inner.keep_eager_only(names);
    }

    /// See [`ToolRegistry::activate`].
    pub fn activate(&mut self, name: &str) {
        self.inner.activate(name);
    }
}

/// Attests whether the tools passed to `build_registry` belong to a session
/// a live user turn is directly driving. A typed newtype rather than a bare
/// `bool` so a call site has to name what it's asserting —
/// `LiveUserTurn::from_session_config(...)` reads it off the session's own
/// config instead of a caller conjuring a bare `true`/`false` inline, which
/// would make it too easy for a future call site to silently reopen the gate
/// this type exists to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveUserTurn(bool);

impl LiveUserTurn {
    /// Read liveness off a session's own config — the normal way to obtain one.
    pub fn from_session_config(config: &crate::session::SessionConfig) -> Self {
        Self(config.is_live_user_turn)
    }

    /// Explicit, named opt-out for the few call sites that build a registry
    /// without a `SessionConfig` in hand yet (or that are known-unattended).
    pub fn unattended() -> Self {
        Self(false)
    }

    fn is_live(self) -> bool {
        self.0
    }
}

/// Callback fired when a tool call is hard-denied and this exact
/// `(tool, reason)` pair hasn't been surfaced yet this session. `None` (the
/// default) means denials are only visible in the tool result text and
/// tracing — no external notification.
///
/// Wired at session-construction sites via `ToolGuardian::set_denial_notifier`,
/// never called directly from this module, so governance tests can never
/// write to an inbox.
pub type DenialNotifier = Arc<dyn Fn(&str, &str) + Send + Sync>;

// ─── ToolGuardian ───────────────────────────────────────────────

/// Governs tool execution with path restrictions and call limits.
#[derive(Clone)]
pub struct ToolGuardian {
    allowed_paths: Vec<PathBuf>,
    denied_paths: Vec<PathBuf>,
    vault_root: Option<PathBuf>,
    profile: SecurityProfile,
    permission_mode: PermissionMode,
    denial_tracker: DenialTracker,
    /// Session-scoped tracker advising the model when it repeats an
    /// identical tool call too many times in a row. Advisory only — never
    /// blocks, see `RepeatCallTracker`.
    repeat_call_tracker: RepeatCallTracker,
    denial_notifier: Option<DenialNotifier>,
    /// Where `PermissionMode::Default` asks the owner before a call that needs them
    /// (`needs_owner`). `None` for every session no owner drives from a chat.
    owner_approval: Option<Arc<OwnerApproval>>,
    /// For a turn nobody is in: puts what needs the owner on a card instead of refusing it
    /// (`park_raiser.rs`).
    park_raiser: Option<Arc<park_raiser::ParkRaiser>>,
    /// Denial reasons already surfaced via `denial_notifier` this session,
    /// keyed by `"{tool_name}:{reason}"`. Keeps a wedged agent retrying the
    /// same denied call from paging the operator on every retry.
    notified_denials: Arc<Mutex<HashSet<String>>>,
    /// Tracks file paths that have been read during this session.
    /// Used to emit soft warnings when a write targets an unread file.
    files_read: Arc<Mutex<HashSet<PathBuf>>>,
    /// Session taint, shared with sub-agents via `set_taint`.
    taint: TaintTracker,
    /// The owner's folder rules and the ledger of notes that leave (`hq_tools::egress_gate`).
    egress_gate: Option<Arc<hq_tools::egress_gate::Gate>>,
    /// Where note authorship is recorded, so a read of notes only the owner wrote leaves the chat
    /// clean (`owner_notes`). None: every note read taints.
    note_provenance: Option<Arc<hq_db::Database>>,
    /// Explicit allowlisted repositories (`owner/name`), when configured on this guardian.
    /// `None` falls back to `HqConfig::load_cached().github_write.repos`.
    allowed_repos: Option<Vec<String>>,
    /// Tracks automated fix helper rounds per task/PR (capped at [`MAX_AUTO_FIX_ROUNDS`]).
    auto_fix_rounds: AutoFixRoundTracker,
    /// Chat scope (`web:<thread>`) for job card lookups on unattended turns that have no
    /// `OwnerApproval` attached.
    job_scope: Option<String>,
}

impl std::fmt::Debug for ToolGuardian {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolGuardian")
            .field("allowed_paths", &self.allowed_paths)
            .field("denied_paths", &self.denied_paths)
            .field("profile", &self.profile)
            .field("permission_mode", &self.permission_mode)
            .field("has_denial_notifier", &self.denial_notifier.is_some())
            .field("tainted_by", &self.taint.source())
            .finish()
    }
}

impl ToolGuardian {
    /// Create a new guardian with the given allowed paths, security profile, and permission mode.
    ///
    /// # Panics
    ///
    /// Panics if `allowed_paths` is empty (would silently disable all path
    /// checks) or if `profile` is below the minimum security floor.
    pub fn new(
        allowed_paths: Vec<PathBuf>,
        profile: SecurityProfile,
        permission_mode: PermissionMode,
    ) -> Self {
        let mut roots = allowed_paths;
        // This machine is single-tenant (RFC-001 §7): there is no second
        // user to sandbox hq away from, so the allowlist's job is to keep
        // raw file tools off credential material, not to confine hq to a
        // project directory. Every caller-supplied root plus $HOME goes in;
        // sensitive_denied_paths() below carves out what never should.
        if !roots.is_empty()
            && let Some(home) = dirs::home_dir()
        {
            roots.push(home);
        }
        Self::confined(roots, profile, permission_mode)
    }

    /// Exactly these folders and not `$HOME`, for a child that reads untrusted text and was told
    /// to stay in one place. Panics as [`Self::new`] does.
    pub fn confined(
        allowed_paths: Vec<PathBuf>,
        profile: SecurityProfile,
        permission_mode: PermissionMode,
    ) -> Self {
        assert!(
            !allowed_paths.is_empty(),
            "ToolGuardian requires at least one allowed path. \
             An empty allowlist would silently disable all path restrictions."
        );
        assert!(
            meets_security_floor(&profile),
            "SecurityProfile::{:?} is below the minimum floor ({:?}). \
             Use Standard or higher.",
            profile,
            MIN_SECURITY_FLOOR
        );

        Self {
            allowed_paths: expand_with_canonical_forms(allowed_paths),
            denied_paths: expand_with_canonical_forms(sensitive_denied_paths()),
            vault_root: None,
            profile,
            permission_mode,
            denial_tracker: DenialTracker::new(),
            repeat_call_tracker: RepeatCallTracker::new(),
            denial_notifier: None,
            owner_approval: None,
            park_raiser: None,
            notified_denials: Arc::new(Mutex::new(HashSet::new())),
            files_read: Arc::new(Mutex::new(HashSet::new())),
            taint: TaintTracker::new(),
            egress_gate: None,
            note_provenance: None,
            allowed_repos: None,
            auto_fix_rounds: AutoFixRoundTracker::new(),
            job_scope: None,
        }
    }

    /// Name the session's vault, so its `_data` and the folders HQ loads stay closed to raw file
    /// tools (see `GovernedTool::vault_denial`).
    pub fn protect_vault(&mut self, vault: &std::path::Path) {
        self.vault_root = Some(vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf()));
    }

    /// Share a taint tracker, so a sub-agent's session and its parent see
    /// the same taint in both directions.
    pub fn set_taint(&mut self, taint: TaintTracker) {
        self.taint = taint;
    }

    /// Apply the owner's folder rules to what these tools read.
    pub fn set_egress_gate(&mut self, gate: Option<Arc<hq_tools::egress_gate::Gate>>) {
        self.egress_gate = gate;
    }

    /// The session's taint tracker.
    pub fn taint(&self) -> &TaintTracker {
        &self.taint
    }

    /// Attach a callback for surfacing hard denials outside the tool result
    /// text (an item in the owner's inbox). See
    /// `DenialNotifier` for the contract and why this crate never implements
    /// the sending itself.
    pub fn set_denial_notifier(&mut self, notifier: DenialNotifier) {
        self.denial_notifier = Some(notifier);
    }

    /// Ask the owner, through their inbox, before a call that needs them while the session is
    /// in `PermissionMode::Default`.
    /// Lets a read of notes only the owner wrote leave the chat clean: the database holding who
    /// wrote each version (`hq_db::provenance::only_the_owners_words`). Needs `protect_vault` too.
    pub fn set_note_provenance(&mut self, db: Option<Arc<hq_db::Database>>) {
        self.note_provenance = db;
    }

    pub fn set_owner_approval(&mut self, approval: Option<Arc<OwnerApproval>>) {
        self.owner_approval = approval;
    }

    /// Lets an automated turn raise a card for what it cannot do unasked (`park_raiser.rs`).
    pub fn set_park_raiser(&mut self, approval: Option<Arc<OwnerApproval>>) {
        self.park_raiser = approval.map(park_raiser::ParkRaiser::new);
    }

    /// Set the allowlisted repositories (`owner/name`) for internal taint provenance and
    /// sandboxed launch checks. `None` falls back to `HqConfig::load_cached().github_write.repos`.
    pub fn set_allowed_repos(&mut self, repos: Option<Vec<String>>) {
        self.allowed_repos = repos;
    }

    /// Share an [`AutoFixRoundTracker`] across automated turns so the 2-round cap per task/PR
    /// holds across turns.
    pub fn set_auto_fix_rounds(&mut self, tracker: AutoFixRoundTracker) {
        self.auto_fix_rounds = tracker;
    }

    /// The automated fix round tracker attached to this guardian.
    pub fn auto_fix_rounds(&self) -> &AutoFixRoundTracker {
        &self.auto_fix_rounds
    }

    /// Set the chat scope (`web:<thread>`) for active job card lookup on unattended turns.
    pub fn set_job_scope(&mut self, scope: Option<String>) {
        self.job_scope = scope;
    }

    /// Create a guardian with `PermissionMode::Default` (convenience).
    pub fn with_default_mode(allowed_paths: Vec<PathBuf>, profile: SecurityProfile) -> Self {
        Self::new(allowed_paths, profile, PermissionMode::Default)
    }

    /// Create a guardian from a named `PermissionPreset` instead of a raw
    /// `(SecurityProfile, PermissionMode)` pair. Additive convenience —
    /// does not replace `new`/`with_default_mode`.
    #[cfg(test)]
    pub fn from_preset(
        preset: hq_core::types::PermissionPreset,
        allowed_paths: Vec<PathBuf>,
    ) -> Self {
        let (profile, mode) = preset.profile_and_mode();
        Self::new(allowed_paths, profile, mode)
    }

    /// Wrap a tool with governance checks.
    pub fn govern(&self, tool: Box<dyn AgentTool>) -> Box<dyn AgentTool> {
        Box::new(GovernedTool {
            inner: tool,
            allowed_paths: self.allowed_paths.clone(),
            denied_paths: self.denied_paths.clone(),
            vault_root: self.vault_root.clone(),
            permission_mode: self.permission_mode.clone(),
            denial_tracker: self.denial_tracker.clone(),
            repeat_call_tracker: self.repeat_call_tracker.clone(),
            denial_notifier: self.denial_notifier.clone(),
            owner_approval: self.owner_approval.clone(),
            park_raiser: self.park_raiser.clone(),
            notified_denials: self.notified_denials.clone(),
            files_read: self.files_read.clone(),
            taint: self.taint.clone(),
            egress_gate: self.egress_gate.clone(),
            note_provenance: self.note_provenance.clone(),
            allowed_repos: self.allowed_repos.clone(),
            auto_fix_rounds: self.auto_fix_rounds.clone(),
            job_scope: self.job_scope.clone(),
        })
    }

    /// Build a governed registry from a list of tools.
    ///
    /// Every tool is wrapped with governance (path checking + call limits)
    /// before being inserted into the registry. The returned
    /// [`GovernedRegistry`] is the only way to create an `AgentSession`.
    ///
    /// `live` attests whether a live user turn is driving this session —
    /// see [`LiveUserTurn`]. A tool whose `requires_live_user_turn()` is
    /// `true` is excluded whenever `live` is not live. This is the
    /// authoritative, unbypassable gate: `GovernedRegistry` has no other
    /// constructor, so there is no way for such a tool to reach a live
    /// `AgentSession` from an unattended session, regardless of any
    /// allow-list applied elsewhere.
    pub fn build_registry(
        &self,
        tools: Vec<Box<dyn AgentTool>>,
        live: LiveUserTurn,
    ) -> GovernedRegistry {
        let offered = |name: &str| tools.iter().any(|t| t.name() == name);
        if offered("web_search") && !offered("web_fetch") {
            self.taint.close_pages();
        }
        let mut registry = ToolRegistry::new();
        for tool in tools {
            if !live.is_live() && tool.requires_live_user_turn() {
                debug!(tool = %tool.name(), "excluded: requires a live user turn, session is unattended");
                continue;
            }
            registry.register(self.govern(tool));
        }
        GovernedRegistry { inner: registry }
    }

    /// Get the security profile.
    pub fn profile(&self) -> &SecurityProfile {
        &self.profile
    }

    /// Get the permission mode.
    pub fn asks_owner(&self) -> bool {
        self.owner_approval.is_some()
    }

    pub fn permission_mode(&self) -> &PermissionMode {
        &self.permission_mode
    }

    /// Get a reference to the shared denial tracker.
    pub fn denial_tracker(&self) -> &DenialTracker {
        &self.denial_tracker
    }

    /// Get a reference to the shared repeat-call tracker.
    pub fn repeat_call_tracker(&self) -> &RepeatCallTracker {
        &self.repeat_call_tracker
    }
}

#[cfg(test)]
mod approval_rules_tests;

#[cfg(test)]
mod charter_gate_tests;

#[cfg(test)]
mod charter_host_run_tests;

#[cfg(test)]
mod everyday_gate_tests;
#[cfg(test)]
mod host_file_tests;
#[cfg(test)]
mod page_file_tests;
#[cfg(test)]
mod skip_permissions_tests;
#[cfg(test)]
mod terminal_tests;

#[cfg(test)]
mod walk_away_gate_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod injection_eval;

#[cfg(test)]
mod injection_tests;

#[cfg(test)]
mod device_class_tests;

#[cfg(test)]
mod browser_open_tests;
