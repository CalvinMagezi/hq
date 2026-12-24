//! The markers that tell a tool its call was let through. A tool never runs on its own word: only
//! this layer sets a marker, after the checks in `governed_tool`, and each one is bound to exactly
//! the arguments it was set for. Markers the model sent are stripped before any of this.

use serde_json::Value;

use super::governed_tool::GovernedTool;
use super::tainted_calls::host_probe_asks;

impl GovernedTool {
    /// The owner approved exactly this call: tells the tool so, bound to its arguments.
    pub(super) fn mark_approved(&self, args: &mut Value) {
        let tool_name = self.inner.name();
        let marker = match tool_name {
            t if t == hq_tools::harness_session::unsandboxed::SPAWN_TOOL => {
                hq_tools::harness_session::unsandboxed::requested(args)
                    .then_some(hq_tools::harness_session::unsandboxed::MARKER_ARG)
            }
            // A command on a computer: exactly these words, this folder and this computer. Also a
            // read-only look that had to ask because the chat read outside text: the owner saw that
            // exact command on a card and said yes, so it runs, bound to those words only. (Until
            // this was added, such a yes was spent and the tool still refused the call.)
            t if t == hq_tools::host_run::TOOL => (hq_tools::host_run::changes_computer(args)
                || host_probe_asks(tool_name, args, &self.taint))
            .then_some(hq_tools::host_run::MARKER_ARG),
            // A line typed into a terminal: exactly these words, in this terminal.
            t if t == hq_tools::host_terminal::TOOL => hq_tools::host_terminal::needs_yes(args)
                .then_some(hq_tools::host_terminal::MARKER_ARG),
            // A file put on a computer: exactly this one, to exactly this place.
            t if t == hq_tools::host_file::TOOL => {
                hq_tools::host_file::writes(args).then_some(hq_tools::host_file::MARKER_ARG)
            }
            // An update of a computer's host: exactly this call, host and versions included.
            t if t == hq_tools::host_update::TOOL => hq_tools::host_update::changes_computer(args)
                .then_some(hq_tools::host_update::MARKER_ARG),
            // A disk clean: exactly these ids on exactly this computer.
            t if t == hq_tools::host_clean::TOOL => hq_tools::host_clean::changes_computer(args)
                .then_some(hq_tools::host_clean::MARKER_ARG),
            // A fix on a computer: exactly this change on exactly this computer.
            t if t == hq_tools::host_fix::TOOL => {
                hq_tools::host_fix::changes_computer(args).then_some(hq_tools::host_fix::MARKER_ARG)
            }
            // Putting files back: exactly this restore point on exactly this computer.
            t if t == hq_tools::host_undo::TOOL => hq_tools::host_undo::changes_computer(args)
                .then_some(hq_tools::host_undo::MARKER_ARG),
            // A browser grant, upload or sensitive step: the host verifies it.
            t if t == hq_tools::browser::TOOL => {
                hq_tools::browser::needs_owner_card(args).then_some(hq_tools::browser::MARKER_ARG)
            }
            _ => None,
        };
        if let Some(marker) = marker {
            Self::mark(args, marker);
        }
        // The same for a helper started after the chat read outside text.
        self.mark_tainted_launch(args);
        // Only now does the settings tool get the secret that lets it write. No other path sets it.
        if hq_tools::owner_attestation::attested_tools().contains(&tool_name)
            && let Some(map) = args.as_object_mut()
        {
            map.insert(
                hq_tools::owner_attestation::APPROVED_ARG.into(),
                hq_tools::owner_attestation::attestation().into(),
            );
        }
    }

    /// An unasked push that passed the outbound check carries a second marker, so the tool reads
    /// the commits again right before it pushes.
    pub(super) fn mark_pushed_scanned(tool_name: &str, args: &mut Value) {
        if tool_name == hq_tools::host_run::TOOL && hq_tools::host_run::is_hq_push(args) {
            Self::mark(args, hq_tools::host_run::outbound::SCANNED_ARG);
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
        Self::mark(args, hq_tools::host_run::MARKER_ARG);
    }

    /// Sets `marker` to the digest of exactly these arguments.
    pub(super) fn mark(args: &mut Value, marker: &str) {
        if let Some(map) = args.as_object_mut() {
            map.remove(marker);
            let digest = hq_core::approval_key::args_digest(&Value::Object(map.clone()));
            map.insert(marker.into(), Value::String(digest));
        }
    }
}
