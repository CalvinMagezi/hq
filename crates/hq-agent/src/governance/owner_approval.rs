//! Owner approval for one tool call in `PermissionMode::Default`: the call waits until the
//! owner approves exactly this tool with exactly these arguments in their inbox.

use hq_tool_api::traits::{self, Trait};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use hq_db::value_items::{self, ApprovalGate, RequestState};
use serde_json::Value;

/// How much a tool call matters to the owner. A call in zone A never waits for them: notes,
/// tasks, research, web reads, and starting, briefing or delegating to a helper (once the chat read outside
/// text a start waits for the owner on a card, `harness_session::tainted_launch`; a briefing or
/// delegation is narrowed instead, see `harness_session::narrow`).
/// Zone B is where work leaves HQ or changes the machine: files and commands, git and GitHub,
/// mail and messages, other agents' input. Zone C is HQ itself: updates, config, hosts, skills,
/// unattended watches. Both B and C wait for the owner's approval of exactly that call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    A,
    B,
    C,
}

/// The zone of a tool by name. A tool in neither list is zone A; `needs_owner` adds the calls
/// that are zone B or C only for some arguments.
pub fn zone_of(tool: &str) -> Zone {
    if traits::has(tool, Trait::ZoneC) {
        Zone::C
    } else if traits::has(tool, Trait::ZoneB) {
        Zone::B
    } else {
        Zone::A
    }
}

const EXPORT_PATH_ARG: &str = "output";

/// How long a call waits in the turn for the owner before it returns as pending.
const APPROVAL_WAIT: Duration = if cfg!(any(test, feature = "test-util")) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(60)
};
pub(super) const APPROVAL_POLL: Duration = if cfg!(any(test, feature = "test-util")) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(1)
};
/// Rung the moment an owner's answer is recorded, so a call waiting inside its turn goes on at once instead of at its next
/// poll. A waiter that misses the ring (the answer came from another process) still sees it at the next poll.
static ANSWER_BELL: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(super) fn answer_bell() -> &'static tokio::sync::Notify {
    &ANSWER_BELL
}

/// Wakes every call waiting for an owner's answer, so each reads its own request again now.
pub fn ring_answer_bell() {
    ANSWER_BELL.notify_waiters();
}

/// How long a request, and the owner's answer to it, lasts.
pub(super) const APPROVAL_TTL_HOURS: i64 = 24;
/// Requests one chat may have waiting at once, so a looping model cannot flood the inbox.
pub(super) const MAX_WAITING_APPROVALS: i64 = 5;
/// Only requests from the last few hours count toward that cap. There is one long chat that never
/// ends, so five cards left unanswered over a day would otherwise stop every later ask in it; a
/// loop floods in seconds, and an owner who has been away for hours has not looped.
pub(super) const WAITING_COUNT_HOURS: i64 = 3;
/// A waiting card this old gives way to a new one when the chat is at the cap.
const STALE_CARD_MINUTES: i64 = 10;
/// Approval scopes of web chats read `web:<thread>`; a session's `owner_thread` is the bare thread.
const WEB_SCOPE_PREFIX: &str = "web:";
const SOURCE: &str = hq_db::owner_approvals::SOURCE;
const KEY_PREFIX: &str = "owner-approval";

/// Whether a `model_switch` call names a model. With none it only lists them.
pub(super) fn changes_model(args: &Value) -> bool {
    hq_tools::model_control::background_arg(args).is_some()
        || args
            .get("model")
            .and_then(Value::as_str)
            .is_some_and(|m| !m.trim().is_empty())
}

