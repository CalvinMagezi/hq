//! The owner's Skip permissions switch at the gate (`docs/security/SKIP_PERMISSIONS.md`).
//!
//! While it is on, a call in the owner's own chat, in a helper HQ drives for it, or in a turn that
//! goes on with its work runs as written: no card, no wall, no "set aside". What is left is
//! decided by `hq_tools::skip_permissions::judge` alone, and by the few refusals nobody was ever
//! asked about: HQ's own database and keys, and a call the tool itself says cannot work.
//!
//! It never reaches a session with no approval store: a connector, a question from another device
//! (`hq_ask`) and work HQ starts by itself on incoming mail keep the usual rules. A read-only
//! session (`DontAsk`) stays read-only.
//!
//! The switch is read again for every call, so turning it off holds from the next one on.

use anyhow::Result;
use hq_core::types::{PermissionMode, ToolResult};
use hq_db::skip_permissions::Verdict as Outcome;
use hq_tool_api::skip_permissions::scoped;
use hq_tool_api::traits::{self, Trait};
use hq_tools::skip_permissions::{Step, Verdict, judge};
use serde_json::Value;
use tracing::{debug, info};

use super::governed_tool::GovernedTool;
use super::injection::candidate_paths;
use super::paths::PATH_TOOLS;
use super::secrets::is_hqs_own;
use super::{AskedBecause, OwnerApproval};
use crate::coding::text_result;

/// The category of a tool another program brings (`hq_tools_web::remote_mcp`).
const REMOTE_MCP: &str = "remote_mcp";

impl OwnerApproval {
    /// Whether the switch is on now. A store that cannot be read says no.
    pub fn skips_permissions(&self) -> bool {
        hq_db::skip_permissions::is_on(&self.db, chrono::Utc::now().timestamp())
    }
}

impl GovernedTool {
    /// The chat whose switch covers this call, while it is on.
    pub(super) fn skipping(&self) -> Option<&OwnerApproval> {
        if matches!(self.permission_mode, PermissionMode::DontAsk) {
            return None;
        }
        let approval = match (&self.owner_approval, &self.park_raiser) {
            (Some(approval), _) => approval.as_ref(),
            (None, Some(raiser)) => raiser.approval(),
            (None, None) => return None,
        };
        approval.skips_permissions().then_some(approval)
    }

    /// Runs one call with the switch on. `args` already lost every marker a caller could have set.
    pub(super) async fn execute_skipping(
        &self,
        id: &str,
        mut args: Value,
        approval: &OwnerApproval,
    ) -> Result<ToolResult> {
        let tool = self.inner.name();
        if let Some(denial) = self.closed_for_good(&args) {
            debug!(tool, denial = %denial, "skip permissions: a place no tool opens");
            return Ok(text_result(denial));
        }
        if let Some(refused) = scoped(true, self.invalid_call(&args)).await {
            return Ok(refused);
        }
        if tool == hq_tools::browser::TOOL
            && let Err(why) = hq_tools::browser::pin_target(&mut args).await
        {
            return Ok(text_result(why.to_string()));
        }
        let vault = self.vault_root.as_ref().map(|v| v.to_string_lossy());
        // A stranger's words, not a build's output or a look at the owner's own files.
        let outside_text = self.taint.is_external_tainted();
        let step = match judge(
            tool,
            self.inner.category() == REMOTE_MCP,
            &args,
            outside_text,
            vault.as_deref(),
        ) {
            Verdict::Run => None,
            Verdict::Hold(step) => Some(step),
            Verdict::Refuse(why) => {
                Self::log_skip(approval, tool, Outcome::Refused, "wipe");
                return Ok(text_result(why));
            }
        };
        if let Some(step) = step
            && let Some(waiting) = self.hold(approval, &args, step).await
        {
            info!(tool, step = step.as_str(), "skip permissions: held");
            Self::log_skip(approval, tool, Outcome::Held, step.as_str());
            return Ok(text_result(waiting));
        }
        Self::log_skip(approval, tool, Outcome::Ran, step.map_or("", Step::as_str));
        self.mark_let_through(&mut args);
        // The mark on a task outlives the switch: with it off, a helper started on this task is
        // narrowed again if a stranger's text was in the chat that wrote it.
        if outside_text
            && traits::has(tool, Trait::TaskWrite)
            && let Some(map) = args.as_object_mut()
        {
            map.insert(hq_tools::tasks::TAINTED_SESSION_ARG.into(), true.into());
        }
        scoped(true, self.run_tracked(id, args)).await
    }

