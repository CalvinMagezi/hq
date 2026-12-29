//! The last look before the owner is asked: can this call run at all, here and now?
//!
//! The owner's yes is worth something only when the action can follow it. A tool says why its call
//! cannot run (`AgentTool::cannot_run_now`: a program this device does not have, a computer that is
//! off or locked down) and the model hears that instead of the owner getting a card. The question
//! comes before the approval is looked up too, so a yes given while the computer was on is not used
//! up by a call that finds it off.

use hq_tool_api::registry::NOT_ASKED;
use serde_json::Value;
use tracing::info;

use super::governed_tool::GovernedTool;

impl GovernedTool {
    /// What the model is told instead of the owner being asked, when the call could not run.
    pub(super) async fn cannot_run(&self, args: &Value) -> Option<String> {
        let why = self.inner.cannot_run_now(args).await?;
        // A thing that could not happen is a dead end like any other, not a refusal.
        crate::session::second_route::got_past();
        info!(
            tool = self.inner.name(),
            why, "not put to the owner: it could not run now"
        );
        Some(format!("{why} {NOT_ASKED}"))
    }
}
