//! `browser.*`: the owner's real Chrome profiles, reached through the Agent HQ extension over the
//! Native Messaging bridge (`chrome_bridge`). The host owns the registry: `hq host serve` binds the
//! bridge socket, the extension (via `hq chrome-bridge`) connects, and HQ asks through these
//! methods. Nothing here runs without a connected profile: the answer is `chrome_not_running`.
//!
//! Slice 1 reads and manages tabs. Slice 2 acts (`act`, `act_batch`), takes screenshots and reads
//! console and network errors, under the four tiers in `browser_policy`: this module is the host
//! layer that refuses a hard block, and an act without the owner's live session grant, before the
//! extension is asked.

use crate::browser_policy::{self, Grant, MAX_STEPS, STEP_KINDS, Tier};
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
const MAX_TEXT_CHARS: usize = 2_000;
const MAX_VALUE_CHARS: usize = 500;
const MAX_KEY_CHARS: usize = 32;
const MAX_SCROLL: i64 = 5_000;
const MAX_FILES: usize = 5;
const MAX_PATH_CHARS: usize = 512;
const MAX_CLIP_PX: i64 = 8_000;
const MAX_WAIT_MS: u64 = 8_000;
const DEFAULT_WAIT_MS: u64 = 1_500;
/// A batch can run several steps and settle after each, so it gets longer than one read.
const ACT_TIMEOUT: Duration = Duration::from_secs(30);

type Fail = (String, String);

static BRIDGE: Mutex<Option<ProbeServer>> = Mutex::new(None);
static GRANT: Grant = Grant::new();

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
        "act" => with_tab(json!({ "step": clean_step(params.get("step"))? }), params),
        "act_batch" => act_batch_params(params),
        "screenshot" => screenshot_params(params),
        "console_errors" | "network_errors" => wait_params(params),
        _ => read_params(params),
    }
}

fn opt_tab(params: &Value) -> Result<Value, Fail> {
    match params.get("tab_id") {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(_) => Ok(json!(tab_id(params)?)),
    }
}

fn with_tab(mut out: Value, params: &Value) -> Result<Value, Fail> {
    let tab = opt_tab(params)?;
    if !tab.is_null() {
        out["tab_id"] = tab;
    }
    Ok(out)
}

fn text_field(step: &Value, key: &str, max: usize) -> Result<Option<String>, Fail> {
    match step.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(Some(s.clone())),
        Some(_) => Err(fail(
            "invalid_params",
            format!("{key} must be text of at most {max} characters"),
        )),
    }
}

fn clean_ref(step: &Value) -> Result<Option<String>, Fail> {
    let Some(raw) = text_field(step, "ref", 16)? else {
        return Ok(None);
    };
    let bare = raw.trim().trim_start_matches('[').trim_end_matches(']');
    let (frame, el) = bare.rsplit_once(':').unwrap_or(("", bare));
    let frame_ok = frame.is_empty()
        || frame
            .strip_prefix('f')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let el_ok = el
        .strip_prefix('e')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if !(frame_ok && el_ok) {
        return Err(fail(
            "invalid_params",
            "ref looks like e3 or f2:e5, as look shows it",
        ));
    }
    Ok(Some(bare.to_string()))
}

fn clean_files(step: &Value) -> Result<Vec<String>, Fail> {
    let list = step.get("files").and_then(Value::as_array);
    let Some(list) = list.filter(|l| !l.is_empty() && l.len() <= MAX_FILES) else {
        return Err(fail(
            "invalid_params",
            "upload needs `files`: one to five absolute paths",
        ));
    };
    list.iter()
        .map(|f| {
            let p = f.as_str().unwrap_or("");
            let plain = p.starts_with('/')
                && p.chars().count() <= MAX_PATH_CHARS
                && !p.split('/').any(|part| part == "..")
                && !p.chars().any(char::is_control);
            plain
                .then(|| p.to_string())
                .ok_or_else(|| fail("invalid_params", "files are absolute paths with no `..`"))
        })
        .collect()
}