/// Whether a call to `tool` (in `category`) with `args` waits for the owner.
pub fn needs_owner(tool: &str, category: &str, args: &Value) -> bool {
    if tool == hq_tools::config_edit::CONFIG_TOOL {
        return hq_tools::config_edit::changes_config(args);
    }
    if tool == hq_tools::pr_merge::TOOL {
        return hq_tools::pr_merge::changes_repository(args);
    }
    if tool == hq_tools::lockbox::CALL_TOOL {
        return hq_tools::lockbox::changes_something(args);
    }
    if tool == hq_tools::google::TOOL {
        return hq_tools::google::needs_owner(args);
    }
    if tool == hq_tools::google::save::TOOL {
        return hq_tools::google::save::needs_owner(args);
    }
    if tool == hq_tools::github_user::api_tool::TOOL {
        return hq_tools::github_user::api_tool::needs_owner(args);
    }
    if tool == hq_tools::tasks::bulk_plan::TOOL {
        return hq_tools::tasks::bulk_plan::asks_owner(args);
    }
    if tool == "model_switch" {
        return changes_model(args);
    }
    // Listing the owner's own slash commands changes none of them.
    if tool == "slash_command_manage" && args.get("action").and_then(Value::as_str) == Some("list")
    {
        return false;
    }
    if tool == hq_tools::task_lifecycle_settings::TOOL {
        return hq_tools::task_lifecycle_settings::changes_settings(
            args.get("action")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
    }
    if tool == hq_tools::helper_setup::TOOL {
        return hq_tools::helper_setup::changes_computer(
            args.get("action")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
    }
    if tool == hq_tools::host_run::TOOL {
        return hq_tools::host_run::changes_computer(args);
    }
    if tool == hq_tools::host_terminal::TOOL {
        return hq_tools::host_terminal::needs_yes(args);
    }
    if tool == hq_tools::host_file::TOOL {
        return hq_tools::host_file::asks(args).is_some();
    }
    if tool == hq_tools::my_tool::TOOL {
        return hq_tools::my_tool::changes_hq(args);
    }
    if tool == hq_tools::routines::TOOL {
        return hq_tools::routines::changes_hq(args);
    }
    if tool == hq_tools::host_update::TOOL {
        return hq_tools::host_update::changes_computer(args);
    }
    if tool == hq_tools::host_clean::TOOL {
        return hq_tools::host_clean::changes_computer(args);
    }
    if tool == hq_tools::kibiina_circle::TOOL {
        return hq_tools::kibiina_circle::changes_circle(args);
    }
    if tool == hq_tools::host_fix::TOOL {
        return hq_tools::host_fix::changes_computer(args);
    }
    if tool == hq_tools::host_undo::TOOL {
        return hq_tools::host_undo::changes_computer(args);
    }
    if tool == hq_tools::desktop_mod::TOOL {
        return hq_tools::desktop_mod::changes_desktop(args);
    }
    if tool == hq_tools::job_card::TOOL {
        return hq_tools::job_card::changes_hq(args);
    }
    if tool == hq_tools::charter::TOOL {
        return hq_tools::charter::changes_hq(args);
    }
    if tool == hq_tools::e2e::TOOL {
        return hq_tools::e2e::changes_computer(args);
    }
    if tool == hq_tools::github::device_run::TOOL {
        return hq_tools::github::device_run::asks_owner(args);
    }
    if tool == hq_tools::phone_adb::TOOL {
        return hq_tools::phone_adb::changes_phone(args);
    }
    if tool == hq_tools::phone_hotspot::TOOL {
        return hq_tools::phone_hotspot::switches(args);
    }
    if tool == hq_tools::browser::TOOL {
        return hq_tools::browser::needs_owner_card(args);
    }
    if tool == hq_tools::computer_screen::TOOL {
        return hq_tools::computer_screen::needs_owner_card(args);
    }
    if tool == hq_tool_api::office::OFFICE_TOOL {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return hq_tool_api::office::moves_original(action);
    }
    if traits::has(tool, Trait::Export) {
        return args
            .get(EXPORT_PATH_ARG)
            .and_then(Value::as_str)
            .is_some_and(|o| !o.trim().is_empty());
    }
    if category == hq_tools_web::remote_mcp::REMOTE_MCP_CATEGORY {
        return hq_tools::connected_work::has_files(args)
            || hq_tools_web::remote_mcp::asks_owner(
                hq_tools_web::remote_mcp::RemoteMcpCaller::Agent,
                tool,
                args,
            );
    }
    zone_of(tool) != Zone::A
}

/// How a folder allow covers one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderCover {
    /// An edit whose every path is inside this allowed folder.
    File(PathBuf),
    /// A shell command, run with its sandbox confined to these folders.
    Bash(Vec<PathBuf>),
}

/// A kind of command the owner allowed for this chat on one computer and folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandCover {
    pub host: String,
    pub cwd: String,
    pub kind: String,
    /// A cloud command (`host_run::cloud`): using it trips the push tripwire.
    pub cloud: bool,
    /// The owner's standing rule for this kind in this folder (made from a streak of approvals,
    /// `docs/security/APPROVAL_RULES.md`), when that is what covers it and no chat allow does.
    pub rule: Option<super::approval_rules::KindRule>,
}

/// Requests in a row, within [`STREAK_WINDOW_SECS`], after which the owner is offered a way out
/// of approving one call at a time: this folder for this chat, or a helper.
pub const STREAK_NUDGE_AT: usize = 3;
pub const STREAK_WINDOW_SECS: i64 = 30 * 60;

