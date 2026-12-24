//! Running the calls of a batch (`governance::batch`): a `run_steps` call, or several calls a
//! model made in one reply. Each call runs exactly as it would alone.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use hq_core::types::{SessionEvent, ToolCall, ToolResult, ToolResultContent};
use hq_tool_api::registry::NOT_ASKED;
use hq_tools::run_steps::{self, Step};

use super::AgentSession;
use crate::governance::Batch;
use crate::tools::AgentTool;

/// What one call of an explicit `run_steps` answered.
struct Outcome {
    text: String,
    ok: bool,
}

impl AgentSession {
    /// The `run_steps` tool: the calls in order, stopping at the first that does not run or says
    /// it failed.
    pub(super) async fn run_steps(&self, tc: &ToolCall) -> Result<ToolResult> {
        let steps = match run_steps::parse(&tc.arguments) {
            Ok(steps) => steps,
            Err(why) => return Ok(text(why)),
        };
        if steps
            .iter()
            .any(|s| s.tool == super::drop_output::DROP_TOOL)
        {
            return Ok(text(format!(
                "{} cannot be a step",
                super::drop_output::DROP_TOOL
            )));
        }
        let total = steps.len();
        let batch = {
            let tools = self.tools.lock().await;
            Batch::new(steps.clone(), |name| tools.get_shared(name))
        };
        if let Some((at, why)) = batch.first_that_cannot_run().await {
            return Ok(text(format!(
                "Step {} of {total}, {}, could not run now: {why} {NOT_ASKED} Send the \
                 steps that do not need it on their own.",
                at + 1,
                steps[at].tool
            )));
        }
        let mut report = String::new();
        for (at, Step { tool, args }) in steps.into_iter().enumerate() {
            let n = at + 1;
            self.emit(SessionEvent::ToolProgress {
                tool_name: tc.name.clone(),
                tool_call_id: tc.id.clone(),
                message: format!("step {n} of {total}: {tool}"),
            });
            let call = ToolCall {
                id: format!("{}-{n}", tc.id),
                name: tool.clone(),
                arguments: args,
            };
            let outcome = self.one_step(&batch, at, &call).await;
            report.push_str(&format!(
                "Step {n} of {total}, {tool}:\n{}\n\n",
                outcome.text
            ));
            if !outcome.ok {
                if n < total {
                    report.push_str(&format!(
                        "Stopped at step {n}; the {} after it did not run.",
                        total - n
                    ));
                }
                break;
            }
        }
        Ok(text(report.trim_end().to_string()))
    }

    async fn one_step(&self, batch: &Arc<Batch>, at: usize, call: &ToolCall) -> Outcome {
        match batch.step(at, self.execute_tool_untimed(call)).await {
            Ok(result) => {
                let text = result
                    .content
                    .iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let ok = batch.ran() && !run_steps::failed(&text);
                Outcome { text, ok }
            }
            Err(e) => Outcome {
                text: e.to_string(),
                ok: false,
            },
        }
    }

    /// The batch for the calls of one reply, and which step each call is: the calls that change
    /// something and that one card could stand for. `None` with fewer than two.
    pub(super) fn batch_of(
        calls: &[ToolCall],
        is_readonly: &[bool],
        find: impl Fn(&str) -> Option<Arc<dyn AgentTool>>,
    ) -> Option<(Arc<Batch>, HashMap<usize, usize>)> {
        let mut steps = Vec::new();
        let mut step_of = HashMap::new();
        for (i, tc) in calls.iter().enumerate() {
            if !is_readonly[i] && run_steps::batchable(&tc.name, &tc.arguments) {
                step_of.insert(i, steps.len());
                steps.push(Step {
                    tool: tc.name.clone(),
                    args: tc.arguments.clone(),
                });
            }
        }
        (steps.len() >= 2).then(|| (Batch::new(steps, find), step_of))
    }

    /// Call `i` of a reply: on its own, or as its step of the reply's batch. Once the batch's
    /// card is waiting, the calls it lists do not run.
    pub(super) async fn execute_in_reply(
        &self,
        tc: &ToolCall,
        i: usize,
        batch: Option<&(Arc<Batch>, HashMap<usize, usize>)>,
    ) -> Result<ToolResult> {
        let step = batch.and_then(|(b, step_of)| step_of.get(&i).map(|at| (b, *at)));
        match step {
            Some((batch, _)) if batch.held() => Ok(text(
                "Not run: it is listed on the approval card that is waiting for the owner.".into(),
            )),
            Some((batch, at)) => batch.step(at, self.execute_tool(tc)).await,
            None => self.execute_tool(tc).await,
        }
    }
}

fn text(text: String) -> ToolResult {
    ToolResult {
        content: vec![ToolResultContent {
            r#type: "text".to_string(),
            text,
        }],
        details: None,
        context_modifier: None,
    }
}

#[cfg(test)]
#[path = "run_steps_tests.rs"]
mod tests;
