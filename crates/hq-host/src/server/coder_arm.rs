//! The `coder.*` arm of the request match, kept out of `server.rs` (at its line cap). A locked
//! host runs none of HQ's coder; closing a job stays allowed.

use super::{Conn, body};
use crate::proto::ErrorBody;
use serde_json::Value;

impl Conn {
    pub(super) fn coder_arm(&self, method: &str, params: &Value) -> Result<Value, ErrorBody> {
        if method != "coder.close"
            && let Some(lock) = self.host.lockdown_status()
        {
            return Err(body(
                "locked_down",
                format!(
                    "this host is locked down ({}); HQ's coder does not run here until it is unlocked",
                    lock.reason
                ),
            ));
        }
        let root = self.workspace_root()?;
        self.host
            .coder_call(&root, method, params)
            .map_err(|(code, message)| body(code, message))
    }
}