/// Where a session asks the owner. Set only on sessions the owner drives from a chat; every
/// other session (sub-agents of unattended work, daemon tasks, watches) has none and never asks.
pub struct OwnerApproval {
    pub(super) db: Arc<Database>,
    /// Which chat the approvals belong to, set by the runtime and never by the model.
    pub(super) scope: String,
    /// The owner's question when it was asked by voice, quoted at the top of each request.
    spoken: Option<String>,
    /// A sub-agent's copy: it asks under the chat's approvals but neither applies nor earns a rule
    /// (`approval_rules.rs`).
    pub(super) rules_off: bool,
    /// What this turn read for a card it is about to raise (`approval_rules.rs`).
    pub(super) pending_rule: super::approval_rules::PendingMap,
    /// HQ's own database could not be opened, so no card can reach the owner: every call that
    /// needs their yes is refused ([`Self::unreachable`]).
    unreachable: bool,
    /// The opened computers a test stands in for the config file's.
    #[cfg(test)]
    pub(super) opened_for_test: std::sync::OnceLock<Vec<String>>,
}

/// What the model is told when a call needs the owner and HQ has no way to ask.
const UNREACHABLE: &str = "HQ could not open its database, so it cannot ask the owner, and this \
     call needs their yes. Nothing ran. Tell the owner HQ's database could not be opened and that \
     `hq doctor` on its machine says why.";

/// Why a call is asking, for the approval census. Not used to decide anything.
#[derive(Debug, Clone)]
pub struct AskedBecause {
    pub why: hq_db::owner_approvals::Why,
    /// The chat had read untrusted text when it asked.
    pub tainted: bool,
    /// The tool or source that tainted the chat, if any.
    pub taint_source: Option<String>,
}

impl Default for AskedBecause {
    fn default() -> Self {
        Self {
            why: hq_db::owner_approvals::Why::Unknown,
            tainted: false,
            taint_source: None,
        }
    }
}

/// The dedup-key prefix every request from chat `scope` starts with.
pub fn owner_approval_prefix(scope: &str) -> String {
    format!("{KEY_PREFIX}:{scope}:")
}

/// The chat a request's key belongs to: `owner-approval:<scope>:<tool>:<digest>`.
pub fn approval_scope(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(KEY_PREFIX)?.strip_prefix(':')?;
    rest.rsplitn(3, ':').nth(2)
}

impl OwnerApproval {
    /// The chat these approvals belong to (`web:<thread>`), set by the runtime.
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Whether the owner has already allowed this site for this chat or for every chat. A store
    /// that cannot be read means asking.
    pub fn site_allowed(&self, site: &str) -> bool {
        self.db
            .with_conn(|c| hq_db::fetch_sites::is_allowed(c, site, &self.scope))
            .unwrap_or_else(|e| {
                tracing::warn!(%e, "owner approval: reading allowed sites failed");
                false
            })
    }

    /// The folders the owner allowed for this chat that still exist and may still be named.
    pub fn folder_roots(&self) -> Vec<PathBuf> {
        let roots =
            hq_db::owner_folder_grants::live_roots(&self.db, &self.scope).unwrap_or_default();
        roots
            .into_iter()
            .filter_map(|r| super::folder_scope::grantable(std::path::Path::new(&r), None).ok())
            .collect()
    }

    /// Whether the owner's folder allow for this chat covers `tool` with `args`. A shell command
    /// is covered only where a sandbox exists to confine it; otherwise it asks as usual. A store
    /// that cannot be read covers nothing.
    pub fn folder_cover(&self, tool: &str, args: &Value) -> Option<FolderCover> {
        if !super::folder_scope::is_coverable(tool) {
            return None;
        }
        let roots = self.folder_roots();
        if roots.is_empty() {
            return None;
        }
        if tool == super::folder_scope::BASH_TOOL {
            // Probed without the network flag: if that works, so does the one with it.
            return crate::bash_sandbox::available_backend_for(false)
                .is_some()
                .then_some(FolderCover::Bash(roots));
        }
        super::folder_scope::file_call_root(tool, args, &roots).map(FolderCover::File)
    }

