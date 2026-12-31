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
use serde_json::{Map, Value, json};

use super::AgentSession;
use crate::tools::ToolRegistry;

pub(super) const CALL_TOOL: &str = "call_tool";

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        name: CALL_TOOL.to_string(),
        // Rides in every request, so keep it short.
        description: "Run a deferred tool whose schema you were given, by tool_search or a note. \
            A tool in this list is called directly, not through here."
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

const NO_NAME: &str =
    "Not run: put the name of the tool to run in `name`, and its arguments in `args`.";

/// What the model gave the tool: `args`, or `arguments` as some providers name it, or else
/// whatever it put beside `name`.
fn arguments_of(call: &ToolCall) -> Value {
    let named = match &call.arguments["args"] {
        Value::Null => &call.arguments["arguments"],
        args => args,
    };
    match named {
        Value::Null => {
            let mut beside = call.arguments.as_object().cloned().unwrap_or_default();
            beside.remove("name");
            beside.remove("args");
            beside.remove("arguments");
            Value::Object(beside)
        }
        // Some models write the object as a JSON string.
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        args => args.clone(),
    }
}

fn name_of(call: &ToolCall) -> &str {
    call.arguments["name"].as_str().map_or("", str::trim)
}

/// Whether `args` could be a call to this tool: only arguments it has, all it requires, and
/// listed values where it lists them.
pub(super) fn fits(def: &ToolDefinition, args: &Map<String, Value>) -> bool {
    let Some(known) = def.parameters["properties"].as_object() else {
        return false;
    };
    let has_required = def.parameters["required"].as_array().is_none_or(|all| {
        all.iter()
            .filter_map(Value::as_str)
            .all(|key| args.contains_key(key))
    });
    has_required
        && args.iter().all(|(key, value)| {
            known.get(key).is_some_and(|schema| {
                schema["enum"]
                    .as_array()
                    .is_none_or(|listed| listed.contains(value))
            })
        })
}

/// The tool a `call_tool` call is for, or what is wrong with it.
fn real_call(call: &ToolCall) -> Result<ToolCall, &'static str> {
    let name = name_of(call);
    if name.is_empty() || name == CALL_TOOL {
        return Err(NO_NAME);
    }
    let arguments = arguments_of(call);
    if !arguments.is_object() {
        return Err("Not run: `args` is not a JSON object. Send the call again with one.");
    }
    Ok(ToolCall {
        id: call.id.clone(),
        name: name.to_string(),
        arguments,
    })
}

/// Tools named in a refusal at most; more than that says nothing.
const MAX_SUGGESTED: usize = 6;

/// [`NO_NAME`], with the tools that change things and could take `args`. None is run for the model.
fn who_takes(tools: &ToolRegistry, args: &Map<String, Value>) -> String {
    let mut names: Vec<&str> = tools
        .names()
        .filter(|name| *name != CALL_TOOL)
        .filter(|name| tools.definition_for(name).is_some_and(|d| fits(&d, args)))
        .collect();
    names.sort_unstable();
    match names.len() {
        1..=MAX_SUGGESTED => format!("{NO_NAME} These take such arguments: {}.", names.join(", ")),
        _ => NO_NAME.to_string(),
    }
}

impl AgentSession {
    /// Keep the tool list as it is when a tool is loaded; see the `stable_tools` field.
    pub fn set_stable_tools(&mut self, on: bool) {
        self.stable_tools = on;
    }

    /// The calls to run for what the model asked: each `call_tool` becomes the call it stands for.
    /// One that cannot be read is added to `unreadable`, with what to tell the model.
    pub(super) async fn calls_to_run(
        &self,
        calls: Vec<ToolCall>,
        unreadable: &mut HashMap<String, String>,
    ) -> Vec<ToolCall> {
        if !self.stable_tools {
            return calls;
        }
        let mut run = Vec::with_capacity(calls.len());
        for call in calls {
            if call.name != CALL_TOOL || unreadable.contains_key(&call.id) {
                run.push(call);
                continue;
            }
            let read = match real_call(&call) {
                Err(_) if name_of(&call).is_empty() => self.name_from_args(&call).await,
                read => read.map_err(str::to_string),
            };
            match read {
                Ok(found) => {
                    self.note_ready_hint_used(&found.name);
                    run.push(found);
                }
                Err(why) => {
                    unreadable.insert(call.id.clone(), why);
                    run.push(call);
                }
            }
        }
        run
    }

    /// Models sometimes leave `name` out and send only `args`, and a refusal costs a whole model
    /// call. When the arguments fit one deferred tool that only reads, run that one: a wrong
    /// guess changes nothing, and it meets the same rules as any call.
    async fn name_from_args(&self, call: &ToolCall) -> Result<ToolCall, String> {
        let arguments = arguments_of(call);
        // One argument says too little about which tool was meant.
        let Some(args) = arguments.as_object().filter(|args| args.len() > 1) else {
            return Err(NO_NAME.to_string());
        };
        let tools = self.tools.lock().await;
        let mut fitting: Vec<String> = tools
            .deferred_catalog()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| tools.get(name).is_some_and(|t| t.is_read_only()))
            .filter(|name| tools.definition_for(name).is_some_and(|d| fits(&d, args)))
            .collect();
        fitting.sort();
        match fitting.as_slice() {
            // Nothing that only reads takes these. Say what does, so the next call can name it.
            [] => Err(who_takes(&tools, args)),
            [name] => Ok(ToolCall {
                id: call.id.clone(),
                name: name.clone(),
                arguments,
            }),
            several => Err(format!(
                "Not run: `name` is missing and these fit: {}. Send it again with one.",
                several.join(", ")
            )),
        }
    }
}
