//! The one narrow thing a pane's own token may do on the control socket.

use super::body;
use crate::proto::ErrorBody;
use serde_json::Value;

/// What a pane's token may call, for its own agent only.
const PANE_METHODS: [&str; 2] = ["agent.report", "agent.session_credentials"];

/// A pane's token reaches `agent.report` and `agent.session_credentials` for its own agent and
/// nothing else: the name is filled in from the token, and naming another agent is refused.
pub(super) fn confine_to_pane(
    own: &str,
    method: &str,
    params: &mut Value,
) -> Result<(), ErrorBody> {
    if !PANE_METHODS.contains(&method) {
        return Err(body(
            "forbidden",
            "a pane token may only call agent.report or agent.session_credentials for its own agent",
        ));
    }
    let Some(obj) = params.as_object_mut() else {
        return Err(body("invalid_params", "params must be an object"));
    };
    match obj.get("name").and_then(Value::as_str) {
        Some(other) if other != own => Err(body(
            "forbidden",
            "a pane token may only report on its own agent",
        )),
        _ => {
            obj.insert("name".into(), Value::String(own.to_string()));
            Ok(())
        }
    }
}
