//! The calls made on the owner's own terminals: by `desk_terminal`, and by the owner themselves
//! from another of their devices (the web app's Terminals page). Sending a call lives here too,
//! since that is where it is wrapped for the desktop view.

use super::*;

/// What the owner's Terminals page may ask of a terminal: draw it, type into it, give it a size.
const OWNER_METHODS: [&str; 3] = ["agent.follow", "agent.send_text", "agent.resize"];
/// Longer than the longest a computer holds an `agent.follow`.
const OWNER_TIMEOUT: Duration = Duration::from_secs(30);

impl NativeBackend {
    /// One call, wrapped for the desktop view when this is one.
    pub(super) fn send(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentHostError> {
        let (method, params) = if self.desk_name.is_some() {
            (
                "desktop.term",
                json!({ "method": method, "params": params }),
            )
        } else {
            (method, params)
        };
        self.deliver(method, params, timeout)
    }

    /// One call to the computer itself, as given: [`Self::send`] without the wrapping for its
    /// desktop view.
    fn deliver(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentHostError> {
        let params = super::super::hub_term::stamp(method, params)?;
        let reply = match &self.link {
            Link::Local(dir) => {
                let mut client = Client::connect(dir).map_err(|e| self.error(e))?;
                client.set_timeout(Some(timeout));
                client.call(method, params).map_err(|e| self.error(e))
            }
            Link::Remote {
                name,
                transport,
                ssh_program,
            } => self.call_remote(transport, ssh_program, name, method, params, timeout),
        };
        match (&self.desk_name, reply) {
            (Some(name), Err(AgentHostError::Api { code, .. }))
                if code == "unknown_method" || code == "gate_denied" =>
            {
                Err(AgentHostError::Api {
                    code: "host_too_old".into(),
                    message: format!(
                        "the host on {} is older than looking into the desktop app's terminals; \
                         update it (host_update) and try again",
                        name.trim_end_matches(super::super::DESK_SUFFIX)
                    ),
                })
            }
            (_, reply) => reply,
        }
    }

    /// One of [`OWNER_METHODS`] at the owner's own hand. On the desktop view it says so, so the
    /// computer does not mark the terminal as one HQ typed in.
    pub(super) fn call_owner_terminal(
        &self,
        method: &str,
        params: Value,
    ) -> Result<Value, AgentHostError> {
        if !OWNER_METHODS.contains(&method) {
            return Err(AgentHostError::Api {
                code: "unsupported".into(),
                message: format!("{method} is not something the Terminals page does"),
            });
        }
        let Some(name) = &self.desk_name else {
            return self.call_within(method, params, OWNER_TIMEOUT);
        };
        let wrapped = json!({ "method": method, "params": params, "owner": true });
        match self.deliver("desktop.term", wrapped, OWNER_TIMEOUT) {
            Err(AgentHostError::Api { code, .. })
                if code == "unknown_method" || code == "gate_denied" =>
            {
                Err(AgentHostError::Api {
                    code: "host_too_old".into(),
                    message: format!(
                        "HQ on {} is older than showing its terminals; update it there",
                        name.trim_end_matches(super::super::DESK_SUFFIX)
                    ),
                })
            }
            reply => reply,
        }
    }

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