    /// Whether the owner allowed this kind of `host_run` command, on this computer, in this folder,
    /// for this chat. Only a workspace kind or a cloud command by its exact label can be allowed
    /// (`host_run::grantable_kind`); a store that cannot be read covers nothing.
    ///
    /// For `host_terminal` the kind is typing and the place is one terminal: what asks every time
    /// (`host_terminal::asks_every_time`) is never covered, and no standing rule exists.
    pub fn command_cover(&self, tool: &str, args: &Value) -> Option<CommandCover> {
        if tool == hq_tools::host_terminal::TOOL {
            let (host, terminal) = hq_tools::host_terminal::allow_place(args)?;
            return self
                .command_granted(&host, &terminal, hq_tools::host_terminal::KIND)
                .then(|| CommandCover {
                    host,
                    cwd: terminal,
                    kind: hq_tools::host_terminal::KIND.into(),
                    cloud: false,
                    rule: None,
                });
        }
        if tool != hq_tools::host_run::TOOL {
            return None;
        }
        let grantable = hq_tools::host_run::grantable_kind(args)?;
        let (kind, cloud) = (grantable.label, grantable.cloud);
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(|v| v.trim().to_string())
        };
        let (host, cwd) = (text("host")?, text("cwd")?);
        let granted = self.command_granted(&host, &cwd, &kind);
        // No chat allow: a standing rule for this exact kind, folder and computer may cover it
        // (`governance/approval_rules.rs` reads it; only the listed local kinds ever have one,
        // never a cloud command, and a store that cannot be read covers nothing).
        let rule = if granted || cloud {
            None
        } else {
            super::approval_rules::kind_rule_covering(&self.db, args)
        };
        (granted || rule.is_some()).then_some(CommandCover {
            host,
            cwd,
            kind,
            cloud,
            rule,
        })
    }

    fn command_granted(&self, host: &str, cwd: &str, kind: &str) -> bool {
        hq_db::owner_command_grants::allows(&self.db, &self.scope, host, cwd, kind).unwrap_or_else(
            |e| {
                tracing::warn!(%e, "owner approval: reading command allows failed");
                false
            },
        )
    }

    /// Whether this chat ran a cloud read or a cloud command allow, so a push of an `hq/` branch
    /// asks (the push tripwire). A store that cannot be read counts as tripped.
    pub fn push_tripped(&self) -> bool {
        hq_db::owner_push_tripwire::is_tripped(&self.db, &self.scope).unwrap_or_else(|e| {
            tracing::warn!(%e, "owner approval: reading the push tripwire failed");
            true
        })
    }

    /// Marks this chat for the push tripwire. It lasts as long as the chat's own taint record.
    pub fn trip_push(&self, source: &str) {
        if let Err(e) = hq_db::owner_push_tripwire::trip(&self.db, &self.scope, source) {
            tracing::warn!(%e, "owner approval: recording the push tripwire failed");
        }
    }

    /// Counts a call a command allow let through, for the chat's list.
    pub fn note_command_use(&self, cover: &CommandCover) {
        if let Some(rule) = &cover.rule {
            // A rule's use moves its end forward (until it is kept) and is counted for its list.
            super::approval_rules::note_kind_rule_use(&self.db, rule);
            return;
        }
        if let Err(e) = hq_db::owner_command_grants::record_use(
            &self.db,
            &self.scope,
            &cover.host,
            &cover.cwd,
            &cover.kind,
        ) {
            tracing::warn!(%e, "owner approval: counting a command allow use failed");
        }
    }

    /// Counts a call a folder allow let through, for the chat's list of folders.
    pub fn note_folder_use(&self, cover: &FolderCover) {
        let roots: &[PathBuf] = match cover {
            FolderCover::File(root) => std::slice::from_ref(root),
            FolderCover::Bash(roots) => roots,
        };
        for root in roots {
            if let Err(e) = hq_db::owner_folder_grants::record_use(
                &self.db,
                &self.scope,
                &root.to_string_lossy(),
            ) {
                tracing::warn!(%e, "owner approval: counting a folder allow use failed");
            }
        }
    }

    /// How many approval requests for commands and edits this chat has raised lately.
    pub fn recent_requests(&self) -> usize {
        hq_db::owner_folder_grants::recent_requests(
            &self.db,
            &self.prefix(),
            traits::names(Trait::Streak),
            STREAK_WINDOW_SECS,
        )
        .unwrap_or(0)
    }

    /// Whether `args` send to a session this chat itself drives: there the driver is the
    /// sender, so a tainted chat is not asked per send. A store that cannot be read means asking.
    pub fn drives_target(&self, args: &Value) -> bool {
        let Some(id) = args.get("session_id").and_then(Value::as_str) else {
            return false;
        };
        self.drives_session(id)
    }

    /// Whether the session `id` is one this chat itself drives.
    pub fn drives_session(&self, id: &str) -> bool {
        let thread = self
            .scope
            .strip_prefix(WEB_SCOPE_PREFIX)
            .unwrap_or(&self.scope);
        self.db
            .with_conn(|c| hq_db::harness_sessions_registry::get(c, id))
            .ok()
            .flatten()
            .is_some_and(|r| r.drive && r.owner_thread.as_deref() == Some(thread))
    }

    pub fn new(db: Arc<Database>, scope: impl Into<String>) -> Arc<Self> {
        Self::for_turn(db, scope, None)
    }

    /// Like [`Self::new`], for a turn whose question was spoken: each request quotes it.
    pub fn for_turn(
        db: Arc<Database>,
        scope: impl Into<String>,
        spoken: Option<&str>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            scope: scope.into(),
            spoken: spoken
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(str::to_string),
            rules_off: false,
            pending_rule: Default::default(),
            unreachable: false,
            #[cfg(test)]
            opened_for_test: Default::default(),
        })
    }

    /// For a chat whose HQ cannot open its own database: a call that needs the owner is refused
    /// with the reason, where running it unasked would be a rule quietly switched off. The empty
    /// in-memory store holds no grant, so nothing counts as already allowed.
    pub fn unreachable(scope: impl Into<String>) -> anyhow::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            db: Arc::new(Database::open_memory()?),
            scope: scope.into(),
            spoken: None,
            rules_off: true,
            pending_rule: Default::default(),
            unreachable: true,
            #[cfg(test)]
            opened_for_test: Default::default(),
        }))
    }

    /// The same chat's approvals for a sub-agent: its cards are the chat's, but no rule covers its
    /// calls and none is earned from its cards (`approval_rules.rs`).
    pub fn without_rules(&self) -> Arc<Self> {
        Arc::new(Self {
            db: self.db.clone(),
            scope: self.scope.clone(),
            spoken: self.spoken.clone(),
            rules_off: true,
            pending_rule: Default::default(),
            unreachable: self.unreachable,
            #[cfg(test)]
            opened_for_test: self.opened_for_test.clone(),
        })
    }

    pub(super) fn prefix(&self) -> String {
        owner_approval_prefix(&self.scope)
    }

    /// The request prefixes that share this chat's waiting cap, this chat's first. The main chat
    /// and the topic chats have one cap between them; any other chat has its own.
    pub(super) fn cap_prefixes(&self) -> anyhow::Result<Vec<String>> {
        let mut prefixes = vec![self.prefix()];
        let thread = self
            .scope
            .strip_prefix(WEB_SCOPE_PREFIX)
            .unwrap_or_default();
        let others = self.db.with_conn(|c| {
            if hq_db::chat::is_owner_thread(c, thread)? {
                hq_db::chat::owner_thread_ids(c)
            } else {
                Ok(Vec::new())
            }
        })?;
        prefixes.extend(
            others
                .iter()
                .filter(|t| t.as_str() != thread)
                .map(|t| owner_approval_prefix(&format!("{WEB_SCOPE_PREFIX}{t}"))),
        );
        Ok(prefixes)
    }

    /// Requests waiting against this chat's cap, raised since `since`.
    pub(super) fn waiting_since(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> anyhow::Result<i64> {
        let mut waiting = 0;
        for prefix in self.cap_prefixes()? {
            waiting += value_items::count_waiting_since_with_prefix(&self.db, &prefix, since)?;
        }
        Ok(waiting)
    }

    /// Retires one request at least `stale_minutes` old that counts against this chat's cap, this
    /// chat's own first. True if one was retired.
    fn retire_stale(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        stale_minutes: i64,
    ) -> anyhow::Result<bool> {
        let older_than = chrono::Utc::now() - chrono::Duration::minutes(stale_minutes);
        for prefix in self.cap_prefixes()? {
            if value_items::retire_oldest_waiting_since_with_prefix(
                &self.db, &prefix, since, older_than,
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// When a request made now lapses. One set aside while the owner is away gets its full time from
    /// the moment they are back.
    pub(super) fn lasts_until(&self) -> chrono::DateTime<chrono::Utc> {
        let from = self
            .walking_away()
            .and_then(|ends_at| chrono::DateTime::from_timestamp(ends_at, 0))
            .unwrap_or_else(chrono::Utc::now);
        from + chrono::Duration::hours(APPROVAL_TTL_HOURS)
    }

    /// Bound to the arguments and to any stored text the call acts on (a handoff's task text).
    pub(super) fn key(&self, tool: &str, args: &Value, stored: Option<&str>) -> String {
        let digest = hq_core::approval_key::args_digest(args);
        let digest = hq_tools::approval_note::bound_digest(&digest, stored);
        format!("{}{tool}:{digest}", self.prefix())
    }

    pub(super) fn stored_text(&self, tool: &str, args: &Value) -> Result<Option<String>, String> {
        hq_tools::approval_note::stored_text(&self.db, tool, args).map_err(|e| {
            // A call that names something HQ has not looked at says so, in words for the model.
            if let Some(refusal) = e.downcast_ref::<hq_tools::pr_merge::Refusal>() {
                return refusal.to_string();
            }
            tracing::warn!(%e, "owner approval: reading what the call acts on failed");
            lookup_failed()
        })
    }

    /// `None` when the call may run now; otherwise the text the model gets instead.
    pub async fn check(&self, tool: &str, args: &Value) -> Option<String> {
        self.check_asked(tool, args, AskedBecause::default()).await
    }

    /// [`Self::check`], recording why the call asks and whether the chat had read untrusted text.
    pub async fn check_asked(
        &self,
        tool: &str,
        args: &Value,
        because: AskedBecause,
    ) -> Option<String> {
        self.check_asked_noted(tool, args, because, None).await
    }

    /// [`Self::check_asked`] with one line of the policy's own at the top of the card, for a call
    /// a rule would have refused outright and the owner may still say yes to.
    pub async fn check_asked_noted(
        &self,
        tool: &str,
        args: &Value,
        because: AskedBecause,
        why_here: Option<&str>,
    ) -> Option<String> {
        // Nobody answers while the owner is away, so the turn does not stand still for it.
        let limit = if self.walking_away().is_some() {
            Duration::ZERO
        } else {
            APPROVAL_WAIT
        };
        self.check_within(tool, args, because, why_here, limit)
            .await
    }

    /// [`Self::check_asked_noted`] that leaves the card on the owner's list and goes on at once.
    pub async fn check_without_waiting(
        &self,
        tool: &str,
        args: &Value,
        because: AskedBecause,
        why_here: Option<&str>,
    ) -> Option<String> {
        self.check_within(tool, args, because, why_here, Duration::ZERO)
            .await
    }

    async fn check_within(
        &self,
        tool: &str,
        args: &Value,
        because: AskedBecause,
        why_here: Option<&str>,
        limit: Duration,
    ) -> Option<String> {
        if self.unreachable {
            return Some(UNREACHABLE.into());
        }
        let stored = match self.stored_text(tool, args) {
            Ok(stored) => stored,
            Err(stop) => return Some(stop),
        };
        let key = self.key(tool, args, stored.as_deref());
        match self.gate(tool, &key) {
            Gate::Run => {
                return super::parked::recheck(self, &key, because.tainted)
                    .or_else(|| self.unchanged(tool, args, stored.as_deref()));
            }
            Gate::Stop(text) => return Some(text),
            Gate::Ask => {
                // The chat's slot first, before any card exists (the bound on parked calls).
                if let Err(refused) =
                    super::parked::reserve(self, tool, args, &key, because.tainted)
                {
                    return Some(refused);
                }
                if let Err(refused) = self.ask(
                    tool,
                    args,
                    &key,
                    stored.as_deref(),
                    because.clone(),
                    why_here,
                ) {
                    super::parked::unreserve(self, &key);
                    return Some(refused);
                }
            }
            Gate::Wait => {}
        }
        let waited = self
            .wait_with(tool, args, &key, because.clone(), limit, APPROVAL_POLL)
            .await;
        // Parked, the slot is a parked row; answered inside the wait, it goes back.
        super::parked::unreserve(self, &key);
        match waited {
            None => super::parked::recheck(self, &key, because.tainted)
                .or_else(|| self.unchanged(tool, args, stored.as_deref())),
            waiting => waiting,
        }
    }

    /// Puts one call to the owner on a card now, with no model turn behind it, and parks it so the
    /// owner's answer starts the same resume turn a parked call gets. Nothing waits and nothing
    /// runs: the approval still has to be spent by the call being made again, exactly as shown.
    ///
    /// For HQ's own code to raise a question it already has the facts for (a green pull request
    /// that is ready to merge). A card for the same call that is still waiting, already approved
    /// or already declined is left alone and reported, so asking twice never makes two cards.
    /// Only a chat that can be resumed (`web:<thread>`) takes one.
    pub fn raise_parked(&self, tool: &str, args: &Value) -> Result<Raised, String> {
        self.raise_parked_as(tool, args, false)
    }

    /// [`Self::raise_parked`] for a turn that had read outside text (`tainted`): the parked call
    /// then says so, so the owner's yes is not voided because the chat it resumes in is tainted too.
    pub fn raise_parked_as(
        &self,
        tool: &str,
        args: &Value,
        tainted: bool,
    ) -> Result<Raised, String> {
        if !self.scope.starts_with(WEB_SCOPE_PREFIX) || self.scope == "web:new" {
            return Err(
                "this chat cannot be resumed, so a card made for it would never run".into(),
            );
        }
        let stored = self.stored_text(tool, args)?;
        let key = self.key(tool, args, stored.as_deref());
        // Read without spending: an approval already given is the owner's, not ours to use.
        match value_items::is_signed_approval(&self.db, &key) {
            Ok(true) => return Ok(Raised::Answered),
            Ok(false) => {}
            Err(_) => return Err(lookup_failed()),
        }
        let latest =
            value_items::latest_engagement_by_dedup(&self.db, &key).map_err(|_| lookup_failed())?;
        match RequestState::from_latest(latest, chrono::Utc::now()) {
            RequestState::Wait => return Ok(Raised::Waiting),
            RequestState::Declined => return Ok(Raised::Answered),
            RequestState::Ask => {}
        }
        let because = AskedBecause {
            why: hq_db::owner_approvals::Why::Policy,
            ..AskedBecause::default()
        };
        super::parked::reserve(self, tool, args, &key, tainted)?;
        if let Err(refused) = self.ask(tool, args, &key, stored.as_deref(), because, None) {
            super::parked::unreserve(self, &key);
            return Err(refused);
        }
        if super::parked::park(self, tool, args, &key, tainted).is_none() {
            super::parked::unreserve(self, &key);
            return Err(
                "this chat cannot be resumed, so a card made for it would never run".into(),
            );
        }
        Ok(Raised::Asked)
    }

    /// An approval covers the stored text the owner saw; a call whose text changed since then
    /// does not run on it.
    fn unchanged(&self, tool: &str, args: &Value, approved: Option<&str>) -> Option<String> {
        match self.stored_text(tool, args) {
            Ok(now) if now.as_deref() == approved => None,
            Ok(_) if tool == hq_tools::pr_merge::TOOL => Some(
                "HQ read the pull requests again after the owner approved, so the approval no \
                 longer matches what it read. Nothing merged. Call pr_merge again to ask the owner \
                 about them as they are now."
                    .into(),
            ),
            Ok(_) if tool == hq_tools::kibiina_circle::TOOL => Some(
                "What HQ sees of the circle changed after the owner approved, so nothing was \
                 changed. Make the same call again to ask the owner about it as it is now."
                    .into(),
            ),
            Ok(_) => Some(format!(
                "The task this {tool} call works on changed after the owner approved it, so \
                 nothing ran. Make the same call again to ask the owner about the task as it is now."
            )),
            Err(stop) => Some(stop),
        }
    }

    /// Where this exact call's approval stands, spending it when it is there. A store that
    /// cannot be read stops the call.
    fn gate(&self, tool: &str, key: &str) -> Gate {
        match value_items::approval_gate(&self.db, key) {
            Ok(ApprovalGate::Run) => Gate::Run,
            Ok(ApprovalGate::Pending(RequestState::Declined)) => Gate::Stop(declined(tool)),
            Ok(ApprovalGate::Pending(RequestState::Ask)) => Gate::Ask,
            Ok(ApprovalGate::Pending(RequestState::Wait)) => Gate::Wait,
            Err(e) => {
                tracing::warn!(%e, "owner approval: reading the inbox failed");
                Gate::Stop(lookup_failed())
            }
        }
    }

    fn ask(
        &self,
        tool: &str,
        args: &Value,
        key: &str,
        stored: Option<&str>,
        because: AskedBecause,
        why_here: Option<&str>,
    ) -> Result<(), String> {
        let since = chrono::Utc::now() - chrono::Duration::hours(WAITING_COUNT_HOURS);
        let waiting = self.waiting_since(since).map_err(|_| lookup_failed())?;
        // A card left waiting a while is stale: the model has moved on to another wording, and the
        // owner should find the newest five, not be told to answer them before anything else can
        // be asked. Only a tight loop (every card minutes old) still reaches the refusal.
        let replaced = waiting >= MAX_WAITING_APPROVALS
            && self
                .retire_stale(since, STALE_CARD_MINUTES)
                .map_err(|_| lookup_failed())?;
        if waiting >= MAX_WAITING_APPROVALS && !replaced {
            return Err(format!(
                "{MAX_WAITING_APPROVALS} approval requests from this chat are already waiting for \
                 the owner. Wait for them to answer before asking for more."
            ));
        }
        let held = without_runtime_keys(args);
        let shown = serde_json::to_string_pretty(&held).unwrap_or_default();
        let stored_chars = stored.map_or(0, |s| s.chars().count());
        if shown.chars().count() + stored_chars > hq_tools::request_view::card_limit(tool, &held) {
            return Err(format!(
                "This {tool} call is too large for the owner to review in a message, so it cannot \
                 be approved. Split it into smaller calls."
            ));
        }
        // A chat that read outside text says so first on a card that widens a helper's reach.
        // A helper start after outside text: the launch in full (harness, folder, repository,
        // policy and the prompt as it will be typed). The taint line above it is `why_here`.
        let taint = (hq_tools::harness_session::tainted_launch::applies(tool)
            && (because.tainted
                || hq_tools::harness_session::tainted_launch::from_tainted_task(
                    &self.db, tool, &held,
                )))
        .then(|| hq_tools::harness_session::tainted_launch::describe(tool, &held));
        let taint = taint.or_else(|| {
            (because.tainted
                && hq_tools::my_tool::is_register(&held)
                && tool == hq_tools::my_tool::TOOL)
                .then(|| hq_tools::my_tool::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::host_run::TOOL)
                .then(|| hq_tools::host_run::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::host_terminal::TOOL)
                .then(|| hq_tools::host_terminal::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::host_file::TOOL)
                .then(|| hq_tools::host_file::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::desktop_mod::TOOL)
                .then(|| hq_tools::desktop_mod::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted
                && tool == hq_tools::e2e::TOOL
                && !hq_tools::e2e::tries_a_page_file(&held))
            .then(|| hq_tools::e2e::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted
                && tool == hq_tools::browser::TOOL
                && hq_tools::browser::sign_in::types_a_login(&held))
            .then(|| hq_tools::browser::sign_in::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::computer_screen::TOOL)
                .then(|| hq_tools::computer_screen::TAINT_NOTE.to_string())
        });
        let taint = taint.or_else(|| {
            (because.tainted && tool == hq_tools::phone_adb::TOOL)
                .then(|| hq_tools::phone_adb::TAINT_NOTE.to_string())
        });
        let note = why_here
            .map(str::to_string)
            .into_iter()
            .chain(taint)
            .chain(hq_tools::approval_note::for_call(tool, &held))
            .chain(stored.map(|s| hq_tools::approval_note::stored_note_for(tool, s)))
            .map(|n| format!("{n}\n\n"))
            .collect::<String>();
        let mut item = ValueItem::new(
            SOURCE,
            ValueKind::ActionNeeded,
            hq_tools::approval_note::title_for(tool, &held)
                .unwrap_or_else(|| format!("HQ wants to run {tool}")),
            // The text the owner decides by: nothing in it may be there without showing.
            hq_core::text::show_hidden(&format!(
                "{}Your chat with HQ asks to run {tool} with exactly these arguments:\n\n{shown}\n\n\
                 {note}{}",
                self.spoken
                    .as_ref()
                    .map(|q| format!("You said: \u{201c}{q}\u{201d}\n\n"))
                    .unwrap_or_default(),
                hq_tools::approval_note::closing(tool)
            )),
        )
        .with_dedup_key(key.to_string())
        .owner_only(true);
        item.expires_at = Some(self.lasts_until());
        let call = hq_db::approval_requests::HeldCall {
            tool,
            args: &held,
            why: because.why,
            tainted: because.tainted,
            taint_source: because.taint_source.as_deref(),
        };
        let filed = hq_db::approval_requests::file_call(&self.db, &item, &call)
            .map_err(|_| lookup_failed())?;
        // Another turn asked for the very same call a moment ago: its card is the one that counts.
        if filed == hq_db::approval_requests::Filed::New {
            self.bind_candidate(key, &item.id);
        }
        Ok(())
    }

    /// Waits up to `limit`, reading the request every `poll` and at once whenever an answer rings the bell.
    async fn wait_with(
        &self,
        tool: &str,
        args: &Value,
        key: &str,
        because: AskedBecause,
        limit: Duration,
        poll: Duration,
    ) -> Option<String> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            // Listening before reading: an answer that lands between the read and the sleep still wakes this wait.
            let bell = ANSWER_BELL.notified();
            tokio::pin!(bell);
            bell.as_mut().enable();
            match self.gate(tool, key) {
                Gate::Run => return None,
                Gate::Stop(text) => return Some(text),
                Gate::Ask | Gate::Wait => {}
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break;
            }
            tokio::select! {
                () = &mut bell => {}
                () = tokio::time::sleep(poll.min(left)) => {}
            }
        }
        let away = self.walking_away().is_some();
        let mut text = super::parked::park(self, tool, args, key, because.tainted).unwrap_or_else(|| {
            format!(
                "Waiting for the owner to approve this {tool} call (sent to their HQ inbox). Tell \
                 them what you want to run and why. Once they say it is approved, make exactly the \
                 same call again; any change to the arguments needs a new approval."
            )
        });
        if away {
            return Some(super::parked::set_aside_text(tool));
        }
        let requests = self.recent_requests();
        if requests >= STREAK_NUDGE_AT && traits::has(tool, Trait::Streak) {
            text.push_str(&streak_hint(requests));
        }
        Some(text)
    }
}

/// What the model is told once a chat has needed several approvals in a row.
fn streak_hint(requests: usize) -> String {
    format!(
        "\n\nThis chat has needed {requests} approvals for commands and edits lately. Say so to \
         the owner and offer two ways out: they can allow this folder for the chat from the \
         approval card (commands and edits there then run without asking, for eight hours), or you \
         can hand the job to a helper with harness_session_spawn, which works without one approval \
         per command. For a job with many steps, offer the helper before the next call."
    )
}

/// What [`OwnerApproval::raise_parked`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raised {
    /// A new card is waiting for the owner.
    Asked,
    /// The same call already has a card waiting.
    Waiting,
    /// The owner already answered this exact call (approved and not yet used, or declined).
    Answered,
}

enum Gate {
    Run,
    Stop(String),
    Ask,
    Wait,
}

pub(super) fn without_runtime_keys(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !k.starts_with(hq_core::approval_key::RUNTIME_ARG_PREFIX))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn declined(tool: &str) -> String {
    format!(
        "The owner declined this exact {tool} call. Do not retry it with the same arguments; ask \
         them what they want instead."
    )
}

fn lookup_failed() -> String {
    "HQ could not check the owner's approvals just now; nothing ran. Try again shortly.".into()
}

#[cfg(test)]
#[path = "owner_approval_tests.rs"]
mod tests;