/// One step as the extension gets it: only known fields, each checked, so nothing else the
/// caller sent (an `approved` flag, a script) can reach the page.
fn clean_step(step: Option<&Value>) -> Result<Value, Fail> {
    let step = step.ok_or_else(|| fail("invalid_params", "act needs a `step`"))?;
    let kind = step.get("kind").and_then(Value::as_str).unwrap_or("");
    if !STEP_KINDS.contains(&kind) {
        return Err(fail(
            "invalid_params",
            format!("step kind is one of {}", STEP_KINDS.join(", ")),
        ));
    }
    let reference = clean_ref(step)?;
    if reference.is_none() && !matches!(kind, "press" | "scroll") {
        return Err(fail("invalid_params", format!("{kind} needs `ref`")));
    }
    let mut out = json!({ "kind": kind });
    if let Some(r) = reference {
        out["ref"] = json!(r);
    }
    if let Some(t) = text_field(step, "text", MAX_TEXT_CHARS)? {
        out["text"] = json!(t);
    }
    if let Some(v) = text_field(step, "value", MAX_VALUE_CHARS)? {
        out["value"] = json!(v);
    }
    if let Some(k) = text_field(step, "key", MAX_KEY_CHARS)? {
        out["key"] = json!(k);
    }
    for axis in ["dx", "dy"] {
        if let Some(n) = step.get(axis).and_then(Value::as_i64) {
            out[axis] = json!(n.clamp(-MAX_SCROLL, MAX_SCROLL));
        }
    }
    if kind == "press" && !out["key"].is_string() {
        return Err(fail("invalid_params", "press needs `key`, such as Enter"));
    }
    if kind == "upload" {
        out["files"] = json!(clean_files(step)?);
    }
    for flag in ["trusted", "sensitive"] {
        out[flag] = json!(step.get(flag) == Some(&json!(true)));
    }
    Ok(out)
}

fn act_batch_params(params: &Value) -> Result<Value, Fail> {
    let list = params.get("steps").and_then(Value::as_array);
    let Some(list) = list.filter(|l| !l.is_empty() && l.len() <= MAX_STEPS) else {
        return Err(fail(
            "invalid_params",
            format!("act_batch needs one to {MAX_STEPS} `steps`"),
        ));
    };
    let steps: Result<Vec<Value>, Fail> = list.iter().map(|s| clean_step(Some(s))).collect();
    with_tab(json!({ "steps": steps? }), params)
}

fn screenshot_params(params: &Value) -> Result<Value, Fail> {
    let mut out = with_tab(json!({}), params)?;
    if let Some(clip) = params.get("clip").filter(|c| !c.is_null()) {
        let mut cleaned = json!({});
        for key in ["x", "y", "width", "height"] {
            let n = clip.get(key).and_then(Value::as_i64);
            let ok = n.is_some_and(|n| {
                (0..=MAX_CLIP_PX).contains(&n) && (n > 0 || key == "x" || key == "y")
            });
            if !ok {
                return Err(fail(
                    "invalid_params",
                    "clip is {x, y, width, height} in page pixels",
                ));
            }
            cleaned[key] = json!(n);
        }
        out["clip"] = cleaned;
    }
    Ok(out)
}

fn wait_params(params: &Value) -> Result<Value, Fail> {
    let wait = params
        .get("wait_ms")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_WAIT_MS)
        .min(MAX_WAIT_MS);
    with_tab(json!({ "wait_ms": wait }), params)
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

/// Tiers 1, 2 and 3 at the host. The owner's card for Tier 2 is settled before the call, and the
/// host checks the approval it left on the call.
fn gate(op: &str, params: &Value) -> Result<(), Fail> {
    match browser_policy::classify(op, params) {
        Tier::Blocked => Err(fail("blocked", browser_policy::HARD_BLOCK_MESSAGE)),
        Tier::Granted if !GRANT.live() => Err(fail(
            "grant_required",
            "Acting in the browser needs the owner's grant. Call the `grant` action: it asks the owner on a card.",
        )),
        Tier::OwnerAsk if !browser_policy::approved(params) => Err(fail(
            "approval_required",
            "This call needs the owner's card first. It arrives only through the browser tool after the owner said yes.",
        )),
        _ => Ok(()),
    }
}

fn timeout_for(op: &str) -> Duration {
    match op {
        "act" | "act_batch" | "screenshot" | "console_errors" | "network_errors" => ACT_TIMEOUT,
        _ => COMMAND_TIMEOUT,
    }
}

fn run(server: &ProbeServer, op: &str, params: &Value) -> Result<Value, Fail> {
    gate(op, params)?;
    let sent = extension_params(op, params)?;
    let profile = params.get("profile").and_then(Value::as_str);
    let reply = server
        .send_command(profile, op, &sent, timeout_for(op))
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
        "browser.grant" => {
            gate("grant", params)?;
            GRANT.start();
            Ok(json!({ "granted_for_secs": browser_policy::GRANT_TTL.as_secs() }))
        }
        "browser.revoke" => {
            GRANT.end();
            Ok(json!({ "granted": false }))
        }
        "browser.tabs"
        | "browser.focus"
        | "browser.open"
        | "browser.close"
        | "browser.look"
        | "browser.changes"
        | "browser.act"
        | "browser.act_batch"
        | "browser.screenshot"
        | "browser.console_errors"
        | "browser.network_errors" => run(server, &method["browser.".len()..], params),
        other => Err(fail("unknown_method", format!("no method {other:?}"))),
    }
}

#[cfg(test)]
mod tests;
