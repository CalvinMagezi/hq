//! `read_script`: the model writes a short Rhai script that makes several reads, and only what
//! the script returns goes back to it. It saves the model call, and the resent prompt, that each
//! read in a chain would otherwise cost.
//!
//! A script can do nothing a direct call cannot. Each `tool(name, args)` runs the session's own
//! governed tool, so permissions, taint, egress folder rules, redaction and the usage log apply
//! exactly as if the model had made the call. Only search, list and read tools are callable
//! (`hq_tools::read_runs::is_read_tool`, and the tool must also call itself read-only). The
//! script engine has no files, network, modules or `eval`, and is bounded in calls, steps and
//! sizes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use hq_core::types::{SessionEvent, ToolCall, ToolDefinition, ToolResult, ToolResultContent};
use rhai::{Dynamic, Engine, EvalAltResult, Position};
use serde_json::{Value, json};

use super::AgentSession;
use crate::governance::GovernedRegistry;

pub(super) const SCRIPT_TOOL: &str = "read_script";
const MAX_SCRIPT_CHARS: usize = 8_000;
const MAX_CALLS: usize = 20;
const MAX_OPERATIONS: u64 = 500_000;
const MAX_STRING: usize = 4_000_000;
const MAX_ITEMS: usize = 20_000;
const MAX_OUTPUT_CHARS: usize = 30_000;
/// A text answer this short is often a refusal or "nothing found", so it is shown to the model
/// even when the script dropped it.
const SHOWN_ANSWER_CHARS: usize = 400;

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        name: SCRIPT_TOOL.to_string(),
        // Rides in every request on the phone too, so keep it short.
        description: "Run a Rhai script that makes several reads and returns only what you need: \
            for a read that depends on the one before, or a small part of each. tool(name, args) \
            runs a search, list or read tool, same rules, and returns its result (parsed JSON or \
            text). The last expression comes back. Objects are #{key: value}. Example: \
            let r = tool(\"vault_search\", #{query: \"lease\"}); \
            tool(\"vault_read\", #{path: r.results[0].path})"
            .to_string(),
        parameters: json!({
            "type": "object",
            "required": ["script"],
            "properties": {
                "script": {"type": "string"}
            }
        }),
    }
}

/// One `tool` call from the script, answered by the session.
struct Request {
    name: String,
    args: Value,
    reply: mpsc::SyncSender<Result<String, String>>,
}

/// What a finished script hands back.
struct Outcome {
    value: Result<String, String>,
    printed: String,
}

/// Stops the script when the turn that started it is dropped (Stop, or a timeout).
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn fail(message: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(
        Dynamic::from(message.into()),
        Position::NONE,
    ))
}

fn text_of(value: &Dynamic) -> String {
    if value.is_unit() {
        return String::new();
    }
    if value.is_string() {
        return value.clone().into_string().unwrap_or_default();
    }
    match rhai::serde::from_dynamic::<Value>(value) {
        Ok(v) => v.to_string(),
        Err(_) => value.to_string(),
    }
}

/// Keep at most `MAX_OUTPUT_CHARS`, saying so when some was cut.
fn capped(mut text: String) -> String {
    if let Some((cut, _)) = text.char_indices().nth(MAX_OUTPUT_CHARS) {
        text.truncate(cut);
        text.push_str("\n[cut: return less from the script]");
    }
    text
}

/// Run the script. Blocking: every `tool` call waits for the session to answer it.
fn evaluate(
    script: &str,
    requests: tokio::sync::mpsc::UnboundedSender<Request>,
    stop: Arc<AtomicBool>,
) -> Outcome {
    let printed = Arc::new(Mutex::new(String::new()));
    let mut engine = Engine::new();
    engine.set_max_operations(MAX_OPERATIONS);
    engine.set_max_call_levels(32);
    engine.set_max_expr_depths(64, 32);
    engine.set_max_string_size(MAX_STRING);
    engine.set_max_array_size(MAX_ITEMS);
    engine.set_max_map_size(MAX_ITEMS);
    engine.disable_symbol("eval");
    engine.on_progress(move |_| stop.load(Ordering::Relaxed).then_some(Dynamic::UNIT));

    let sink = printed.clone();
    engine.on_print(move |line| {
        if let Ok(mut out) = sink.lock()
            && out.len() < MAX_STRING
        {
            out.push_str(line);
            out.push('\n');
        }
    });
    engine.on_debug(|_, _, _| {});

    let calls = Arc::new(Mutex::new(0usize));
    let call = move |name: &str, args: Value| -> Result<Dynamic, Box<EvalAltResult>> {
        {
            let mut made = calls.lock().map_err(|_| fail("script state lost"))?;
            *made += 1;
            if *made > MAX_CALLS {
                return Err(fail(format!("a script may make at most {MAX_CALLS} calls")));
            }
        }
        let (reply, answer) = mpsc::sync_channel(1);
        requests
            .send(Request {
                name: name.to_string(),
                args,
                reply,
            })
            .map_err(|_| fail("stopped"))?;
        let text = answer.recv().map_err(|_| fail("stopped"))?.map_err(fail)?;
        match serde_json::from_str::<Value>(&text) {
            Ok(v @ (Value::Object(_) | Value::Array(_))) => rhai::serde::to_dynamic(v),
            _ => Ok(Dynamic::from(text)),
        }
    };
    let bare = call.clone();
    engine.register_fn("tool", move |name: &str| bare(name, json!({})));
    engine.register_fn("tool", move |name: &str, args: rhai::Map| {
        let args = rhai::serde::from_dynamic::<Value>(&Dynamic::from_map(args))?;
        call(name, args)
    });

    let value = engine
        .eval::<Dynamic>(script)
        .map(|v| text_of(&v))
        .map_err(|e| e.to_string());
    let printed = printed.lock().map(|p| p.clone()).unwrap_or_default();
    Outcome { value, printed }
}

