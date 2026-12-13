//! `drop_tool_output`: lets the model drop a stale tool result from the live context.
//!
//! The full text goes to the spill store (`hq_tools::spill`) and the result becomes a short stub
//! that names the ref, so `tool_output_read` brings it back. It is a built-in like `tool_search`:
//! the call is answered in `process_tool_results`, which is the one place that may change the
//! history.
//!
//! What it never touches: anything but `MessageRole::Tool` messages, the tool call itself, and
//! this step's results. Taint, provenance and approvals are not read from message text (the
//! `TaintTracker` is marked when a tool returns, and owner approvals key on the call), so a stub
//! weakens none of them. Reading a spill back through `tool_output_read` is an untrusted source,
//! so reading a dropped result again taints the session, as it does for any spill.
//!
//! Which sessions get it: those built by `SessionBuilder` with `context_fold.drop_tool_output` on,
//! that know their vault and have `tool_output_read` registered, live or unattended. Sub-agents
//! (`AgentService`) never turn it on. The answer is fixed per session because the tool's schema
//! is part of the cached request prefix.

use hq_core::types::{ChatMessage, MessageRole, ToolDefinition};
use serde_json::{Value, json};
use tracing::debug;

use super::{AgentSession, message_token_estimate};
use crate::governance::GovernedRegistry;

pub(super) const DROP_TOOL: &str = "drop_tool_output";
const STUB_PREFIX: &str = "[Output dropped";
const READ_TOOL: &str = "tool_output_read";
/// Results shorter than this are not worth listing.
const MIN_LISTED_TOKENS: usize = 150;
const MAX_LISTED: usize = 25;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        name: DROP_TOOL.to_string(),
        description: "Drop stale tool results from your context to free space. Call with no ids \
            to list them with their sizes. A dropped result is kept; tool_output_read returns it."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "ids": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Tool call ids. Leave out to list what can be dropped."
                }
            }
        }),
    }
}

impl AgentSession {
    pub fn set_drop_tool_output(&mut self, on: bool) {
        self.drop_tool_output = on;
    }

    /// Whether this request declares the tool. Depends only on session setup, so it is the same
    /// on every request.
    pub(super) fn offers_drop_tool(&self, tools: &GovernedRegistry) -> bool {
        self.drop_tool_output && self.vault_path.is_some() && tools.get(READ_TOOL).is_some()
    }

    /// Answer a `drop_tool_output` call. `step_start` is the first history index of this step's
    /// results, which the model has not seen yet.
    pub(super) fn drop_tool_output(&mut self, args: &Value, step_start: usize) -> String {
        let has_read_tool = self
            .tools
            .try_lock()
            .map(|t| t.get(READ_TOOL).is_some())
            .unwrap_or(false);
        let Some(vault) = self.vault_path.clone().filter(|_| self.drop_tool_output) else {
            return "Nothing dropped: this session cannot keep dropped output.".to_string();
        };
        if !has_read_tool {
            return "Nothing dropped: this session has no tool_output_read to read it back."
                .to_string();
        }
        let ids: Vec<&str> = args
            .get("ids")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return self.droppable_listing(step_start);
        }

        let (mut freed, mut dropped, mut notes) = (0usize, 0usize, Vec::new());
        for id in ids {
            let Some(i) = self.messages[..step_start]
                .iter()
                .position(|m| m.role == MessageRole::Tool && m.tool_call_id.as_deref() == Some(id))
            else {
                let seen = self.messages[step_start..]
                    .iter()
                    .any(|m| m.tool_call_id.as_deref() == Some(id));
                notes.push(if seen {
                    format!("{id}: not dropped, you have not seen this result yet")
                } else {
                    format!("{id}: not dropped, no tool result has this id")
                });
                continue;
            };
            let msg = &self.messages[i];
            if msg.content.starts_with(STUB_PREFIX) {
                notes.push(format!("{id}: already dropped"));
                continue;
            }
            if !msg.image_parts.is_empty() {
                notes.push(format!("{id}: not dropped, it carries a picture"));
                continue;
            }
            let tool = self.tool_name_for(i, id);
            let r = match hq_tools::spill::write(&vault, &self.session_id, &tool, &msg.content) {
                Ok(r) => r,
                Err(e) => {
                    debug!(error = %e, "drop_tool_output: could not spill");
                    notes.push(format!("{id}: not dropped, the output could not be kept"));
                    continue;
                }
            };
            let was = self.message_tokens[i];
            let stub = format!(
                "{STUB_PREFIX} by you: {tool}, about {was} tokens, kept as {r}. \
                 tool_output_read(\"{r}\") returns it.]"
            );
            self.messages[i].content = stub;
            let now = message_token_estimate(&self.messages[i]);
            self.message_tokens[i] = now;
            freed += was.saturating_sub(now);
            dropped += 1;
        }
        if dropped > 0 {
            // A summary computed before the drop covers text that no longer reads the same.
            self.compaction_generation += 1;
        }
        let mut out = format!("Dropped {dropped} result(s), freed about {freed} tokens.");
        for n in notes {
            out.push_str("\n- ");
            out.push_str(&n);
        }
        out
    }

    /// The name of the tool whose call `id` was, from the assistant message before result `at`.
    fn tool_name_for(&self, at: usize, id: &str) -> String {
        self.messages[..at]
            .iter()
            .rev()
            .flat_map(|m| m.tool_calls.iter())
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "tool".to_string())
    }

    fn droppable_listing(&self, step_start: usize) -> String {
        let mut rows: Vec<(usize, String, String)> = self.messages[..step_start]
            .iter()
            .enumerate()
            .filter(|(_, m)| droppable(m))
            .filter_map(|(i, m)| {
                let id = m.tool_call_id.clone()?;
                let tokens = self.message_tokens[i];
                (tokens >= MIN_LISTED_TOKENS).then(|| (tokens, self.tool_name_for(i, &id), id))
            })
            .collect();
        if rows.is_empty() {
            return "No tool results are big enough to be worth dropping.".to_string();
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let mut out = String::from("Tool results you can drop (id, tool, about tokens):");
        for (tokens, tool, id) in rows.into_iter().take(MAX_LISTED) {
            out.push_str(&format!("\n- {id}, {tool}, {tokens}"));
        }
        out
    }
}

fn droppable(m: &ChatMessage) -> bool {
    m.role == MessageRole::Tool && m.image_parts.is_empty() && !m.content.starts_with(STUB_PREFIX)
}

#[cfg(test)]
#[path = "drop_output_tests.rs"]
mod tests;
