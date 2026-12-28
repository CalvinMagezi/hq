//! A computer the owner opened to HQ (`agent_host.open_hosts`) at the gate. The rule itself is
//! `hq_tools::open_computers`; this says when a turn may use it.

use serde_json::Value;

use super::OwnerApproval;
use super::governed_tool::GovernedTool;

impl GovernedTool {
    /// Whether this call runs with no card because its computer is open. Only for a turn the owner
    /// is in: one HQ started by itself keeps the usual rules.
    pub(super) fn on_opened_computer(&self, approval: &OwnerApproval, args: &Value) -> bool {
        if self.taint.is_unattended() {
            return false;
        }
        let Ok(config) = hq_core::config::HqConfig::load_cached() else {
            return false;
        };
        #[allow(unused_mut)]
        let mut computers = config.agent_host;
        #[cfg(test)]
        if let Some(open) = approval.opened_for_test.get() {
            computers.open_hosts = open.clone();
        }
        #[cfg(not(test))]
        let _ = approval;
        let vault = self.vault_root.as_ref().map(|v| v.to_string_lossy());
        let allowed = hq_tools::open_computers::allows(
            &computers,
            self.inner.name(),
            args,
            self.taint.is_external_tainted(),
            vault.as_deref(),
        );
        if allowed {
            tracing::info!(tool = self.inner.name(), "open computer: no card");
        }
        allowed
    }
}

#[cfg(test)]
#[path = "open_cover_tests.rs"]
mod tests;
