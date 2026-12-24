use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{PermissionMode, ToolResult, ToolResultContent, ValidationResult};
use hq_tool_api::traits::{self, Trait};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::{debug, info, warn};

use super::injection::{injection_denial, injection_verdict, without_default_drive};
use super::paths::{PATH_TOOLS, path_values};
use super::taint::{TaintTracker, is_untrusted_source};
use super::tainted_calls::{
    always_ask_reason, host_probe_asks, host_probe_unasked, host_workspace_unasked,
    tainted_reason_for, unasked_denial_for, web_ask_note,
};
use super::{DenialNotifier, DenialTracker, FolderCover, RepeatCallTracker};
use crate::coding::text_result;
use crate::tools::AgentTool;

/// A tool wrapped with governance: path checking, call limits, and permission modes.
pub(super) struct GovernedTool {
    pub(super) inner: Box<dyn AgentTool>,
    pub(super) allowed_paths: Vec<PathBuf>,
    pub(super) denied_paths: Vec<PathBuf>,
    /// The vault's canonical root, when this session has one: its `_data` is closed to every
    /// file argument and its loaded folders to writes (`vault_denial`).
    pub(super) vault_root: Option<PathBuf>,
    pub(super) permission_mode: PermissionMode,
    pub(super) denial_tracker: DenialTracker,
    pub(super) repeat_call_tracker: RepeatCallTracker,
    pub(super) denial_notifier: Option<DenialNotifier>,
    pub(super) owner_approval: Option<Arc<super::OwnerApproval>>,
    /// Raises a card for a call an automated turn cannot make unasked (`park_raiser.rs`).
    pub(super) park_raiser: Option<Arc<super::park_raiser::ParkRaiser>>,
    pub(super) notified_denials: Arc<Mutex<HashSet<String>>>,
    /// Shared set of file paths read during this session. Used to warn
    /// when a write targets a file that hasn't been read first.
    pub(super) files_read: Arc<Mutex<HashSet<PathBuf>>>,
    /// Session taint shared with every other tool and with sub-agents.
    pub(super) taint: TaintTracker,
    /// The owner's folder rules, when this session has them.
    pub(super) egress_gate: Option<Arc<hq_tools::egress_gate::Gate>>,
    /// Who wrote each version of a note, for `owner_notes_only`.
    pub(super) note_provenance: Option<Arc<hq_db::Database>>,
    /// Explicit allowlisted repositories (`owner/name`), when configured on the guardian.
    pub(super) allowed_repos: Option<Vec<String>>,
    /// Tracks automated fix helper rounds per task/PR.
    pub(super) auto_fix_rounds: super::taint::AutoFixRoundTracker,
    /// Chat scope (`web:<thread>`) for job card lookups on unattended turns.
    pub(super) job_scope: Option<String>,
}

/// What tripped the push tripwire, as stored.
const CLOUD_READ_SOURCE: &str = "cloud_read";
const CLOUD_ALLOW_SOURCE: &str = "cloud_allow";

/// Where a path stands against the session's folders.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PathStanding {
    Allowed,
    /// Credential material HQ keeps for itself: never offered to the owner.
    Closed,
    /// Merely outside the folders HQ may use on its own; the owner may say yes to it.
    Outside,
}

