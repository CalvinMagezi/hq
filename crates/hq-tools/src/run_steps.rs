//! `run_steps`: several tool calls in a fixed order under one approval card.
//!
//! The owner reads every step with its exact arguments and answers once. Nothing about the
//! approval is looser than a single call's: it is bound to this exact list, spent once, and a
//! step that deletes or overwrites, changes HQ itself or speaks for the owner still asks alone.
//!
//! Two front doors share this module. HQ's own chat runs the steps through its governed tools
//! (`hq-agent`'s `governance::batch`), and the MCP gateway runs them for outside agents
//! (`hq-mcp`'s `run_steps`, approved in `hq-web`'s connector guard).

use anyhow::Result;
use async_trait::async_trait;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

pub const TOOL: &str = "run_steps";
/// Steps one card carries. More rows than this do not fit a closed card.
pub const MAX_STEPS: usize = 8;

pub const DESCRIPTION: &str = "Run 2 to 8 tool calls in order under ONE approval card. Use it \
     whenever you already know the next few calls and more than one of them needs the owner \
     (commit, push, open a PR, run commands, change files). Arguments are fixed up front, so \
     only group steps that do not need an earlier step's output. Stops at the first step that \
     fails. Deletes and other one-off decisions still get their own card.";

/// Tools a step can never name: the runner itself, the gateway's own doors and tools that talk
/// to the owner or change what the model sees.
const NEVER_A_STEP: &[&str] = &[
    TOOL,
    "hq_call",
    "hq_read",
    "hq_write",
    "hq_discover",
    "tool_search",
    "ask_owner",
    "owner_ask",
    "request_secret",
    "sign_in_wait",
];

/// The tools whose ask one card for several steps may answer. Every other ask keeps its own
/// card. A new entry needs a card row the owner can read without opening anything else.
const BATCHABLE: &[&str] = &[
    "host_run",
    "host_read",
    "bash",
    "write_file",
    "edit_file",
    "file_edit_batch",
    "list_dir",
    "git_status",
    "git_log",
    "git_diff",
    "git_commit",
    "git_pr",
    "github_write",
    "github_clone",
    "convert_to_markdown",
    "convert_from_markdown",
    "ocr_extract_text",
    "harness_session_spawn",
    "harness_session_send",
    "calendar_create_event",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub tool: String,
    pub args: Value,
}

/// The steps of a `run_steps` call, or why it cannot run as one.
pub fn parse(args: &Value) -> std::result::Result<Vec<Step>, String> {
    let list = args
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("run_steps needs `steps`: a list of {tool, args}")?;
    if list.len() < 2 || list.len() > MAX_STEPS {
        return Err(format!(
            "run_steps takes 2 to {MAX_STEPS} steps; this has {}. Call a single tool directly.",
            list.len()
        ));
    }
    list.iter()
        .enumerate()
        .map(|(i, step)| {
            let n = i + 1;
            let tool = step
                .get("tool")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .ok_or(format!("step {n} has no `tool`"))?;
            if NEVER_A_STEP.contains(&tool) {
                return Err(format!("step {n}: {tool} cannot be a step"));
            }
            let args = match step.get("args") {
                None | Some(Value::Null) => json!({}),
                Some(a @ Value::Object(_)) => a.clone(),
                Some(_) => return Err(format!("step {n}: `args` must be an object")),
            };
            Ok(Step {
                tool: tool.to_string(),
                args,
            })
        })
        .collect()
}

/// The arguments of a `run_steps` call for exactly these steps, in the one shape an approval
/// is bound to.
pub fn to_args(steps: &[Step]) -> Value {
    json!({
        "steps": steps
            .iter()
            .map(|s| json!({"tool": s.tool, "args": s.args}))
            .collect::<Vec<_>>(),
    })
}

/// Whether one card for several steps may answer the ask for this call. A call that loses
/// something (`hq_core::losing`) or starts a helper outside its sandbox always asks alone.
pub fn batchable(tool: &str, args: &Value) -> bool {
    BATCHABLE.contains(&tool)
        && hq_core::losing::tool_verb(tool, args).is_none()
        && !(tool == crate::harness_session::unsandboxed::SPAWN_TOOL
            && crate::harness_session::unsandboxed::requested(args))
}

/// Whether a step that ran says it did not work: a JSON result with `"ok": false`, which is how
/// a command that exited non-zero answers.
pub fn failed(result: &str) -> bool {
    serde_json::from_str::<Value>(result.trim())
        .is_ok_and(|v| v.get("ok") == Some(&Value::Bool(false)))
}

pub fn parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "steps": {
                "type": "array",
                "minItems": 2,
                "maxItems": MAX_STEPS,
                "items": {
                    "type": "object",
                    "properties": {
                        "tool": {"type": "string", "description": "Tool name"},
                        "args": {"type": "object", "description": "That tool's arguments"}
                    },
                    "required": ["tool"]
                }
            }
        },
        "required": ["steps"]
    })
}

/// The catalogue entry, so an outside agent finds `run_steps` with `hq_discover`. The gateway
/// runs the steps itself (`hq-mcp::run_steps`), so this `execute` is never the way in.
#[derive(Debug, Default)]
pub struct RunStepsTool;

#[async_trait]
impl HqTool for RunStepsTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        DESCRIPTION
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("batch several tool calls, approve once, one approval for many steps")
    }

    fn parameters(&self) -> Value {
        parameters()
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        anyhow::bail!("run_steps runs only through hq_call or hq_write")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Value {
        json!({"steps": [
            {"tool": "git_status"},
            {"tool": "git_commit", "args": {"message": "x"}},
        ]})
    }

    #[test]
    fn parses_and_keeps_one_shape() {
        let steps = parse(&two()).unwrap();
        assert_eq!(steps[0].args, json!({}));
        assert_eq!(parse(&to_args(&steps)).unwrap(), steps);
    }

    #[test]
    fn refuses_what_is_not_a_batch() {
        for bad in [
            json!({}),
            json!({"steps": [{"tool": "git_status"}]}),
            json!({"steps": vec![json!({"tool": "git_status"}); MAX_STEPS + 1]}),
            json!({"steps": [{"tool": "git_status"}, {"tool": "run_steps"}]}),
            json!({"steps": [{"tool": "git_status"}, {"tool": "ask_owner"}]}),
            json!({"steps": [{"tool": "git_status"}, {"args": {}}]}),
            json!({"steps": [{"tool": "git_status"}, {"tool": "bash", "args": "ls"}]}),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_step_that_loses_something_asks_alone() {
        assert!(batchable("bash", &json!({"command": "cargo test"})));
        assert!(!batchable("bash", &json!({"command": "rm -rf build"})));
        assert!(!batchable("task_delete", &json!({"id": "t"})));
        assert!(!batchable("pr_merge", &json!({})));
        assert!(!batchable(
            "harness_session_spawn",
            &json!({"sandbox": "off"})
        ));
    }

    #[test]
    fn a_non_zero_exit_is_a_failed_step() {
        assert!(failed(r#"{"ok": false, "exit_code": 1}"#));
        assert!(!failed(r#"{"ok": true}"#));
        assert!(!failed("done"));
    }
}
