//! One approval card for several calls in HQ's own chat.
//!
//! A batch is the calls of one `run_steps`, or the calls a model made together in one reply.
//! Every call still goes through the whole gate, one at a time, with every refusal, rule, folder
//! allow and charter as it stands. Only the last thing the gate does, asking the owner, changes:
//! the first call that would raise a card raises it for itself and the calls after it, and the
//! owner's one yes answers for exactly those, once each.
//!
//! A call keeps its own card when the gate has something of its own to say (an outbound check, a
//! push after a cloud read, a rule it would refuse), when it loses something, or when its card
//! shows text read from HQ's store (`hq_tools::run_steps::batchable`).

use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use hq_core::approval_key::args_digest;
use hq_core::types::ToolResult;
use hq_tool_api::traits::{self, Trait};
use hq_tools::run_steps::{self, Step};
use serde_json::Value;

use super::{AskedBecause, OwnerApproval};
use crate::tools::AgentTool;

tokio::task_local! {
    static CURRENT: Arc<Batch>;
}

/// The calls that belong together and what the owner has said about them.
pub(crate) struct Batch {
    steps: Vec<Step>,
    /// The tool of each step, to ask whether it can run before a card lists it.
    tools: Vec<Option<Arc<dyn AgentTool>>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The step running now.
    at: usize,
    /// Steps the owner's yes still covers.
    granted: Vec<usize>,
    /// Whether the step running now got past the gate to its tool.
    ran: bool,
    /// The card for the batch is not answered with a yes, so no later step runs.
    held: bool,
}

impl Batch {
    /// `find` gives the tool of a name, `None` for one this chat does not have.
    pub(crate) fn new(
        mut steps: Vec<Step>,
        find: impl Fn(&str) -> Option<Arc<dyn AgentTool>>,
    ) -> Arc<Self> {
        // As the gate reads each call (`execute_governed`), so the card's words are the call's.
        for step in &mut steps {
            if step.tool == hq_tools::host_run::TOOL {
                step.args = hq_tools::host_run::in_folder(&step.args);
            }
        }
        Arc::new(Self {
            tools: steps.iter().map(|s| find(&s.tool)).collect(),
            steps,
            state: Mutex::default(),
        })
    }

    /// Why step `at` could not run now (`ready.rs`).
    async fn cannot_run(&self, at: usize) -> Option<String> {
        let tool = self.tools.get(at)?.as_ref()?;
        tool.cannot_run_now(&self.steps.get(at)?.args).await
    }

    /// The first step that could not run now, and why. Asked before a `run_steps` starts, so the
    /// owner is not asked for the first half of a job whose second half cannot happen.
    pub(crate) async fn first_that_cannot_run(&self) -> Option<(usize, String)> {
        for at in 0..self.steps.len() {
            if let Some(why) = self.cannot_run(at).await {
                return Some((at, why));
            }
        }
        None
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `call`, the call of step `at`, as part of this batch.
    pub(crate) async fn step<F: Future>(self: &Arc<Self>, at: usize, call: F) -> F::Output {
        {
            let mut state = self.state();
            state.at = at;
            state.ran = false;
        }
        CURRENT.scope(Arc::clone(self), call).await
    }

    /// Whether the last step's tool ran; a refusal or a waiting card leaves this false.
    pub(crate) fn ran(&self) -> bool {
        self.state().ran
    }

    /// Whether the batch's card stopped it.
    pub(crate) fn held(&self) -> bool {
        self.state().held
    }

    /// The steps one card from `at` can stand for: those a card row is enough to judge, and the
    /// reads between them, up to the first that is neither or that could not run now. The gate
    /// has already looked at step `at` itself.
    async fn card_from(&self, approval: &OwnerApproval, at: usize) -> Vec<Step> {
        let mut card = Vec::new();
        for (i, s) in self.steps.iter().enumerate().skip(at) {
            let listed =
                run_steps::batchable(&s.tool, &s.args) || traits::has(&s.tool, Trait::ReadOnly);
            if !listed
                || !matches!(approval.stored_text(&s.tool, &s.args), Ok(None))
                || (i > at && self.cannot_run(i).await.is_some())
            {
                break;
            }
            card.push(s.clone());
        }
        card
    }
}

/// A call got past the gate.
pub(super) fn mark_ran() {
    let _ = CURRENT.try_with(|batch| batch.state().ran = true);
}

/// The batch's answer for a call the gate is about to ask the owner about. `None` when this call
/// is not the batch's to answer, and it gets its own card as ever. Otherwise what
/// [`OwnerApproval::check_asked_noted`] would give: `None` to run, `Some` with what the model is
/// told instead.
pub(super) async fn answer(
    approval: &OwnerApproval,
    tool: &str,
    args: &Value,
    because: &AskedBecause,
    own_note: Option<&str>,
) -> Option<Option<String>> {
    let batch = CURRENT.try_with(Arc::clone).ok()?;
    if own_note.is_some() || !run_steps::batchable(tool, args) {
        return None;
    }
    let at = batch.state().at;
    let step = batch.steps.get(at)?;
    if step.tool != tool || args_digest(&step.args) != args_digest(args) {
        return None;
    }
    {
        let mut state = batch.state();
        if let Some(i) = state.granted.iter().position(|g| *g == at) {
            state.granted.swap_remove(i);
            return Some(None);
        }
    }
    let card = batch.card_from(approval, at).await;
    if card.len() < 2 {
        return None;
    }
    let listed = run_steps::to_args(&card);
    let before = (at > 0).then_some("The calls before these already ran without needing you.");
    let denial = approval
        .check_asked_noted(run_steps::TOOL, &listed, because.clone(), before)
        .await;
    let mut state = batch.state();
    Some(match denial {
        None => {
            state.granted = (at + 1..at + card.len()).collect();
            None
        }
        Some(text) => {
            state.held = true;
            Some(format!(
                "{text}\nThe card covers {} calls and none of them has run. If the owner approves \
                 it, call run_steps with exactly these arguments:\n{listed}",
                card.len()
            ))
        }
    })
}

/// The `run_steps` entry in a chat's tool list. The session runs the steps itself
/// (`session::run_steps`), each through its own governed tool, so this `execute` is never the
/// way in.
pub(crate) struct RunStepsTool;

#[async_trait]
impl AgentTool for RunStepsTool {
    fn name(&self) -> &str {
        run_steps::TOOL
    }

    fn description(&self) -> &str {
        run_steps::DESCRIPTION
    }

    fn parameters(&self) -> Value {
        run_steps::parameters()
    }

    fn category(&self) -> &str {
        "system"
    }

    async fn execute(&self, _id: &str, _args: Value) -> anyhow::Result<ToolResult> {
        anyhow::bail!("run_steps is run by the session")
    }
}