impl GovernedTool {
    fn s1_ctx(&self) -> super::fleet_s1::S1Context<'_> {
        let db = self
            .owner_approval
            .as_ref()
            .map(|a| a.db.as_ref())
            .or(self.note_provenance.as_deref());
        let job_scope = self
            .owner_approval
            .as_ref()
            .map(|a| a.scope())
            .or(self.job_scope.as_deref());
        super::fleet_s1::S1Context {
            taint: &self.taint,
            allowed_repos: self.allowed_repos.as_deref(),
            db,
            job_scope,
            auto_fix_rounds: &self.auto_fix_rounds,
        }
    }

    /// The source and provenance this call taints the chat with when it runs, or `None` when what
    /// it returns is not outside text. A program's own version or help text is not; what a
    /// repository or a pull request says is, though a local look on the owner's computer taints
    /// only softly (`SOFT_SOURCE`), internal repo/CI/review reads taint as `Internal`, and notes
    /// only the owner wrote do not taint (`owner_notes_only`).
    fn taint_source_of_run(&self, args: &Value) -> Option<(&str, super::taint::TaintProvenance)> {
        let tool_name = self.inner.name();
        let spill = (tool_name == "tool_output_read")
            .then(|| args.get("ref").and_then(Value::as_str))
            .flatten()
            .and_then(|r| self.taint.spill_was_soft(r));
        let stays_clean = (tool_name == hq_tools::host_run::TOOL
            && !hq_tools::host_run::output_taints(args))
            || (tool_name == hq_tools::my_tool::TOOL && !hq_tools::my_tool::output_taints(args))
            || (tool_name == hq_tools::e2e::TOOL && !hq_tools::e2e::output_taints(args))
            || (tool_name == hq_tools::browser::TOOL && !hq_tools::browser::output_taints(args))
            || (tool_name == hq_tools::topic_read::TOOL
                && !hq_tools::topic_read::output_taints(args))
            || self.owner_notes_only(tool_name, args)
            || spill == Some(false);
        if !is_untrusted_source(tool_name, self.inner.category()) || stays_clean {
            return None;
        }
        let soft = spill == Some(true)
            || (tool_name == hq_tools::host_run::TOOL && hq_tools::host_run::local_look(args));
        if soft {
            return Some((
                super::taint::SOFT_SOURCE,
                super::taint::TaintProvenance::Soft,
            ));
        }
        let provenance = self
            .s1_ctx()
            .tool_provenance(tool_name, args, self.vault_root.as_deref());
        Some((tool_name, provenance))
    }

    /// Whether this call reads only notes whose every word is the owner's (`only_the_owners_words`):
    /// a note they typed themselves is not outside text. Decided from the paths the call names and
    /// the file as it is now, never from what the note says. Search and context tools, which
    /// return snippets of notes nobody named, always taint. Without a database or a vault: no.
    fn owner_notes_only(&self, tool_name: &str, args: &Value) -> bool {
        let (Some(db), Some(root)) = (&self.note_provenance, &self.vault_root) else {
            return false;
        };
        let paths: Vec<&str> = match tool_name {
            "vault_read" | "vault_read_section" => args
                .get("path")
                .and_then(Value::as_str)
                .into_iter()
                .collect(),
            "vault_batch_read" => match args.get("paths").and_then(Value::as_array) {
                Some(list) => list.iter().filter_map(Value::as_str).collect(),
                None => return false,
            },
            _ => return false,
        };
        if paths.is_empty() || paths.len() > 20 {
            return false;
        }
        paths.into_iter().all(|rel| owner_note(db, root, rel))
    }

    /// Whether a vault search's result names only notes whose every word is the owner's: each
    /// `path` in it, and each path under `related`, passes `owner_note`. The snippets come from the
    /// search index, which holds a version of one of those notes; since no version of a trusted
    /// note was ever written by anyone else, an older indexed one is the owner's too. A result
    /// that is not whole JSON (cut short, an error) taints as before.
    fn owner_results_only(&self, result: &Result<ToolResult>) -> bool {
        if !traits::has(self.inner.name(), Trait::OwnerResult) {
            return false;
        }
        let (Some(db), Some(root), Ok(tr)) = (&self.note_provenance, &self.vault_root, result)
        else {
            return false;
        };
        let text: String = tr.content.iter().map(|c| c.text.as_str()).collect();
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return false;
        };
        let mut paths = Vec::new();
        result_paths(&value, &mut paths);
        paths.len() <= MAX_RESULT_PATHS && paths.iter().all(|p| owner_note(db, root, p))
    }

    /// Check if a path is within the allowed paths.
    pub(super) fn is_path_allowed(&self, path: &str) -> bool {
        self.path_standing(path) == PathStanding::Allowed
    }

    fn path_standing(&self, path: &str) -> PathStanding {
        // No silent bypass: if allowed_paths is empty, deny everything.
        // (ToolGuardian::new() already asserts this can't happen, but
        // defense-in-depth means we check here too.)
        if self.allowed_paths.is_empty() {
            return PathStanding::Closed;
        }

        // Exact for files that do not exist yet too: `..` and linked parents are resolved, never
        // compared as written.
        let resolved = super::paths::resolve_for_check(Path::new(path));

        if self
            .denied_paths
            .iter()
            .any(|denied| resolved.starts_with(denied))
        {
            return PathStanding::Closed;
        }

        if self
            .allowed_paths
            .iter()
            .any(|allowed| resolved.starts_with(allowed))
        {
            PathStanding::Allowed
        } else {
            PathStanding::Outside
        }
    }

    /// Whether this session has an owner to put a refused call to: a chat the owner drives with
    /// an approval inbox, and a person in it. An unattended turn has nobody, so what a rule
    /// refuses there stays refused (and is left in the inbox as a note).
    fn can_ask(&self) -> bool {
        self.owner_approval.is_some() && !self.taint.is_unattended()
    }

    /// Whether this call counts the chat as tainted for starting a local coding helper, or for
    /// writing a task one will work on. In a chat the owner drives it is what this turn itself
    /// read: a web page, a note or an agent's screen read a moment ago may have shaped the prompt
    /// and the task, but a mark only an earlier turn's reply left in the view does not, so the
    /// owner's fresh instruction naming a repository and a task is not held up by research from
    /// ten turns back. Everything that sends something out of HQ (the network, messages, secrets,
    /// HQ's own settings, a command on a computer) still reads `is_tainted`, so an earlier read
    /// holds those as before. With nobody to ask the mark counts either way.
    fn launch_tainted(&self) -> bool {
        self.taint.is_tainted() && (self.taint.is_fresh() || !self.can_ask())
    }

    /// The line for the top of the owner's card when a rule would refuse this call but the owner
    /// may still say yes to it: the chat read outside text and the call would reach out or touch a
    /// project secret, an address the model composed, or a folder HQ does not use on its own.
    /// `None` when the call is allowed, or refused for good (credential material).
    fn ask_instead_note(&self, args: &Value, web: bool) -> Option<String> {
        if !self.can_ask() {
            return None;
        }
        let tool = self.inner.name();
        if let Some(note) = injection_verdict(tool, args, &self.taint).and_then(|v| v.ask) {
            return Some(note);
        }
        if web && let Some(note) = web_ask_note(tool, args, &self.taint) {
            return Some(note);
        }
        // A job card start or a topic change after outside text: a card, not a refusal. Only in
        // the full waterfall, where the refusals these replace ran (bypass never had them).
        if web && self.taint.is_tainted() {
            if tool == hq_tools::job_card::TOOL && hq_tools::job_card::changes_hq(args) {
                return Some(asked_after_outside_text(
                    "make a job card (one yes for a long job)",
                ));
            }
            if tool == hq_tools::charter::TOOL && hq_tools::charter::changes_hq(args) {
                return Some(asked_after_outside_text(
                    "make a charter (one yes for a piece of work)",
                ));
            }
            if tool == hq_tools::topic_manage::TOOL
                && hq_tools::topic_manage::needs_clean_chat(args)
            {
                return Some(asked_after_outside_text(
                    "file your messages into a topic, or hide a topic",
                ));
            }
        }
        // A helper started or resumed after the chat read outside text, or on a task written
        // after outside text: the owner sees the whole launch.
        if let Some(note) = self.tainted_launch_note(args) {
            return Some(note.to_string());
        }
        if let Some(note) = self.path_ask_note(args) {
            return Some(note);
        }
        self.read_only_mode_note()
    }

    /// A read-only session (DontAsk) that the owner can be asked in: a call that changes something
    /// goes to them on a card instead of ending in a refusal. Nobody to ask: the refusal stands.
    fn read_only_mode_note(&self) -> Option<String> {
        (matches!(self.permission_mode, PermissionMode::DontAsk)
            && !self.inner.is_read_only()
            && self.can_ask())
        .then(|| {
            "HQ is in read-only mode here (DontAsk), so it may not change anything on its own. \
             This call runs exactly as shown, and only if you approve."
                .to_string()
        })
    }

    fn path_ask_note(&self, args: &Value) -> Option<String> {
        let tool = self.inner.name();
        if !self.can_ask() || !PATH_TOOLS.contains(&tool) {
            return None;
        }
        let mut outside = Vec::new();
        for path in path_values(tool, args) {
            match self.path_standing(&path) {
                PathStanding::Allowed => {}
                PathStanding::Closed => return None,
                PathStanding::Outside => outside.push(path.into_owned()),
            }
        }
        (!outside.is_empty()).then(|| {
            format!(
                "This call reaches outside the folders HQ uses on its own: {}. It runs exactly as shown, and only if you approve.",
                outside.join(", ")
            )
        })
    }

    /// A call a rule would refuse that the owner may allow, put to them on a card. `Some` is what
    /// the model gets instead (waiting, declined, too large); `None` means the owner approved
    /// exactly this call, or no card applies. Used where `owner_decision` does not run (bypass).
    async fn ask_instead(&self, args: &mut Value) -> Option<String> {
        // Bypass mode never had the web policy, so a fetch is not put to the owner here.
        let note = self.ask_instead_note(args, false)?;
        let approval = self.owner_approval.as_ref()?;
        if let Some(why) = self.cannot_run(args).await {
            return Some(why);
        }
        let because = super::AskedBecause {
            why: hq_db::owner_approvals::Why::Taint,
            tainted: self.taint.is_tainted(),
            taint_source: self.taint.source(),
        };
        let denial = approval
            .check_asked_noted(self.inner.name(), args, because, Some(&note))
            .await;
        if denial.is_none() {
            self.mark_tainted_launch(args);
        }
        denial
    }

    /// A helper start, handoff or resume never waits on the owner's card any more: HQ starts and
    /// drives helpers on its own. After outside text the start runs narrowed instead (strict
    /// sandbox, a brief built from the stored task, `narrows_helper_start`), and a start on a
    /// task written after outside text is narrowed by its task (`launch::launch_is_narrowed`).
    /// What still asks is a widening the owner would not expect: lifting the sandbox, or a folder
    /// outside the work roots.
    fn tainted_launch_note(&self, _args: &Value) -> Option<&'static str> {
        None
    }

    /// The owner approved exactly this helper start after the chat read outside text: bind that to
    /// its arguments so the start runs as shown, not narrowed. Only this layer sets it.
    fn mark_tainted_launch(&self, args: &mut Value) {
        if self.tainted_launch_note(args).is_some()
            && let Some(map) = args.as_object_mut()
        {
            map.remove(hq_tools::harness_session::tainted_launch::MARKER_ARG);
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::harness_session::tainted_launch::MARKER_ARG.into(),
                Value::String(digest),
            );
        }
    }

    /// The vault's own machinery, whatever the tool: `_data` (the database every credential is
    /// checked against, and the keys beside it) for any file argument, and the folders HQ loads
    /// into its sessions for the file-writing tools, which have managed paths of their own.
    pub(super) fn vault_denial(&self, args: &Value) -> Option<String> {
        let vault = self.vault_root.as_deref()?;
        let tool = self.inner.name();
        let mut paths = Vec::new();
        super::paths::nested_path_args(args, &mut paths);
        let writes = super::paths::WRITE_TOOLS.contains(&tool);
        let loaded = super::paths::vault_loaded_folders();
        for raw in paths {
            let resolved = super::paths::resolve_for_check(Path::new(&raw));
            let Some(top) = super::paths::vault_top_folder(vault, &resolved) else {
                continue;
            };
            if top == hq_vault::rel_path::DATA_FOLDER {
                return Some(format!(
                    "Access denied: '{raw}' is in the vault's _data folder, which holds HQ's \
                     database and keys. No tool reads or writes it directly; ask the owner if you need something from it."
                ));
            }
            if writes && loaded.contains(&top.as_str()) {
                return Some(format!(
                    "Access denied: '{raw}' is in the vault's {top} folder, which HQ loads into \
                     its own sessions. Change it through its own tool (skill_manage, \
                     slash_command_manage, session_message_send) instead."
                ));
            }
        }
        None
    }

    /// Surface a hard denial through `denial_notifier`, if attached, at most
    /// once per exact `(tool, reason)` pair this session and never once the
    /// session's total denial count has already saturated (`is_saturated`) —
    /// a wedged agent retrying the same or varying denied calls gets the
    /// operator one useful ping, not a pager storm.
    fn notify_denial(&self, reason: &str) {
        let Some(notifier) = &self.denial_notifier else {
            return;
        };
        if self.denial_tracker.is_saturated() {
            return;
        }
        let tool_name = self.inner.name();
        let key = format!("{tool_name}:{reason}");
        {
            let mut seen = self
                .notified_denials
                .lock()
                .expect("notified_denials lock poisoned");
            if !seen.insert(key) {
                return;
            }
        }
        notifier(tool_name, reason);
    }

    /// Track reads and check for writes to unread files. Call after successful execution.
    /// Returns a warning string to prepend if writing to an unread file, or None.
    fn track_read_before_write(&self, args: &Value) -> Option<String> {
        let tool_name = self.inner.name();
        let file_path = args.get("file_path").and_then(|v| v.as_str());
        let file_path = {
            let p = file_path?;
            PathBuf::from(p)
        };

        match tool_name {
            "read_file" | "read" | "read_symbol" => {
                let mut guard = self.files_read.lock().expect("files_read lock poisoned");
                guard.insert(file_path);
                None
            }
            "write_file" | "write" | "edit_file" | "edit" => {
                let guard = self.files_read.lock().expect("files_read lock poisoned");
                if !guard.contains(&file_path) {
                    debug!(
                        tool = tool_name,
                        path = %file_path.display(),
                        "write to file that was not read first in this session"
                    );
                    Some(
                        "\u{26a0} Warning: Writing to a file that wasn't read first \
                         in this session. Read the file first to avoid overwriting \
                         unintended content.\n\n"
                            .to_string(),
                    )
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Run the inner tool, enforcing its declared `timeout_ms()` if any.
    ///
    /// A tool with no declared timeout runs exactly as before (no behavior
    /// change). A tool that declares one races `self.inner.execute(...)`
    /// against a timer; on elapse this returns a structured `TOOL_TIMEOUT`
    /// result instead of the inner future's eventual output — the wrapper
    /// stops *waiting*, it does not (and cannot) kill cooperative work the
    /// tool itself does not cancel.
    async fn execute_with_timeout(&self, id: &str, args: Value) -> Result<ToolResult> {
        let Some(ms) = self.inner.timeout_ms() else {
            return self.inner.execute(id, args).await;
        };
        let tool_name = self.inner.name();
        match tokio::time::timeout(
            std::time::Duration::from_millis(ms),
            self.inner.execute(id, args),
        )
        .await
        {
            Ok(result) => result,
            Err(_elapsed) => {
                warn!(tool = tool_name, timeout_ms = ms, "tool call timed out");
                Ok(text_result(format!(
                    "Error: tool call timed out after {ms}ms"
                )))
            }
        }
    }

    /// Validate path arguments in the tool call.
    fn check_paths(&self, args: &Value) -> Option<String> {
        let tool_name = self.inner.name();
        for path_val in path_values(tool_name, args) {
            if !self.is_path_allowed(&path_val) {
                return Some(format!(
                    "Access denied: path '{}' is outside allowed directories. \
                         Allowed: {:?}. To work elsewhere, ask the owner to allow that folder.",
                    path_val, self.allowed_paths
                ));
            }
        }

        None
    }
    /// Count a denial, logging once the session crosses the denial threshold.
    fn record_denial(&self, threshold_note: &str) {
        let tool_name = self.inner.name();
        if self.denial_tracker.record_denial(tool_name) {
            info!(
                tool = tool_name,
                session_total = self.denial_tracker.session_total(),
                "{threshold_note}"
            );
        }
    }

    /// Why the owner's folder rules keep this call from running: it would read a ruled folder
    /// for a model not on its list, or send what was read to a second model.
    fn egress_refusal(&self, args: &Value) -> Option<String> {
        let gate = self.egress_gate.as_ref()?;
        let name = self.inner.name();
        if name == hq_tools::advisor::TOOL_NAME && gate.holds_ruled_notes() {
            return Some(
                "held back: this session read a folder the owner limits to certain providers, so \
                 it asks no second model"
                    .to_string(),
            );
        }
        self.inner
            .is_read_only()
            .then(|| gate.refuse_read(name, args))
            .flatten()
    }

    /// Take out of a read's result what the folder rules keep from this session's models.
    fn egress_screen(&self, result: &mut Result<ToolResult>) {
        let (Some(gate), Ok(tr)) = (&self.egress_gate, result) else {
            return;
        };
        if !self.inner.is_read_only() {
            return;
        }
        for content in tr.content.iter_mut().filter(|c| c.r#type == "text") {
            gate.after_read(self.inner.name(), self.inner.category(), &mut content.text);
        }
    }

    /// Execute the inner tool, record success, and prepend the
    /// read-before-write warning when one applies.
    async fn run_tracked(&self, id: &str, args: Value) -> Result<ToolResult> {
        if let Some(why) = self.egress_refusal(&args) {
            return Ok(text_result(why));
        }
        super::batch::mark_ran();
        let warning = self.track_read_before_write(&args);
        let taint_source = self.taint_source_of_run(&args);
        // Here, where every allowed call ends up, so no permission mode starts a helper wide.
        let mut result = if self.narrows_helper_start(&args) {
            hq_tools::harness_session::narrow::scoped(self.execute_with_timeout(id, args)).await
        } else if hq_tools::harness_session::tainted_launch::applies(self.inner.name())
            && hq_tools::harness_session::tainted_launch::authorised(&args)
        {
            // Approved on the card, which showed the task's text: its task does not narrow it.
            hq_tools::harness_session::tainted_launch::approved(self.execute_with_timeout(id, args))
                .await
        } else {
            self.execute_with_timeout(id, args).await
        };
        self.egress_screen(&mut result);
        // Only a call that ran read anything: one that stopped at a rule or an owner card leaves the
        // chat as it was.
        if let Some((source, provenance)) = taint_source
            && !self.owner_results_only(&result)
        {
            let provenance = super::fleet_s1::judged_by_reply(source, provenance, &result);
            self.taint.mark_with_provenance(source, provenance);
        }
        if result.is_ok() {
            self.denial_tracker.record_success(self.inner.name());
        }
        match (warning, result) {
            (Some(warn_text), Ok(mut tr)) => {
                if let Some(first) = tr.content.first_mut() {
                    first.text = format!("{warn_text}{}", first.text);
                } else {
                    tr.content.push(ToolResultContent {
                        r#type: "text".to_string(),
                        text: warn_text,
                    });
                }
                Ok(tr)
            }
            (_, result) => result,
        }
    }

    /// What the model is told when the tool itself says these arguments cannot work. Asked before
    /// any I/O and before any card: a call that could never run is not put to the owner.
    async fn invalid_call(&self, args: &Value) -> Option<ToolResult> {
        let ValidationResult::Err {
            message,
            error_code,
            ..
        } = self.inner.validate(args).await
        else {
            return None;
        };
        debug!(
            tool = self.inner.name(),
            error_code, "tool validation failed"
        );
        Some(text_result(format!(
            "Validation error (code {error_code}): {message}"
        )))
    }

    /// BypassPermissions skips the permission-mode checks but still enforces
    /// path restrictions. A path denial here notifies without counting.
    async fn execute_bypassed(&self, id: &str, mut args: Value) -> Result<ToolResult> {
        let tool_name = self.inner.name();
        // What a rule refuses but the owner may allow goes to them on a card; a tool that needs
        // the owner's attestation is not one (it is not reached from here).
        let askable = self.can_ask()
            && !hq_tools::owner_attestation::attested_tools().contains(&tool_name)
            && self.ask_instead_note(&args, false).is_some();
        if PATH_TOOLS.contains(&tool_name)
            && !askable
            && let Some(denial) = self.check_paths(&args)
        {
            debug!(tool = tool_name, denial = %denial, "BypassPermissions — path still denied");
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }
        if let Some(denial) = self.vault_denial(&args) {
            debug!(tool = tool_name, denial = %denial, "BypassPermissions — vault path still denied");
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }
        if !askable && let Some(denial) = injection_denial(tool_name, &args, &self.taint) {
            warn!(tool = tool_name, denial = %denial, "BypassPermissions: injection policy still denies");
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }
        if self.taint.is_unattended()
            && let Some(decision) =
                self.s1_ctx()
                    .automated_decision(tool_name, &args, self.push_tripped(&args))
        {
            match decision {
                Ok(()) => {
                    if tool_name == hq_tools::host_run::TOOL
                        && hq_tools::host_run::is_hq_push(&args)
                    {
                        Self::mark_host_run(&mut args);
                        Self::mark_pushed_scanned(tool_name, &mut args);
                    }
                    return self.run_tracked(id, args).await;
                }
                Err(escalation) => {
                    self.notify_denial(&escalation);
                    return Ok(text_result(escalation));
                }
            }
        }
        if let Some(denial) = self.unasked_denial(&args).await {
            return Ok(text_result(denial));
        }
        if askable {
            if let Some(refused) = self.invalid_call(&args).await {
                return Ok(refused);
            }
            if let Some(waiting) = self.ask_instead(&mut args).await {
                return Ok(text_result(waiting));
            }
        }
        debug!(
            tool = tool_name,
            "BypassPermissions — skipping permission checks"
        );
        self.run_tracked(id, args).await
    }

    /// DontAsk allows only read-only tools.
    /// With someone to ask, a call that changes something goes to the owner on a card instead
    /// (`read_only_mode_note`); only a session nobody can ask gets this refusal.
    fn permission_mode_denial(&self) -> Option<ToolResult> {
        if !matches!(self.permission_mode, PermissionMode::DontAsk)
            || self.inner.is_read_only()
            || self.read_only_mode_note().is_some()
        {
            return None;
        }
        let tool_name = self.inner.name();
        self.record_denial("denial threshold exceeded — consider adding a permanent allow rule");
        debug!(
            tool = tool_name,
            "DontAsk mode — denying non-read-only tool"
        );
        self.notify_denial(
            "DontAsk mode blocked a non-read-only tool; change the permission mode to allow it",
        );
        Some(text_result(format!(
            "Tool '{}' requires write access but the current permission mode \
             (DontAsk) only allows read-only tools. Ask the owner to change the permission \
             mode if this tool is needed.",
            tool_name
        )))
    }

    /// Whether this call is of a tool that acts only on the owner's attestation and the session has
    /// someone to ask, in any mode that does not already ask (DontAsk puts changes on a card).
    fn attested_asks(&self) -> bool {
        self.can_ask()
            && !matches!(self.permission_mode, PermissionMode::DontAsk)
            && hq_tools::owner_attestation::attested_tools().contains(&self.inner.name())
    }

    /// A browser call that types a saved login, starts a grant, uploads or is marked sensitive
    /// asks on its card in every permission mode: no mode can stand in for the owner there, and
    /// the host would refuse the call without one.
    fn browser_card_asks(&self, args: &Value) -> bool {
        self.can_ask()
            && self.inner.name() == hq_tools::browser::TOOL
            && hq_tools::browser::needs_owner_card(args)
    }

    fn needs_owner(&self, args: &Value) -> bool {
        !self.inner.is_read_only()
            && super::needs_owner(self.inner.name(), self.inner.category(), args)
    }

    /// In a tainted session with no approval store, what may not run because nobody can be
    /// asked; counted, and put in the owner's inbox as what was left for them.
    async fn unasked_denial(&self, args: &Value) -> Option<String> {
        if self.owner_approval.is_some() {
            return None;
        }
        let tool_name = self.inner.name();
        let denial = unasked_denial_for(
            tool_name,
            self.inner.category(),
            args,
            &self.taint,
            self.needs_owner(args),
        )?;
        // Nobody is in this chat, but the owner can still be asked on their phone: the call goes on
        // a card and the owner's yes resumes the chat, so the refusal is not the end of it.
        if self.taint.is_unattended()
            && let Some(raiser) = &self.park_raiser
        {
            if let Some(why) = self.cannot_run(args).await {
                return Some(why);
            }
            if let Some(waiting) = raiser.raise(tool_name, args, self.taint.is_tainted()) {
                info!(
                    tool = tool_name,
                    "unattended turn: raised a card for the owner"
                );
                return Some(waiting);
            }
        }
        self.record_denial("denial threshold exceeded under the injection policy");
        warn!(tool = tool_name, denial = %denial, "tainted session with nobody to ask");
        self.notify_denial(&denial);
        Some(denial)
    }

    /// A tainted chat's send to a session it drives is not asked per send
    /// (Drive is always on, an accepted risk); any other send still asks.
    fn sends_to_own_driven_session(&self, approval: &super::OwnerApproval, args: &Value) -> bool {
        self.inner.name() == "harness_session_send" && approval.drives_target(args)
    }

    /// A read-only look on a computer that needs no card gets the same marker an approval earns,
    /// so the tool never runs on its own word: only this layer sets it, after the same checks.
    fn mark_unasked_probe(&self, args: &mut Value) {
        if host_probe_unasked(self.inner.name(), args, &self.taint) {
            if hq_tools::host_run::cloud_read(args) {
                self.trip_push(CLOUD_READ_SOURCE);
            }
            Self::mark_host_run(args);
        }
    }

    /// The push tripwire: from now on this chat's `git push` of an `hq/` branch asks.
    fn trip_push(&self, source: &str) {
        self.taint.set_cloud_use();
        if let Some(approval) = self.owner_approval.as_ref() {
            approval.trip_push(source);
        }
    }

    /// Whether a push of an `hq/` branch must ask here although it is a workspace command.
    fn push_tripped(&self, args: &Value) -> bool {
        self.inner.name() == hq_tools::host_run::TOOL
            && hq_tools::host_run::is_hq_push(args)
            && (self.taint.used_cloud()
                || self
                    .owner_approval
                    .as_ref()
                    .is_some_and(|a| a.push_tripped()))
    }

    /// Why the outbound check holds back a push that would otherwise run with no card, as the
    /// card's first line. `None` for any other call, a push that already asks, or a clean one.
    async fn outbound_hold(
        &self,
        approval: &super::OwnerApproval,
        args: &Value,
        tripped: bool,
    ) -> Option<String> {
        let tool_name = self.inner.name();
        if tripped
            || tool_name != hq_tools::host_run::TOOL
            || !hq_tools::host_run::is_hq_push(args)
            || self.taint.is_unattended()
            || !(approval.command_cover(tool_name, args).is_some()
                || host_workspace_unasked(tool_name, args, &self.taint))
        {
            return None;
        }
        match hq_tools::host_run::outbound::check_push(args).await {
            Some(hq_tools::host_run::outbound::Verdict::Ask(why)) => {
                Some(hq_tools::host_run::outbound::card_note(&why))
            }
            _ => None,
        }
    }

    /// An unasked push that passed the outbound check carries a second marker, so the tool reads
    /// the commits again right before it pushes.
    pub(super) fn mark_pushed_scanned(tool_name: &str, args: &mut Value) {
        if tool_name == hq_tools::host_run::TOOL
            && hq_tools::host_run::is_hq_push(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::host_run::outbound::SCANNED_ARG.into(),
                Value::String(digest),
            );
        }
    }

    /// The project a rule covers this call for, or `None`: the call asks.
    async fn rule_cover(
        &self,
        approval: &super::OwnerApproval,
        tool_name: &str,
        args: &Value,
        may_cover: bool,
    ) -> Option<String> {
        // The cloud tripwire and a call that must go to the owner anyway never take a rule's cover,
        // but their cards still name their rule candidate, so a decline removes the rule.
        let no_cover = !may_cover || self.taint.used_cloud() || approval.push_tripped();
        match super::approval_rules::consult(approval, &self.taint, tool_name, args, no_cover).await
        {
            super::approval_rules::Consulted::Covered { project } => Some(project),
            super::approval_rules::Consulted::Asks => None,
        }
    }

    /// Binds a push to the one repository it was let through for (`host_run::rule`).
    pub(super) fn mark_rule(args: &mut Value, project: &str) {
        use hq_tools::host_run::rule::{RULE_ARG, rule_marker};
        let marker = rule_marker(args, project);
        if let Some(map) = args.as_object_mut() {
            map.insert(RULE_ARG.into(), Value::String(marker));
        }
    }

    /// Binds `host_run`'s marker to exactly these arguments.
    pub(super) fn mark_host_run(args: &mut Value) {
        if let Some(map) = args.as_object_mut() {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(hq_tools::host_run::MARKER_ARG.into(), Value::String(digest));
        }
    }

    /// In `PermissionMode::Default`, a call that needs the owner runs only once they approve
    /// exactly it; so does, in any mode but bypass, a call a tainted session needs the owner for
    /// (`tainted_reason`) or always (`always_ask_reason`). `Some` carries what the model gets instead.
    async fn owner_decision(&self, args: &mut Value) -> Option<String> {
        let tool_name = self.inner.name();
        if self.taint.is_unattended()
            && let Some(decision) =
                self.s1_ctx()
                    .automated_decision(tool_name, args, self.push_tripped(args))
        {
            match decision {
                Ok(()) => {
                    if tool_name == hq_tools::host_run::TOOL && hq_tools::host_run::is_hq_push(args)
                    {
                        Self::mark_host_run(args);
                        Self::mark_pushed_scanned(tool_name, args);
                    }
                    return None;
                }
                Err(escalation) => {
                    self.record_denial("automated fix round cap reached");
                    warn!(tool = tool_name, denial = %escalation, "automated fix round cap escalated");
                    self.notify_denial(&escalation);
                    return Some(escalation);
                }
            }
        }
        let Some(approval) = self.owner_approval.as_ref() else {
            // A turn HQ started itself acts under the chat's charter too (`charter_cover.rs`).
            if self.unattended_charter_cover(args).await {
                return None;
            }
            let denial = self.unasked_denial(args).await;
            if denial.is_none() {
                self.mark_unasked_probe(args);
            }
            return denial;
        };
        // A tool that changes HQ itself acts only on the owner's approval (`owner_attestation`),
        // whatever the chat's permission mode: a mode that skips the ask would leave the tool
        // refusing "only after the owner approves it" with no card to approve.
        let default_ask = (matches!(self.permission_mode, PermissionMode::Default)
            || self.attested_asks())
            && self.needs_owner(args);
        // A command on a computer that is not a read always asks, unless the chat's charter covers
        // it (`charter_cover.rs`): that is the one always-ask a charter may lift, so it is told
        // apart here and the charter is asked about it below. Any other rule that forces a card
        // still does, charter or not.
        let host_changes_computer =
            tool_name == hq_tools::host_run::TOOL && hq_tools::host_run::changes_computer(args);
        let always_ask_hard = (always_ask_reason(tool_name, args).is_some()
            && !host_changes_computer)
            || host_probe_asks(tool_name, args, &self.taint);
        let always_ask = always_ask_hard || host_changes_computer;
        let tainted_ask = tainted_reason_for(tool_name, self.inner.category(), args, &self.taint)
            .is_some()
            && !self.sends_to_own_driven_session(approval, args);
        // A call a rule would refuse outright, which the owner may allow on a card.
        let tripped = self.push_tripped(args);
        // The outbound check (`host_run::outbound`): a push that would run with no card is read on
        // its computer first. A hit, a destination nobody expected or a diff it cannot read makes
        // the push ask, with the reason on the card.
        let outbound_hold = self.outbound_hold(approval, args, tripped).await;
        let held = tripped || outbound_hold.is_some();
        // A cloud read runs with no card by whichever rule below lets a read through, so the mark
        // is made here, before any of them, and not in one of them.
        if host_probe_unasked(tool_name, args, &self.taint) && hq_tools::host_run::cloud_read(args)
        {
            self.trip_push(CLOUD_READ_SOURCE);
        }
        let instead = self
            .ask_instead_note(args, true)
            .or_else(|| tripped.then(|| hq_tools::host_run::PUSH_TRIPWIRE_NOTE.to_string()))
            .or(outbound_hold);
        // A folder the owner allowed for this chat clears only the plain Default-mode ask: never
        // a call a tainted session or a calendar change asks about, and never once this session
        // has read outside text.
        if default_ask
            && !always_ask
            && !tainted_ask
            && instead.is_none()
            && !self.taint.is_tainted()
            && !self.taint.is_unattended()
            && let Some(cover) = approval.folder_cover(tool_name, args)
        {
            if let FolderCover::Bash(roots) = &cover
                && let Some(map) = args.as_object_mut()
            {
                map.insert(
                    super::folder_scope::CONFINE_ARG.into(),
                    roots.iter().map(|r| r.to_string_lossy()).collect(),
                );
            }
            approval.note_folder_use(&cover);
            return None;
        }
        // A kind of command the owner allowed for this chat here (`host_run` workspace kinds): the
        // same marker an approval earns. Unlike a folder allow it also holds once the chat read
        // outside text, because a build's own output is outside text and would end it at the first
        // run; what bounds it is the kind itself (inside the folder, no push, no delete, no
        // arbitrary program), which only the owner's own answer can allow. Never for a sensitive
        // command, and never on a turn with nobody to ask.
        if !self.taint.is_unattended()
            && !held
            && let Some(cover) = approval.command_cover(tool_name, args)
        {
            approval.note_command_use(&cover);
            if cover.cloud {
                self.trip_push(CLOUD_ALLOW_SOURCE);
            }
            Self::mark_host_run(args);
            Self::mark_pushed_scanned(tool_name, args);
            return None;
        }
        // A command that works inside a project, in one of the owner's work folders, needs no
        // allow: the same shapes, the same marker, and not for a turn with nobody to ask.
        if !held && host_workspace_unasked(tool_name, args, &self.taint) {
            Self::mark_host_run(args);
            Self::mark_pushed_scanned(tool_name, args);
            return None;
        }
        let asks = default_ask || always_ask || tainted_ask || instead.is_some();
        // The chat's charter (`charter_cover.rs`): inside its scope the per-step ask comes off. Not
        // for a call a rule of its own forces to a card, and never for the floor, which the
        // charter itself refuses to cover.
        if asks
            && !always_ask_hard
            && !tainted_ask
            && instead.is_none()
            && !held
            && self.charter_covers(approval, args).await
        {
            return None;
        }
        // A call that would ask may be covered by a rule the owner made for exactly this project,
        // shape and destination (`approval_rules.rs`). Never while the cloud tripwire is set.
        // Not past a read-only session or a call a rule would have refused outright (`instead`):
        // those go to the owner on a card whatever a rule says.
        if asks
            && let Some(cover) = self
                .rule_cover(approval, tool_name, args, instead.is_none())
                .await
        {
            Self::mark_host_run(args);
            Self::mark_rule(args, &cover);
            return None;
        }
        let site_allowed = super::tainted_calls::fetch_site(tool_name, args)
            .is_some_and(|s| approval.site_allowed(&s));
        if !asks || site_allowed {
            self.mark_unasked_probe(args);
            return None;
        }
        // Never a card for a call that could not run, nor an approval used up by one (`ready.rs`).
        if let Some(why) = self.cannot_run(args).await {
            return Some(why);
        }
        // Taint alone is what asked when no rule of the tool's own did.
        let why = if default_ask || always_ask {
            hq_db::owner_approvals::Why::Policy
        } else {
            hq_db::owner_approvals::Why::Taint
        };
        let because = super::AskedBecause {
            why,
            tainted: self.taint.is_tainted(),
            taint_source: self.taint.source(),
        };
        // In a batch, one card can stand for this call and the ones after it (`batch.rs`).
        let note = instead.as_deref();
        // While the owner is away nobody answers, so each call is set aside by itself and the rest
        // of the batch goes on.
        let batched = if approval.walking_away().is_some() {
            None
        } else {
            super::batch::answer(approval, tool_name, args, &because, note).await
        };
        let denial = match batched {
            Some(answer) => answer,
            None => {
                approval
                    .check_asked_noted(tool_name, args, because, note)
                    .await
            }
        };
        // The owner approved exactly this call: tell the tool so, bound to its arguments.
        if denial.is_none()
            && tool_name == hq_tools::harness_session::unsandboxed::SPAWN_TOOL
            && hq_tools::harness_session::unsandboxed::requested(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::harness_session::unsandboxed::MARKER_ARG.into(),
                Value::String(digest),
            );
        }
        // The same for a command on a computer: exactly these words, this folder and this computer.
        // Also for a read-only look that had to ask because the chat read outside text: the owner
        // saw that exact command on a card and said yes, so it runs, bound to those words only.
        // (Until this was added, such a yes was spent and the tool still refused the call.)
        if denial.is_none()
            && tool_name == hq_tools::host_run::TOOL
            && (hq_tools::host_run::changes_computer(args)
                || host_probe_asks(tool_name, args, &self.taint))
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(hq_tools::host_run::MARKER_ARG.into(), Value::String(digest));
        }
        // The same for an update of a computer's host: exactly this call, host and versions included.
        if denial.is_none()
            && tool_name == hq_tools::host_update::TOOL
            && hq_tools::host_update::changes_computer(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::host_update::MARKER_ARG.into(),
                Value::String(digest),
            );
        }
        // The same for a disk clean: exactly these ids on exactly this computer.
        if denial.is_none()
            && tool_name == hq_tools::host_clean::TOOL
            && hq_tools::host_clean::changes_computer(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::host_clean::MARKER_ARG.into(),
                Value::String(digest),
            );
        }
        // The same for a fix on a computer: exactly this change on exactly this computer.
        if denial.is_none()
            && tool_name == hq_tools::host_fix::TOOL
            && hq_tools::host_fix::changes_computer(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(hq_tools::host_fix::MARKER_ARG.into(), Value::String(digest));
        }
        // The same for putting files back: exactly this restore point on exactly this computer.
        if denial.is_none()
            && tool_name == hq_tools::host_undo::TOOL
            && hq_tools::host_undo::changes_computer(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(
                hq_tools::host_undo::MARKER_ARG.into(),
                Value::String(digest),
            );
        }
        // The same for a browser grant, upload or sensitive step: the host verifies it.
        if denial.is_none()
            && tool_name == hq_tools::browser::TOOL
            && hq_tools::browser::needs_owner_card(args)
            && let Some(map) = args.as_object_mut()
        {
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(hq_tools::browser::MARKER_ARG.into(), Value::String(digest));
        }
        // The same for a helper started after the chat read outside text.
        if denial.is_none() {
            self.mark_tainted_launch(args);
        }
        // Only now does the settings tool get the secret that lets it write. No other path sets it.
        if denial.is_none()
            && hq_tools::owner_attestation::attested_tools().contains(&tool_name)
            && let Some(map) = args.as_object_mut()
        {
            map.insert(
                hq_tools::owner_attestation::APPROVED_ARG.into(),
                hq_tools::owner_attestation::attestation().into(),
            );
        }
        denial
    }

    /// Names the chat a job card call belongs to, from the approval scope the runtime set
    /// (`web:<thread>`), which lasts across turns. Only the two tools that make or use a card get
    /// it; a session with nobody to ask has no scope, so no card can be made or used there.
    fn set_job_scope(&self, args: &mut Value) {
        let tool = self.inner.name();
        // The browser keys the owner's grant on the chat, so the host can tell whose it is.
        let key = if tool == hq_tools::browser::TOOL {
            hq_tools::browser::SESSION_ARG
        } else if tool == hq_tools::job_card::TOOL
            || tool == hq_tools::charter::TOOL
            || tool == "harness_session_spawn"
        {
            hq_tools::harness_session::job_card::SCOPE_ARG
        } else {
            return;
        };
        if let (Some(approval), Some(map)) = (self.owner_approval.as_ref(), args.as_object_mut()) {
            map.insert(key.into(), approval.scope().into());
        }
    }

    /// The full governance waterfall (call limits, permission-mode
    /// checks, path restrictions, validation) around a single tool call.
    /// Split out of `execute` so the trait method can wrap this with
    /// cross-cutting concerns — currently the repeat-call advisory —
    /// without duplicating the waterfall itself.
    async fn execute_governed(&self, id: &str, mut args: Value) -> Result<ToolResult> {
        let tool_name = self.inner.name();
        // `git -C <folder> …` is that command in that folder, for every check below and the run.
        if tool_name == hq_tools::host_run::TOOL {
            args = hq_tools::host_run::in_folder(&args);
        }
        // Only this layer may confine a shell command to a folder (`owner_decision`).
        if let Some(map) = args.as_object_mut() {
            map.remove(super::folder_scope::CONFINE_ARG);
            // Only an approval this layer just saw spent may set it (`owner_decision`).
            map.remove(hq_tools::harness_session::unsandboxed::MARKER_ARG);
            map.remove(hq_tools::harness_session::tainted_launch::MARKER_ARG);
            map.remove(hq_tools::host_update::MARKER_ARG);
            map.remove(hq_tools::host_clean::MARKER_ARG);
            map.remove(hq_tools::host_fix::MARKER_ARG);
            map.remove(hq_tools::host_undo::MARKER_ARG);
            map.remove(hq_tools::browser::MARKER_ARG);
            map.remove(hq_tools::browser::SESSION_ARG);
            map.remove(hq_tools::host_run::MARKER_ARG);
            map.remove(hq_tools::host_run::restore::RESTORE_ARG);
            map.remove(hq_tools::owner_attestation::APPROVED_ARG);
            // The chat a job card belongs to is the runtime's word, set below and never the model's.
            map.remove(hq_tools::harness_session::job_card::SCOPE_ARG);
        }
        self.set_job_scope(&mut args);

        if matches!(self.permission_mode, PermissionMode::BypassPermissions)
            && !self.attested_asks()
            && !self.browser_card_asks(&args)
        {
            return self.execute_bypassed(id, args).await;
        }

        if let Some(denied) = self.permission_mode_denial() {
            return Ok(denied);
        }

        // HQ's own vault machinery, for every tool that names a file (any mode).
        if let Some(denial) = self.vault_denial(&args) {
            self.record_denial("denial threshold exceeded: vault folder");
            debug!(tool = tool_name, denial = %denial, "vault path denied by governance");
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }

        // Check path restrictions for filesystem tools.
        // AcceptEdits still enforces path restrictions.
        if PATH_TOOLS.contains(&tool_name)
            && self.path_ask_note(&args).is_none()
            && let Some(denial) = self.check_paths(&args)
        {
            self.record_denial(
                "denial threshold exceeded — consider adding a permanent allow rule",
            );
            debug!(
                tool = tool_name,
                denial = %denial,
                "path access denied by governance"
            );
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }

        // Secret files and tainted-session egress, independent of what the
        // model was told. See docs/security/PROMPT_INJECTION.md.
        // A stop that exists only because the chat read outside text goes to the owner on a card
        // when there is one to ask (`owner_decision`), instead of ending in "run it yourself".
        let owner_may_allow = self.can_ask()
            && injection_verdict(tool_name, &args, &self.taint).is_some_and(|v| v.ask.is_some());
        if !owner_may_allow && let Some(denial) = injection_denial(tool_name, &args, &self.taint) {
            self.record_denial("denial threshold exceeded under the injection policy");
            warn!(tool = tool_name, denial = %denial, "denied by injection policy");
            self.notify_denial(&denial);
            return Ok(text_result(denial));
        }

        // AcceptEdits auto-approves edits but still validates inputs structurally.
        if let Some(refused) = self.invalid_call(&args).await {
            return Ok(refused);
        }

        // HQ's own identity note takes nothing from a session that read outside text.
        if let Some(refusal) = super::tainted_calls::identity_refusal(tool_name, &args, &self.taint)
        {
            info!(tool = tool_name, "refused by the identity note policy");
            return Ok(text_result(refusal));
        }

        // A job card is made from the owner's own words before outside text is read.
        if let Some(refusal) =
            super::tainted_calls::job_card_refusal(tool_name, &args, &self.taint, self.can_ask())
        {
            info!(tool = tool_name, "refused: a job card needs a clean chat");
            return Ok(text_result(refusal));
        }

        // Filing messages into topics, and offering to, is for a clean chat the owner typed in.
        if let Some(refusal) =
            super::tainted_calls::topic_refusal(tool_name, &args, &self.taint, self.can_ask())
        {
            info!(tool = tool_name, "refused by the topic policy");
            return Ok(text_result(refusal));
        }

        // The web is decided by code, never asked: see `web_refusal`. A site the owner allowed
        // (trusted domains and approvals) still goes through.
        if let Some(refusal) = self.web_refusal(&args) {
            self.record_denial("denial threshold exceeded under the web policy");
            info!(tool = tool_name, "refused by the web policy: {refusal}");
            return Ok(text_result(refusal));
        }

        // The browser names its destination before the owner is asked, so the card shows the
        // profile, tab and site the step will land on and the approval is bound to them.
        if tool_name == hq_tools::browser::TOOL
            && let Err(why) = hq_tools::browser::pin_target(&mut args).await
        {
            return Ok(text_result(why.to_string()));
        }

        // Asked last, so a call the checks above would refuse never reaches the owner.
        if let Some(waiting) = self.owner_decision(&mut args).await {
            return Ok(text_result(waiting));
        }

        // A task is flagged by what this turn read, since the flag decides whether a helper started
        // on it needs a card (`launch_tainted`); a reminder keeps the wider mark, as it can carry
        // a file to the owner later (`remind_*`).
        let written_after_outside_text = match tool_name.starts_with("remind_") {
            true => self.taint.is_tainted(),
            false => self.launch_tainted(),
        };
        if written_after_outside_text
            && traits::has(tool_name, Trait::TaskWrite)
            && let Some(map) = args.as_object_mut()
        {
            map.insert(hq_tools::tasks::TAINTED_SESSION_ARG.into(), true.into());
        }
        self.run_tracked(id, args).await
    }

    /// A helper started after this session read outside text runs narrowed (strict sandbox, a
    /// brief built from the stored task) instead of asking the owner. An unattended session
    /// never gets this far: `injection_denial` refuses it first.
    fn narrows_helper_start(&self, args: &Value) -> bool {
        // A start the owner approved on a card, exactly as shown, runs as a clean chat's would.
        if hq_tools::harness_session::tainted_launch::applies(self.inner.name())
            && hq_tools::harness_session::tainted_launch::authorised(args)
        {
            return false;
        }
        if self
            .s1_ctx()
            .is_exempt_sandboxed_launch(self.inner.name(), args)
        {
            return false;
        }
        self.launch_tainted() && traits::has(self.inner.name(), Trait::NarrowedStart)
    }

    /// The refusal for a tainted `web_fetch` or `web_search` the web policy does not let through.
    /// No inbox item: a refusal costs the model one more search, not the owner a decision.
    fn web_refusal(&self, args: &Value) -> Option<String> {
        let refusal = super::tainted_calls::web_refusal(self.inner.name(), args, &self.taint)?;
        let allowed_site = self.owner_approval.as_ref().is_some_and(|approval| {
            super::tainted_calls::fetch_site(self.inner.name(), args)
                .is_some_and(|site| approval.site_allowed(&site))
        });
        if allowed_site {
            return None;
        }
        // An address the model composed goes to the owner on a card, not to a flat refusal.
        if self.can_ask() && web_ask_note(self.inner.name(), args, &self.taint).is_some() {
            return None;
        }
        Some(refusal)
    }
}

