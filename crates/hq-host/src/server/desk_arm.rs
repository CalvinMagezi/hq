//! The `desktop.*`, `e2e.*`, `browser.*` and `screen.*` arm of the request match, kept out of `server.rs` (at its line
//! cap) so it can also know whether the host is locked down: a locked host opens no browser lane
//! and neither shows its screen nor takes clicks and keys.

use super::{Conn, body};
use crate::proto::ErrorBody;
use serde_json::Value;

impl Conn {
    pub(super) fn desk_arm(&self, method: &str, params: &Value) -> Result<Value, ErrorBody> {
        if method == "e2e.open"
            && let Some(lock) = self.host.lockdown_status()
        {
            return Err(body(
                "locked_down",
                format!(
                    "this host is locked down ({}); no browser lane opens until it is unlocked there",
                    lock.reason
                ),
            ));
        }
        if method.starts_with("screen.") {
            if method != "screen.status"
                && let Some(lock) = self.host.lockdown_status()
            {
                return Err(body(
                    "locked_down",
                    format!(
                        "this host is locked down ({}); its screen is closed until it is unlocked there",
                        lock.reason
                    ),
                ));
            }
            if method.starts_with("screen.phone_") {
                return crate::screen_phone::call(method, params)
                    .map_err(|(code, message)| body(code, message));
            }
            let mut answer =
                hq_screen::call(method, params).map_err(|(code, message)| body(code, message))?;
            if method == "screen.status" {
                crate::screen_phone::add_to_status(&mut answer);
            }
            return Ok(answer);
        }
        if method.starts_with("browser.") {
            if let Some(lock) = self.host.lockdown_status() {
                return Err(body(
                    "locked_down",
                    format!(
                        "this host is locked down ({}); the browser is closed until it is unlocked there",
                        lock.reason
                    ),
                ));
            }
            return crate::browser::call(method, params)
                .map_err(|(code, message)| body(&code, message));
        }
        crate::desk::call(method, params).map_err(|(code, message)| body(code, message))
    }
}
