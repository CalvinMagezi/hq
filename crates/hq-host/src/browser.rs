//! `browser.*`: the owner's real Chrome profiles, reached through the Agent HQ extension over the
//! Native Messaging bridge (`chrome_bridge`). The host owns the registry: `hq host serve` binds the
//! bridge socket, the extension (via `hq chrome-bridge`) connects, and HQ asks through these
//! methods. Nothing here runs without a connected profile: the answer is `chrome_not_running`.
//!
//! Slice 1 reads and manages tabs only. It never clicks, types or sends trusted input.

use crate::chrome_bridge::{ChromeBridgeError, ProbeServer, default_socket_path};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

/// How long the extension has to answer one command (a page read can be slow on a big page).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_URL_CHARS: usize = 2048;
const MAX_QUERY_CHARS: usize = 200;
const MIN_CHARS: u64 = 500;
const MAX_CHARS: u64 = 40_000;
const SCOPES: [&str; 3] = ["dialog", "main", "form"];

type Fail = (String, String);

static BRIDGE: Mutex<Option<ProbeServer>> = Mutex::new(None);

/// Binds the bridge socket for this host process. Safe to call twice; a socket another bridge
/// already serves is reported and left alone.
pub fn start() -> Result<(), ChromeBridgeError> {
    let mut slot = BRIDGE.lock().expect("bridge lock poisoned");
    if slot.is_none() {
        *slot = Some(ProbeServer::bind(default_socket_path())?);
    }
    Ok(())
}

/// Closes the bridge socket and every profile connection.
pub fn stop() {
    if let Some(mut server) = BRIDGE.lock().expect("bridge lock poisoned").take() {
        server.shutdown();
    }
}

fn fail(code: &str, message: impl Into<String>) -> Fail {
    (code.to_string(), message.into())
}

fn bridge_fail(e: &ChromeBridgeError) -> Fail {
    fail(e.code(), e.to_string())
}

/// Whether `url` is a plain web address a tab may be opened on.
pub fn web_url_ok(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && url.chars().count() <= MAX_URL_CHARS
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn tab_id(params: &Value) -> Result<i64, Fail> {
    params
        .get("tab_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| fail("invalid_params", "tab_id must be an integer"))
}

/// The parameters the extension gets for `op`, checked, or why the call is refused.
fn extension_params(op: &str, params: &Value) -> Result<Value, Fail> {
    match op {
        "tabs" => Ok(json!({})),
        "focus" | "close" => Ok(json!({ "tab_id": tab_id(params)? })),
        "open" => {
            let url = params.get("url").and_then(Value::as_str).unwrap_or("");
            if !web_url_ok(url) {
                return Err(fail(
                    "invalid_params",
                    "url must be a plain http(s) address",
                ));
            }
            Ok(json!({ "url": url }))
        }
        _ => read_params(params),
    }
}

fn read_params(params: &Value) -> Result<Value, Fail> {
    let mut out = json!({});
    if params.get("tab_id").is_some() {
        out["tab_id"] = json!(tab_id(params)?);
    }
    if let Some(scope) = params.get("scope").and_then(Value::as_str) {
        if !SCOPES.contains(&scope) {
            return Err(fail("invalid_params", "scope is dialog, main or form"));
        }
        out["scope"] = json!(scope);
    }
    if let Some(query) = params.get("query").and_then(Value::as_str) {
        out["query"] = json!(query.chars().take(MAX_QUERY_CHARS).collect::<String>());
    }
    if let Some(n) = params.get("max_chars").and_then(Value::as_u64) {
        out["max_chars"] = json!(n.clamp(MIN_CHARS, MAX_CHARS));
    }
    Ok(out)
}

fn run(server: &ProbeServer, op: &str, params: &Value) -> Result<Value, Fail> {
    let sent = extension_params(op, params)?;
    let profile = params.get("profile").and_then(Value::as_str);
    let reply = server
        .send_command(profile, op, &sent, COMMAND_TIMEOUT)
        .map_err(|e| bridge_fail(&e))?;
    if reply["ok"] == json!(true) {
        return Ok(reply["result"].clone());
    }
    let code = reply["error"]["code"].as_str().unwrap_or("extension_error");
    let message = reply["error"]["message"]
        .as_str()
        .unwrap_or("the extension refused");
    Err(fail(code, message))
}

/// Answers a `browser.*` method.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, Fail> {
    let guard = BRIDGE.lock().expect("bridge lock poisoned");
    let Some(server) = guard.as_ref() else {
        return Err(bridge_fail(&ChromeBridgeError::ChromeNotRunning));
    };
    answer(server, method, params)
}

fn answer(server: &ProbeServer, method: &str, params: &Value) -> Result<Value, Fail> {
    match method {
        "browser.profiles" => {
            let profiles: Vec<Value> = server
                .profiles()
                .iter()
                .map(|p| {
                    json!({
                        "profile": p.profile_id,
                        "label": p.profile_label,
                        "tab_count": p.tabs.len(),
                        "last_seen_ms": p.last_seen_ms,
                    })
                })
                .collect();
            if profiles.is_empty() {
                return Err(bridge_fail(&ChromeBridgeError::ChromeNotRunning));
            }
            Ok(json!({ "profiles": profiles }))
        }
        "browser.tabs" | "browser.focus" | "browser.open" | "browser.close" | "browser.look"
        | "browser.changes" => run(server, &method["browser.".len()..], params),
        other => Err(fail("unknown_method", format!("no method {other:?}"))),
    }
}

#[cfg(test)]
mod tests;
