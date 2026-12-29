//! Starting one command in a pane of the host, with no agent in it (`CommandRun`).

use serde_json::{Value, json};

use super::{AgentHostError, NativeBackend, SETUP_CWD};
use crate::agent_host::backend::CommandRun;

impl NativeBackend {
    pub(super) fn spawn_command(&self, run: &CommandRun) -> Result<(), AgentHostError> {
        let env: serde_json::Map<String, Value> = run
            .env
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let meta: serde_json::Map<String, Value> = run
            .meta
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        // No agent kind, so the host reads no state from it; the sandbox is the one every
        // agent on this host starts under. `meta` is left out when empty, for older hosts.
        let sandbox = self.command_sandbox(run)?;
        let mut params = json!({
            "name": run.name, "argv": run.argv,
            "cwd": run.cwd.as_deref().unwrap_or(SETUP_CWD), "agent": null,
            "env": env, "sandbox": sandbox,
        });
        if !meta.is_empty() {
            params["meta"] = Value::Object(meta);
        }
        let Some(life) = run.max_life else {
            return self.call("agent.spawn", params).map(|_| ());
        };
        params["max_life_secs"] = json!(life);
        match self.call("agent.spawn", params.clone()) {
            // An older host refuses a field it does not know. HQ still ends the command itself.
            Err(AgentHostError::Api { message, .. }) if message.contains("max_life_secs") => {
                if let Some(map) = params.as_object_mut() {
                    map.remove("max_life_secs");
                }
                self.call("agent.spawn", params).map(|_| ())
            }
            other => other.map(|_| ()),
        }
    }
}
