//! Loading a tool without changing the request's front.
//!
//! A provider's prompt cache reads a request from its first byte, and the tool list comes first.
//! So a tool that `tool_search` adds to that list makes the provider read the whole chat again,
//! at full price, on the next call. With `context_fold.stable_tools` on, the list stays as it was:
//! the search answers with the tool's full schema as text, and the model runs the tool through
//! one tool that is always declared, `call_tool`.
//!
//! The history keeps the call as the model wrote it, since the provider has that text cached.
//! Everything else (the rules, the approval cards, the steps the owner sees, the usage log) gets
//! the real tool's name and arguments, so nothing can be done this way that a direct call cannot.

use std::collections::HashMap;

use hq_core::types::{ToolCall, ToolDefinition};
use serde_json::{Value, json};

use super::AgentSession;

pub(super) const CALL_TOOL: &str = "call_tool";

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        name: CALL_TOOL.to_string(),
        // Rides in every request, so keep it short.
        description: "Run a deferred tool that tool_search gave you the schema of. A tool in \
            this list is called directly, not through here."
            .to_string(),
        parameters: json!({
            "type": "object",
            "required": ["name", "args"],
            "properties": {
                "name": {"type": "string", "description": "The tool's name"},
                "args": {"type": "object", "description": "The tool's own arguments, as in its schema"}
            }
        }),
    }
}

/// The tool a `call_tool` call is for, or what is wrong with it.
fn real_call(call: &ToolCall) -> Result<ToolCall, &'static str> {
    let name = call.arguments["name"].as_str().map_or("", str::trim);
    if name.is_empty() || name == CALL_TOOL {
        return Err(
            "Not run: put the name of the tool to run in `name`, and its arguments in `args`.",
        );
    }
    let arguments = match &call.arguments["args"] {
        Value::Null => json!({}),
        // Some models write the object as a JSON string.
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        args => args.clone(),
    };
    if !arguments.is_object() {
        return Err("Not run: `args` is not a JSON object. Send the call again with one.");
    }
    Ok(ToolCall {
        id: call.id.clone(),
        name: name.to_string(),
        arguments,
    })
}

impl AgentSession {
    /// Keep the tool list as it is when a tool is loaded; see the `stable_tools` field.
    pub fn set_stable_tools(&mut self, on: bool) {
        self.stable_tools = on;
    }

    /// The calls to run for what the model asked: each `call_tool` becomes the call it stands for.
    /// One that cannot be read is added to `unreadable`, with what to tell the model.
    pub(super) fn calls_to_run(
        &self,
        calls: Vec<ToolCall>,
        unreadable: &mut HashMap<String, String>,
    ) -> Vec<ToolCall> {
        if !self.stable_tools {
            return calls;
        }
        calls
            .into_iter()
            .map(|call| {
                if call.name != CALL_TOOL || unreadable.contains_key(&call.id) {
                    return call;
                }
                real_call(&call).unwrap_or_else(|why| {
                    unreadable.insert(call.id.clone(), why.to_string());
                    call
                })
            })
            .collect()
    }
}
