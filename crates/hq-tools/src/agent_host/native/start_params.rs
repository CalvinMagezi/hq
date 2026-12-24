//! What a start sends the host: the fields of `agent.spawn`, leaving out what an older host would
//! refuse, and the plain words for a host too old to start the agent at all.

use super::*;
use crate::agent_host::shell_line;

/// A strict launch the host could not isolate. A host that predates isolation rejects the
/// `isolate` field with a bare serde message; say what is wrong and what to do.
pub(super) fn isolation_error(kind: &str, error: AgentHostError) -> AgentHostError {
    let detail = match &error {
        AgentHostError::Api { code, message } if message.contains("unknown field `isolate`") => {
            format!("({code}: it predates MCP isolation; update it with host_update)")
        }
        other => format!("({other})"),
    };
    AgentHostError::Api {
        code: "isolation_failed".into(),
        message: format!(
            "this host could not keep the owner's own MCP servers and connectors from a strict '{kind}' helper {detail}, so it was not started"
        ),
    }
}

/// A host built before ACP support rejects the `transport` field of `agent.spawn` with a bare
/// serde message; say what is actually wrong.
pub(super) fn older_host_hint(error: AgentHostError, host: String) -> AgentHostError {
    match &error {
        AgentHostError::Api { code, message }
            if code == "invalid_params" && message.contains("unknown field `transport`") =>
        {
            let hint = format!(
                "host '{host}' runs an hq-host without ACP support: update it, or run this agent in a terminal"
            );
            AgentHostError::Api {
                code: code.clone(),
                message: hint,
            }
        }
        _ => error,
    }
}

pub(super) fn acp_spawn_params(
    req: &LaunchRequest,
    argv: &[String],
    sandbox: &Option<Value>,
    idle_ttl_secs: Option<u64>,
) -> Value {
    let env: serde_json::Map<String, Value> = req
        .env
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    let mut params = json!({
        "name": req.name, "argv": argv, "cwd": req.cwd, "agent": req.kind, "env": env,
        "sandbox": sandbox, "idle_ttl_secs": idle_ttl_secs, "transport": "acp",
    });
    // Only what is set is sent: a host that predates a field rejects the key even when it is null.
    if let Some(m) = &req.mcp {
        params["mcp"] = json!({ "url": m.url, "token": m.token });
    }
    if let Some(model) = &req.acp_model {
        params["model"] = json!(model);
    }
    add_meta(&mut params, req);
    params
}

/// The starter's note about the agent, sent only when there is one.
pub(super) fn add_meta(params: &mut Value, req: &LaunchRequest) {
    if req.meta.is_empty() {
        return;
    }
    let meta: serde_json::Map<String, Value> = req
        .meta
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    params["meta"] = Value::Object(meta);
}

/// A host that predates `meta` refuses the whole spawn for the unknown field. The note is only
/// a label, so the spawn goes ahead without it.
pub(super) fn without_meta(params: &Value, error: &AgentHostError) -> Option<Value> {
    let refused = matches!(error, AgentHostError::Api { code, .. } if code == "invalid_params");
    if !refused || params.get("meta").is_none() {
        return None;
    }
    let mut plain = params.clone();
    plain.as_object_mut()?.remove("meta");
    Some(plain)
}

/// The program and arguments to start. A wrapper command runs through a shell,
/// the same way a person types it into a pane.
pub(super) fn argv_for(req: &LaunchRequest) -> Vec<String> {
    match &req.command {
        Some(command) => vec!["sh".into(), "-c".into(), shell_line(command, &req.args)],
        None => std::iter::once(binary_for(&req.kind))
            .chain(req.args.iter().cloned())
            .collect(),
    }
}

pub(super) fn binary_for(kind: &str) -> String {
    match kind {
        "cursor" => "cursor-agent".into(),
        other => other.into(),
    }
}
