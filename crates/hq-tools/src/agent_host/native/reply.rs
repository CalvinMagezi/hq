//! What a host says about its agents, read into HQ's own types. A word or field an older host does
//! not send becomes the unknown or empty value.

use super::*;

pub(super) fn status_name(s: &AgentStatus) -> &'static str {
    match s {
        AgentStatus::Idle | AgentStatus::Done => "idle",
        AgentStatus::Working => "working",
        AgentStatus::Blocked => "blocked",
        AgentStatus::Unknown => "unknown",
    }
}

pub(super) fn parse_status(state: Option<&str>) -> AgentStatus {
    match state {
        Some("idle") => AgentStatus::Idle,
        Some("working") => AgentStatus::Working,
        Some("blocked") => AgentStatus::Blocked,
        _ => AgentStatus::Unknown,
    }
}

pub(super) fn parse_awaiting(v: &Value) -> Option<AwaitingAgent> {
    let keys = v.get("env_keys")?.as_array()?;
    Some(AwaitingAgent {
        name: v.get("name")?.as_str()?.to_string(),
        env_keys: keys
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect(),
    })
}

pub(super) fn parse_info(v: &Value) -> Option<AgentInfo> {
    let name = v.get("name")?.as_str()?.to_string();
    let exited = v.get("status").and_then(Value::as_str) == Some("exited");
    let done = v.get("done").and_then(Value::as_bool).unwrap_or(false);
    let status = match parse_status(v.get("state").and_then(Value::as_str)) {
        _ if exited => AgentStatus::Unknown,
        AgentStatus::Idle if done => AgentStatus::Done,
        other => other,
    };
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    Some(AgentInfo {
        kind: text("agent").unwrap_or_default(),
        status,
        pane_id: name.clone(),
        workspace_id: name.clone(),
        cwd: text("cwd").unwrap_or_default(),
        title: text("title").filter(|t| !t.is_empty()),
        // Goes up on each state change; the supervisor alerts once per value.
        state_change_seq: v.get("state_seq").and_then(Value::as_u64).unwrap_or(0),
        launch_pending: false,
        agent_session_id: text("agent_session_id"),
        name: Some(name),
        exited,
        exit_code: v.get("exit_code").and_then(Value::as_u64).map(|c| c as u32),
        rule: text("rule"),
        pending: v
            .get("pending")
            .filter(|p| !p.is_null())
            .and_then(|p| serde_json::from_value(p.clone()).ok()),
        pending_seq: v.get("pending_seq").and_then(Value::as_u64),
        acp: v
            .get("acp")
            .filter(|a| !a.is_null())
            .and_then(|a| serde_json::from_value(a.clone()).ok()),
    })
}
