//! Typed views over `session/update` notifications and permission requests.
//! Each agent words tool calls differently (Hermes and Cursor send `kind` and `locations` or a
//! diff, agy sends `name` and `args`, Copilot puts a diff in `rawInput`), so file paths are
//! gathered from every place seen so far.

use serde_json::Value;

const PATH_KEYS: [&str; 5] = ["path", "Path", "file_path", "filePath", "fileName"];
const EDIT_TOOL_NAMES: [&str; 3] = ["write_file", "edit_file", "apply_patch"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Execute,
    Other,
}

impl ToolKind {
    fn from_wire(kind: Option<&str>, name: Option<&str>) -> Self {
        match kind {
            Some("read") => Self::Read,
            Some("edit") => Self::Edit,
            Some("execute") => Self::Execute,
            _ if name.is_some_and(|n| EDIT_TOOL_NAMES.contains(&n)) => Self::Edit,
            _ => Self::Other,
        }
    }
}

/// Where one step of an agent's plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Doing,
    Done,
}

/// One step of a plan an agent announced. The wording is the agent's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub text: String,
    pub state: StepState,
}

/// Most steps and longest step text kept from one plan, so an agent cannot make the host hold more.
const PLAN_MAX_STEPS: usize = 64;
const PLAN_STEP_MAX_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub kind: ToolKind,
    pub title: String,
    pub paths: Vec<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    AgentText(String),
    Thought(String),
    ToolStart(ToolCall),
    ToolProgress {
        id: String,
        status: Option<String>,
        paths: Vec<String>,
    },
    Usage {
        size: Option<u64>,
        used: Option<u64>,
    },
    /// The agent's whole plan. Each plan update replaces the one before it.
    Plan(Vec<PlanStep>),
    /// An update kind HQ does not act on (titles, commands, config changes, prompt echoes).
    Other(String),
}

/// `params` of a `session/update` notification.
pub fn parse_update(params: &Value) -> Option<Update> {
    let u = params.get("update")?;
    let tag = u.get("sessionUpdate")?.as_str()?;
    Some(match tag {
        "agent_message_chunk" => Update::AgentText(chunk_text(u)),
        "agent_thought_chunk" => Update::Thought(chunk_text(u)),
        "tool_call" => Update::ToolStart(tool_call(u)),
        "tool_call_update" => Update::ToolProgress {
            id: tool_id(u),
            status: str_field(u, "status"),
            paths: touched_paths(u),
        },
        "usage_update" => Update::Usage {
            size: u.get("size").and_then(Value::as_u64),
            used: u.get("used").and_then(Value::as_u64),
        },
        "plan" => Update::Plan(plan_steps(u)),
        other => Update::Other(other.to_owned()),
    })
}

/// The steps of a `plan` update. A step with no text is dropped; an unknown status reads as
/// pending, which is what the protocol calls a step not yet started.
fn plan_steps(u: &Value) -> Vec<PlanStep> {
    u.get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let text: String = e
                .get("content")
                .and_then(Value::as_str)?
                .trim()
                .chars()
                .take(PLAN_STEP_MAX_CHARS)
                .collect();
            let state = match e.get("status").and_then(Value::as_str) {
                Some("completed") => StepState::Done,
                Some("in_progress") => StepState::Doing,
                _ => StepState::Pending,
            };
            (!text.is_empty()).then_some(PlanStep { text, state })
        })
        .take(PLAN_MAX_STEPS)
        .collect()
}

fn chunk_text(u: &Value) -> String {
    u.pointer("/content/text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn tool_id(u: &Value) -> String {
    str_field(u, "toolCallId")
        .or_else(|| str_field(u, "id"))
        .unwrap_or_default()
}

pub(crate) fn tool_call(u: &Value) -> ToolCall {
    let name = str_field(u, "name");
    let title = str_field(u, "title")
        .or_else(|| name.clone())
        .unwrap_or_default();
    ToolCall {
        id: tool_id(u),
        kind: ToolKind::from_wire(u.get("kind").and_then(Value::as_str), name.as_deref()),
        title,
        paths: touched_paths(u),
        status: str_field(u, "status"),
    }
}

/// Every file path a tool call or permission request names, in first-seen order without repeats.
pub fn touched_paths(v: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    let mut push = |p: &str| {
        if !p.is_empty() && !paths.iter().any(|x| x == p) {
            paths.push(p.to_owned());
        }
    };
    for loc in v
        .get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(p) = loc.get("path").and_then(Value::as_str) {
            push(p);
        }
    }
    for item in v
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(p) = item.get("path").and_then(Value::as_str) {
            push(p);
        }
    }
    for args in ["rawInput", "args"] {
        for key in PATH_KEYS {
            if let Some(p) = v.pointer(&format!("/{args}/{key}")).and_then(Value::as_str) {
                push(p);
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn agy_style_tool_call_is_an_edit_by_name() {
        let params = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "c1",
            "name": "write_file", "args": {"Path": "/work/a.txt", "Content": "x"}}});
        let Some(Update::ToolStart(t)) = parse_update(&params) else {
            panic!("no tool")
        };
        assert_eq!(t.kind, ToolKind::Edit);
        assert_eq!(t.paths, vec!["/work/a.txt"]);
        assert_eq!(t.title, "write_file");
    }

    #[test]
    fn locations_and_diffs_are_not_counted_twice() {
        let params = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "c1",
            "locations": [{"path": "/w/a"}], "content": [{"type": "diff", "path": "/w/a"}]}});
        let Some(Update::ToolProgress { paths, .. }) = parse_update(&params) else {
            panic!()
        };
        assert_eq!(paths, vec!["/w/a"]);
    }

    #[test]
    fn unknown_updates_are_kept_by_name() {
        let params = json!({"update": {"sessionUpdate": "available_commands_update"}});
        assert_eq!(
            parse_update(&params),
            Some(Update::Other("available_commands_update".into()))
        );
        assert_eq!(parse_update(&json!({})), None);
    }

    #[test]
    fn a_plan_keeps_its_steps_and_their_states() {
        let params = json!({"update": {"sessionUpdate": "plan", "entries": [
            {"content": "read the code", "priority": "high", "status": "completed"},
            {"content": "  fix it ", "priority": "high", "status": "in_progress"},
            {"content": "run tests", "priority": "low", "status": "pending"},
            {"content": "odd", "status": "whatever"},
            {"content": "   ", "status": "pending"},
            {"status": "pending"}]}});
        let Some(Update::Plan(steps)) = parse_update(&params) else {
            panic!("no plan")
        };
        let got: Vec<_> = steps.iter().map(|s| (s.text.as_str(), s.state)).collect();
        assert_eq!(
            got,
            vec![
                ("read the code", StepState::Done),
                ("fix it", StepState::Doing),
                ("run tests", StepState::Pending),
                ("odd", StepState::Pending),
            ]
        );
    }

    #[test]
    fn a_huge_plan_is_cut_to_the_cap() {
        let entries: Vec<_> = (0..500)
            .map(|i| json!({"content": "x".repeat(1000) + &i.to_string(), "status": "pending"}))
            .collect();
        let params = json!({"update": {"sessionUpdate": "plan", "entries": entries}});
        let Some(Update::Plan(steps)) = parse_update(&params) else {
            panic!("no plan")
        };
        assert_eq!(steps.len(), PLAN_MAX_STEPS);
        assert!(
            steps
                .iter()
                .all(|s| s.text.chars().count() <= PLAN_STEP_MAX_CHARS)
        );
    }
}
