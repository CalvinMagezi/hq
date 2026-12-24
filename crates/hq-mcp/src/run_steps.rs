//! `run_steps` for outside agents: each step runs exactly as its own `hq_call` would, with the
//! same scope, marks and logging, in order, until one fails. Approval is the transport's job
//! (`hq-web`'s connector guard asks once for the whole list before this runs).

use hq_tool_api::registry::ToolRegistry;
use hq_tools::run_steps::{self, Step};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

use crate::gateway::{Caller, handle_call_as};

pub(crate) async fn run(
    registry: &ToolRegistry,
    args: &Value,
    db: &hq_db::Database,
    allowed: Option<&[&str]>,
    caller: Caller<'_>,
) -> Result<CallToolResult, ErrorData> {
    // A helper's own connection is held to what it may start; a batch must not lose that mark.
    if hq_tools::harness_session::spawned_session(args).is_some() {
        return Err(ErrorData::invalid_params(
            "run_steps is not for a helper's connection; make the calls one at a time",
            None,
        ));
    }
    let steps = run_steps::parse(args).map_err(|why| ErrorData::invalid_params(why, None))?;
    let total = steps.len();
    let mut done = Vec::with_capacity(total);
    let mut stopped = false;
    for (i, Step { tool, args }) in steps.into_iter().enumerate() {
        let call = json!({ "tool": tool, "args": args });
        let (text, ok) = match call.as_object() {
            Some(call) => {
                match Box::pin(handle_call_as(registry, Some(call), db, allowed, caller)).await {
                    Ok(result) => {
                        let text = text_of(&result);
                        let ok = result.is_error != Some(true) && !run_steps::failed(&text);
                        (text, ok)
                    }
                    Err(e) => (e.message.to_string(), false),
                }
            }
            None => ("this step is not a call".into(), false),
        };
        // As data, not as a quoted string: escaping it again costs the reader a fifth more.
        let result = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
        done.push(json!({ "step": i + 1, "tool": tool, "ok": ok, "result": result }));
        if !ok {
            stopped = true;
            break;
        }
    }
    let ran = done.len();
    let body = json!({
        "steps": done,
        "not_run": total - ran,
    })
    .to_string();
    let content = vec![ContentBlock::text(body)];
    Ok(if stopped {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    })
}

fn text_of(result: &CallToolResult) -> String {
    serde_json::to_value(&result.content)
        .ok()
        .and_then(|v| {
            v.as_array().map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        })
        .unwrap_or_default()
}
