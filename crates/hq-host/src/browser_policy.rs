//! The four approval tiers of `browser` calls, shared by the host and the `browser` tool.
//!
//! - Tier 0, free: reading and tab management (`tabs`, `look`, `screenshot`, `console_errors`).
//! - Tier 1, session grant: `act` and `act_batch` with ordinary steps. They run only while the
//!   owner's grant is live (`Grant`), which only a Tier 2 `grant` call can start.
//! - Tier 2, owner card: `grant`, a file `upload`, and any step the caller marks `sensitive`
//!   (a payment, a deletion, a password field). Each asks again; a no refuses the whole call.
//! - Tier 3, hard block: reading a password's value or the browser's cookies. No card can lift
//!   it, and the extension checks the same rule on its own.

use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long one owner grant lets ordinary steps run.
pub const GRANT_TTL: Duration = Duration::from_secs(30 * 60);
/// Steps one `act_batch` may carry.
pub const MAX_STEPS: usize = 8;

pub const STEP_KINDS: [&str; 10] = [
    "click", "hover", "focus", "fill", "select", "check", "uncheck", "press", "scroll", "upload",
];
/// Step kinds and action names that would read a password's value or the cookies. None of them
/// exists; naming one is refused outright instead of reported as an unknown step.
const READ_KINDS: [&str; 10] = [
    "read",
    "read_value",
    "get_value",
    "value",
    "eval",
    "evaluate",
    "script",
    "cookies",
    "get_cookies",
    "read_password",
];
const COOKIE_MARKERS: [&str; 5] = [
    "document.cookie",
    "cookiestore",
    "network.getcookies",
    "network.getallcookies",
    "storage.getcookies",
];
const COOKIE_KEYS: [&str; 2] = ["cookie", "cookies"];
pub const HARD_BLOCK_MESSAGE: &str =
    "Blocked: the browser tool never reads a password's value or the browser's cookies.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Free,
    Granted,
    OwnerAsk,
    Blocked,
}

fn steps_of(args: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = args.get("step").into_iter().collect();
    if let Some(list) = args.get("steps").and_then(Value::as_array) {
        out.extend(list);
    }
    out
}

fn text_has_cookie_marker(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    COOKIE_MARKERS.iter().any(|m| lower.contains(m))
}

fn leaf_is_blocked(value: &Value) -> bool {
    match value {
        Value::String(s) => text_has_cookie_marker(s),
        Value::Array(list) => list.iter().any(leaf_is_blocked),
        Value::Object(map) => map.iter().any(|(k, v)| {
            COOKIE_KEYS.contains(&k.to_ascii_lowercase().as_str()) || leaf_is_blocked(v)
        }),
        _ => false,
    }
}

/// Why the call is a Tier 3 hard block, or `None`.
pub fn hard_block(args: &Value) -> Option<&'static str> {
    let named = |v: &Value| {
        v.as_str()
            .is_some_and(|s| READ_KINDS.contains(&s.to_ascii_lowercase().as_str()))
    };
    let reads = named(&args["action"]) || steps_of(args).iter().any(|s| named(&s["kind"]));
    (reads || leaf_is_blocked(args)).then_some(HARD_BLOCK_MESSAGE)
}

fn asks_owner(step: &Value) -> bool {
    step["kind"] == "upload" || step["sensitive"] == true
}

/// The tier of one call. `action` is the name without the `browser.` prefix.
pub fn classify(action: &str, args: &Value) -> Tier {
    if hard_block(args).is_some() {
        return Tier::Blocked;
    }
    match action {
        "grant" => Tier::OwnerAsk,
        "act" | "act_batch" if steps_of(args).iter().any(|s| asks_owner(s)) => Tier::OwnerAsk,
        "act" | "act_batch" => Tier::Granted,
        _ => Tier::Free,
    }
}

/// The key a Tier 2 call carries to the host: the digest of its other parameters. The `browser`
/// tool sets it only after governance spent an owner card on exactly that call, and the host
/// refuses a Tier 2 call without it, so a caller that skips the tool layer cannot start a grant
/// or an upload by naming the method.
pub const APPROVAL_PARAM: &str = "_hq_approval";

/// The approval value for these host parameters (the `_hq_*` keys never count toward it).
pub fn approval_for(params: &Value) -> String {
    hq_core::approval_key::args_digest(params)
}

/// Whether `params` carry the approval that matches them.
pub fn approved(params: &Value) -> bool {
    params
        .get(APPROVAL_PARAM)
        .and_then(Value::as_str)
        .is_some_and(|a| a == approval_for(params))
}

/// The owner's session grant for Tier 1 steps. It lives in the host, never in what the model
/// sends, so a page or a prompt cannot forge one.
#[derive(Default)]
pub struct Grant(Mutex<Option<Instant>>);

impl Grant {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn start(&self) {
        *self.0.lock().expect("grant lock poisoned") = Some(Instant::now() + GRANT_TTL);
    }

    pub fn end(&self) {
        *self.0.lock().expect("grant lock poisoned") = None;
    }

    pub fn live(&self) -> bool {
        self.0
            .lock()
            .expect("grant lock poisoned")
            .is_some_and(|until| Instant::now() < until)
    }
}

#[cfg(test)]
mod tests;
