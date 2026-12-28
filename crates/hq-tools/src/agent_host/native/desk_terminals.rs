//! The two calls `desk_terminal` makes on the owner's desktop terminals.

use super::*;

impl NativeBackend {
    pub(super) fn open_desk_terminal(
        &self,
        name: &str,
        cwd: Option<&str>,
        check: bool,
    ) -> Result<String, AgentHostError> {
        // On the computer itself: through the desk view this would be wrapped as a terminal call.
        if self.desk_name.is_some() {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: "open a terminal on the computer itself, not on its desktop view".into(),
            });
        }
        let v = self.call(
            "desktop.term_open",
            json!({ "name": name, "cwd": cwd, "check": check }),
        )?;
        Ok(v["cwd"].as_str().unwrap_or_default().to_string())
    }

    /// `agent.prompt` alone: the text as a paste and one Enter.
    pub(super) fn paste_then_enter(&self, target: &str, text: &str) -> Result<(), AgentHostError> {
        self.call("agent.prompt", json!({ "name": target, "text": text }))
            .map(|_| ())
    }
}