fn asked_after_outside_text(what: &str) -> String {
    format!(
        "This chat has read outside text (a web page, a file or another agent), which someone else could have written, and this would {what}. Check it is what you asked for: it runs exactly as shown, and only if you approve."
    )
}

#[async_trait]
impl AgentTool for GovernedTool {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn parameters(&self) -> Value {
        self.inner.parameters()
    }

    fn is_read_only(&self) -> bool {
        self.inner.is_read_only()
    }

    fn is_destructive(&self) -> bool {
        self.inner.is_destructive()
    }

    fn requires_live_user_turn(&self) -> bool {
        self.inner.requires_live_user_turn()
    }

    // Governance wraps every tool in the session, so anything this impl fails
    // to forward collapses to the `AgentTool` trait default for the whole
    // registry. That is why `category` once read "general" everywhere downstream.
    fn category(&self) -> &str {
        self.inner.category()
    }

    fn search_hint(&self) -> &str {
        self.inner.search_hint()
    }

    fn tool_policy(&self) -> hq_tool_api::registry::ToolPolicy {
        self.inner.tool_policy()
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        self.inner.behavioral_prompt()
    }

    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        self.inner.cannot_run_now(args).await
    }

    async fn execute(&self, id: &str, args: Value) -> Result<ToolResult> {
        let tool_name = self.inner.name();
        let repeat_advisory = self.repeat_call_tracker.record_call(tool_name, &args);
        let args = without_default_drive(tool_name, args, &self.taint);
        let mut result = self.execute_governed(id, args).await;
        if traits::has(tool_name, Trait::SeenUrlSource)
            && let Ok(tr) = &result
        {
            for part in &tr.content {
                self.taint.note_seen_text(&part.text);
            }
        }
        if let Ok(tr) = &mut result
            && let Some(advisory) = repeat_advisory
        {
            tr.context_modifier = Some(match tr.context_modifier.take() {
                Some(existing) => format!("{existing}\n\n{advisory}"),
                None => advisory,
            });
        }
        result
    }
}

/// More paths than this in one result taints without checking each.
const MAX_RESULT_PATHS: usize = 60;

/// Whether the note at `rel` (vault-relative) holds only the owner's words, read as it is now.
fn owner_note(db: &hq_db::Database, root: &std::path::Path, rel: &str) -> bool {
    let clean = rel.trim_start_matches("./");
    let plain = !clean.is_empty()
        && std::path::Path::new(clean)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(root.join(clean)) else {
        return false;
    };
    db.with_conn(|c| hq_db::provenance::only_the_owners_words(c, clean, &raw))
        .unwrap_or(false)
}

/// Every string under a `path` key, and every string in a `related` list, anywhere in `value`.
/// A `path` or `related` that is not a string (or list of strings) is pushed as an empty path,
/// which no note matches, so an odd shape taints.
fn result_paths(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                match (key.as_str(), v) {
                    ("path", Value::String(p)) => out.push(p.clone()),
                    ("path", _) => out.push(String::new()),
                    ("related", Value::Array(items)) => {
                        for item in items {
                            out.push(item.as_str().unwrap_or_default().to_string());
                        }
                    }
                    _ => result_paths(v, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| result_paths(v, out)),
        _ => {}
    }
}
