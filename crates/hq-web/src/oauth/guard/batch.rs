//! What the connector guard does differently for `run_steps`: one card lists every step, so a
//! step may be in it only when a card row is all the owner needs to judge it.

use super::{Call, Stop, stored_text};
use crate::WsState;
use hq_mcp::reach::Reach;
use hq_tool_api::registry::ToolRegistry;
use hq_tools::run_steps::{self, Step};

/// Why this `run_steps` call cannot be put to the owner as one card, before anything is asked.
/// `None` for any other tool, and for a batch that can.
pub(super) fn refusal(
    state: &WsState,
    registry: &ToolRegistry,
    call: &Call,
    actor: &str,
    allowed: Option<&[&str]>,
    reach: &Reach,
) -> Option<Stop> {
    if call.tool != run_steps::TOOL {
        return None;
    }
    let steps = run_steps::parse(&call.args).ok()?;
    let why = steps.iter().enumerate().find_map(|(i, step)| {
        let n = i + 1;
        let Step { tool, args } = step;
        if hq_tool_api::aliases::alias_for(tool).is_some() {
            return Some(format!("step {n}: use the tool's current name, not {tool}"));
        }
        if !reach.has(allowed, tool) {
            return Some(format!("step {n}: this connection does not have {tool}"));
        }
        if !hq_mcp::gateway::needs_owner_confirmation(registry, tool, args) {
            return None;
        }
        if let Some(why) = hq_mcp::reach::too_far(&state.db, actor, tool, args) {
            return Some(format!("step {n}: {why}"));
        }
        let one = Call {
            tool: tool.clone(),
            args: args.clone(),
            digest: hq_core::approval_key::args_digest(args),
            via_hq_call: true,
            through_read: false,
            approved: Default::default(),
            why: None,
        };
        let on_its_own =
            !run_steps::batchable(tool, args) || !matches!(stored_text(state, &one), Some(None));
        on_its_own.then(|| {
            format!(
                "step {n}: this {tool} call is put to the owner on its own. Leave it out of \
                 run_steps and call it by itself."
            )
        })
    })?;
    Some(Stop {
        outcome: "refused",
        is_error: true,
        text: format!("{why} Nothing ran and the owner was not asked."),
    })
}

pub(super) fn title(label: &str, call: &Call) -> String {
    match run_steps::parse(&call.args) {
        Ok(steps) if call.tool == run_steps::TOOL => {
            format!("{label} wants to run {} steps", steps.len())
        }
        _ => match hq_tools::request_view::headline(&call.tool, &call.args) {
            Some(does) => format!("{label} wants to {does}"),
            None => format!("{label} wants to run {}", call.tool),
        },
    }
}

/// Added to a "waiting for the owner" answer, so the next approvals come as one.
pub(super) fn hint(tool: &str) -> &'static str {
    if tool == hq_tools::skill_batch::TOOL {
        " If more skill changes are coming, send them together as one skill_manage call with \
         action batch: the owner approves once."
    } else if run_steps::batchable(tool, &serde_json::Value::Null) {
        " If more calls like this are coming, send them together as one hq_call to run_steps: \
         the owner approves once."
    } else {
        ""
    }
}