/// The top of a result, so a script that guessed a field name wrong can be fixed in one go.
fn shape_of(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => {
            let fields: Vec<String> = map
                .iter()
                .map(|(k, v)| match v {
                    Value::Array(a) => match a.first().and_then(Value::as_object) {
                        Some(o) => format!(
                            "{k}: [{{{}}}]",
                            o.keys().cloned().collect::<Vec<_>>().join(", ")
                        ),
                        None => format!("{k}: []"),
                    },
                    _ => k.clone(),
                })
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Ok(Value::Array(_)) => "an array".to_string(),
        _ => "text".to_string(),
    }
}

impl AgentSession {
    pub fn set_read_script(&mut self, on: bool) {
        self.read_script = on;
    }

    /// Whether this request declares the tool. Depends only on session setup, so it is the same
    /// on every request.
    pub(super) fn offers_read_script(&self, tools: &GovernedRegistry) -> bool {
        self.read_script && tools.names().any(hq_tools::read_runs::is_read_tool)
    }

    /// Answer one `read_script` call.
    pub(super) async fn run_read_script(&self, tc: &ToolCall) -> ToolResult {
        let script = tc.arguments["script"].as_str().unwrap_or_default();
        let (text, context_modifier) = if !self.read_script {
            ("read_script is turned off.".to_string(), None)
        } else if script.trim().is_empty() {
            ("Error: read_script needs a script.".to_string(), None)
        } else if script.chars().count() > MAX_SCRIPT_CHARS {
            (
                format!("Error: the script is over {MAX_SCRIPT_CHARS} characters."),
                None,
            )
        } else {
            self.drive_script(&tc.id, script.to_string()).await
        };
        ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".to_string(),
                text,
            }],
            details: None,
            context_modifier,
        }
    }

    async fn drive_script(&self, outer_id: &str, script: String) -> (String, Option<String>) {
        let (requests, mut inbox) = tokio::sync::mpsc::unbounded_channel::<Request>();
        let stop = Arc::new(AtomicBool::new(false));
        let _guard = StopOnDrop(stop.clone());
        let running = tokio::task::spawn_blocking(move || evaluate(&script, requests, stop));

        let mut seen: Vec<String> = Vec::new();
        let mut short_answers: Vec<(String, String)> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut made = 0usize;
        // Ends when the script does: its engine holds the only senders.
        while let Some(Request { name, args, reply }) = inbox.recv().await {
            made += 1;
            let call = ToolCall {
                id: format!("{outer_id}.{made}"),
                name,
                arguments: args,
            };
            let answer = self.script_call(&call).await;
            if let Ok((text, note)) = &answer {
                seen.push(format!("{} -> {}", call.name, shape_of(text)));
                if text.len() <= SHOWN_ANSWER_CHARS && serde_json::from_str::<Value>(text).is_err()
                {
                    short_answers.push((call.name.clone(), text.clone()));
                }
                if let Some(note) = note
                    && !notes.contains(note)
                {
                    notes.push(note.clone());
                }
            }
            let _ = reply.send(answer.map(|(text, _)| text));
        }

        let mut out = match running.await {
            Ok(Outcome { value, printed }) => match value {
                Ok(value) => format!("{printed}{value}"),
                Err(e) => {
                    let mut out = format!("{printed}Script error: {e}");
                    if !seen.is_empty() {
                        out.push_str(&format!("\nResults so far: {}", seen.join("; ")));
                    }
                    out
                }
            },
            Err(e) => format!("Script error: it stopped unexpectedly ({e})."),
        };
        for (name, text) in short_answers {
            if !out.contains(&text) {
                out.push_str(&format!("\n{name} answered: {text}"));
            }
        }
        if out.trim().is_empty() {
            out = "The script returned nothing. End it with the value you want.".to_string();
        }
        let notes = (!notes.is_empty()).then(|| notes.join("\n\n"));
        (capped(out), notes)
    }

    /// Run one read for a script: its result text and any note the tool wants the model to see.
    async fn script_call(&self, call: &ToolCall) -> Result<(String, Option<String>), String> {
        let allowed = hq_tools::read_runs::is_read_tool(&call.name)
            && self
                .tools
                .lock()
                .await
                .get(&call.name)
                .is_some_and(|t| t.is_read_only());
        if !allowed {
            return Err(format!(
                "`{}` cannot be called from a script: only search, list and read tools this chat \
                 has. Call it directly.",
                call.name
            ));
        }
        self.emit(SessionEvent::ToolStart {
            tool_name: call.name.clone(),
            tool_call_id: call.id.clone(),
            arguments: call.arguments.clone(),
        });
        let result = self.run_registered_tool(call).await;
        let (text, note) = Self::format_tool_result(&result);
        self.emit(SessionEvent::ToolEnd {
            tool_name: call.name.clone(),
            tool_call_id: call.id.clone(),
            result: text.clone(),
        });
        result.map(|_| (text, note)).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "read_script_tests.rs"]
mod tests;