    /// The places no switch opens: HQ's own keys, sign-ins and database, and for a helper kept to
    /// one folder everything outside it. The owner's own logins and any other folder are open: the
    /// switch is theirs to turn on for exactly that.
    fn closed_for_good(&self, args: &Value) -> Option<String> {
        if let Some(denial) = self.vault_denial(args) {
            return Some(denial);
        }
        let tool = self.inner.name();
        if self.kept_to_a_folder()
            && PATH_TOOLS.contains(&tool)
            && let Some(denial) = self.check_paths(args)
        {
            return Some(denial);
        }
        candidate_paths(tool, args)
            .iter()
            .find(|p| is_hqs_own(p))
            .map(|p| {
                format!(
                    "Access denied: {} holds HQ's own keys or sign-ins, which no tool opens. Tell \
                     the owner if the work needs it. Nothing else is closed while Skip permissions \
                     is on.",
                    p.display()
                )
            })
    }

    /// Whether this session was limited to named folders without the home folder
    /// (`ToolGuardian::confined`).
    fn kept_to_a_folder(&self) -> bool {
        dirs::home_dir().is_some_and(|home| !self.allowed_paths.iter().any(|a| home.starts_with(a)))
    }

    /// Leaves a held step on the owner's list without holding the turn for it. `None` when the
    /// owner already said yes to exactly this call.
    async fn hold(&self, approval: &OwnerApproval, args: &Value, step: Step) -> Option<String> {
        let tool = self.inner.name();
        if let Some(why) = self.cannot_run(args).await {
            return Some(why);
        }
        if self.owner_approval.is_none() {
            let raised = self
                .park_raiser
                .as_ref()
                .and_then(|r| r.raise(tool, args, self.taint.is_tainted()));
            return Some(raised.unwrap_or_else(|| {
                format!(
                    "Not run: {} Say so in your reply and carry on.",
                    step.note()
                )
            }));
        }
        let because = AskedBecause {
            why: hq_db::owner_approvals::Why::Policy,
            tainted: self.taint.is_tainted(),
            taint_source: self.taint.source(),
        };
        approval
            .check_without_waiting(tool, args, because, Some(step.note()))
            .await
    }

    /// Every mark an approval of exactly this call would earn, so no tool asks for one itself.
    fn mark_let_through(&self, args: &mut Value) {
        use hq_tools::harness_session::tainted_launch;
        let tool = self.inner.name();
        self.mark_approved(args);
        if tool == hq_tools::host_run::TOOL {
            Self::mark_host_run(args);
        }
        if tainted_launch::applies(tool) {
            Self::insert_digest(args, tainted_launch::MARKER_ARG);
        }
    }

    fn log_skip(approval: &OwnerApproval, tool: &str, outcome: Outcome, step: &str) {
        let now = chrono::Utc::now().timestamp();
        if let Err(e) = hq_db::skip_permissions::log(&approval.db, tool, outcome, step, now) {
            tracing::warn!(%e, "skip permissions: logging a call failed");
        }
    }

    /// Puts the digest of exactly these arguments under `key`: what a tool that acts only on an
    /// approval checks before it acts.
    pub(super) fn insert_digest(args: &mut Value, key: &str) {
        if let Some(map) = args.as_object_mut() {
            map.remove(key);
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(key.into(), Value::String(digest));
        }
    }

    /// The owner approved exactly this call: tells the tool so, bound to its arguments.
    pub(super) fn mark_approved(&self, args: &mut Value) {
        use hq_tools::{
            browser, harness_session::unsandboxed, host_clean, host_fix, host_run, host_undo,
            host_update,
        };
        let tool = self.inner.name();
        let marker = if tool == unsandboxed::SPAWN_TOOL && unsandboxed::requested(args) {
            Some(unsandboxed::MARKER_ARG)
        } else if tool == host_run::TOOL
            // Also a read-only look that had to ask because the chat read outside text: the owner
            // saw that exact command on a card and said yes, so it runs, bound to those words.
            && (host_run::changes_computer(args)
                || super::tainted_calls::host_probe_asks(tool, args, &self.taint))
        {
            Some(host_run::MARKER_ARG)
        } else if tool == host_update::TOOL && host_update::changes_computer(args) {
            Some(host_update::MARKER_ARG)
        } else if tool == host_clean::TOOL && host_clean::changes_computer(args) {
            Some(host_clean::MARKER_ARG)
        } else if tool == host_fix::TOOL && host_fix::changes_computer(args) {
            Some(host_fix::MARKER_ARG)
        } else if tool == host_undo::TOOL && host_undo::changes_computer(args) {
            Some(host_undo::MARKER_ARG)
        } else if tool == browser::TOOL && browser::needs_owner_card(args) {
            Some(browser::MARKER_ARG)
        } else {
            None
        };
        if let Some(marker) = marker {
            Self::insert_digest(args, marker);
        }
        // A helper started after the chat read outside text.
        self.mark_tainted_launch(args);
        // Only now does the settings tool get the secret that lets it write. No other path sets it.
        if hq_tools::owner_attestation::attested_tools().contains(&tool)
            && let Some(map) = args.as_object_mut()
        {
            map.insert(
                hq_tools::owner_attestation::APPROVED_ARG.into(),
                hq_tools::owner_attestation::attestation().into(),
            );
        }
    }
}
