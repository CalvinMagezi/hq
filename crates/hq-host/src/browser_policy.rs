//! The four approval tiers of `browser` calls, shared by the host and the `browser` tool.
//!
//! - Tier 0, free: reading and tab management (`tabs`, `look`, `screenshot`, `console_errors`,
//!   `wait`), and steps that only scroll.
//! - Tier 1, session grant: `act` and `act_batch` with ordinary steps. They run only while the
//!   owner's grant is live (`Grant`), which only a Tier 2 `grant` call can start.
//! - Tier 2, owner card: `grant`, a file `upload`, typing a saved login (`fill_secret`), and any step the caller marks `sensitive`
//!   (a payment, a deletion, a password field). Each asks again; a no refuses the whole call.
//! - Tier 3, hard block: reading a password's value or the browser's cookies. No card can lift
//!   it, and the extension checks the same rule on its own.

use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long one owner grant lets ordinary steps run when the call names no time.
pub const GRANT_TTL: Duration = Duration::from_secs(30 * 60);
/// The longest one grant may be asked for: one long task, not a standing permission.
pub const MAX_GRANT_MINUTES: u64 = 8 * 60;

/// The minutes a `grant` call asks for, held to what a grant may be. The owner's card carries the
/// same argument, so what the owner read is what starts.
pub fn grant_minutes(args: &Value) -> u64 {
    args.get("minutes")
        .and_then(Value::as_u64)
        .unwrap_or(GRANT_TTL.as_secs() / 60)
        .clamp(1, MAX_GRANT_MINUTES)
}
/// Steps one `act_batch` may carry.
pub const MAX_STEPS: usize = 8;

pub const STEP_KINDS: [&str; 14] = [
    "click",
    "hover",
    "focus",
    "fill",
    "select",
    "check",
    "uncheck",
    "press",
    "scroll",
    "back",
    "forward",
    "reload",
    "upload",
    "fill_secret",
];
/// Step kinds that act on the tab itself, so they name no element.
pub const TAB_STEPS: [&str; 3] = ["back", "forward", "reload"];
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

/// Where a call carries the logins HQ took out of its Lockbox for it:
/// `{name: {origins, username, password}}`. HQ writes it; what a model puts there is dropped.
pub const LENT_LOGINS: &str = "lent_logins";

/// The keys a `fill_secret` step may have. `sensitive` and `trusted` mean nothing on it: it
/// always asks and is always typed through the debugger.
const SECRET_STEP_KEYS: [&str; 5] = ["kind", "ref", "secret", "sensitive", "trusted"];

/// The login name and field of a `fill_secret` step, or why it is not one. It has no key that
/// could carry a value: a `text`, a `value` or anything else unknown refuses the call, so a
/// password typed by the model never reaches a card.
pub fn secret_step(step: &Value) -> Result<(&str, &str), String> {
    let bad = |why: &str| Err(format!("fill_secret: {why}"));
    let Some(map) = step.as_object() else {
        return bad("a step is an object");
    };
    if let Some(extra) = map.keys().find(|k| !SECRET_STEP_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "fill_secret: `{}` is not allowed. A step is {{kind, ref, secret: {{name, field}}}}; it never carries text",
            extra.chars().take(32).collect::<String>()
        ));
    }
    if !map.get("ref").is_some_and(Value::is_string) {
        return bad("needs `ref`");
    }
    let Some(secret) = map
        .get("secret")
        .and_then(Value::as_object)
        .filter(|s| s.len() == 2)
    else {
        return bad("needs `secret`: {name, field}");
    };
    let name = secret.get("name").and_then(Value::as_str).unwrap_or("");
    // Saved logins live on unix hosts only, so only there is a name checked this early.
    #[cfg(unix)]
    if let Err(why) = crate::browser_logins::check_name(name) {
        return Err(format!("fill_secret: {}", why.message));
    }
    match secret.get("field").and_then(Value::as_str) {
        Some(field @ ("username" | "password")) => Ok((name, field)),
        _ => bad("`field` is username or password"),
    }
}

fn asks_owner(step: &Value) -> bool {
    matches!(step["kind"].as_str(), Some("upload" | "fill_secret")) || step["sensitive"] == true
}

/// Whether every step only moves the view, which changes nothing on a page.
fn only_scrolls(args: &Value) -> bool {
    let steps = steps_of(args);
    !steps.is_empty() && steps.iter().all(|s| s["kind"] == "scroll")
}

/// The tier of one call. `action` is the name without the `browser.` prefix.
pub fn classify(action: &str, args: &Value) -> Tier {
    if hard_block(args).is_some() {
        return Tier::Blocked;
    }
    match action {
        "grant" | "lend" => Tier::OwnerAsk,
        "act" | "act_batch" if steps_of(args).iter().any(|s| asks_owner(s)) => Tier::OwnerAsk,
        "act" | "act_batch" if only_scrolls(args) => Tier::Free,
        "act" | "act_batch" => Tier::Granted,
        _ => Tier::Free,
    }
}

/// The scheme, host and port of a web address, lowercased, or `None` for anything that is not a
/// plain http(s) address. Two addresses are the same origin when these strings are equal.
pub fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https")
        .then(|| parsed.origin().ascii_serialization())
        .filter(|o| o != "null")
}

/// Whether a web address carries data after the path: a query or a fragment. A page can put
/// what the model read into either, so an open of one is a way to send it out.
pub fn carries_data(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.query().is_some() || u.fragment().is_some())
}

/// Who a grant belongs to: the session that asked and the Chrome profile it was for.
type Holder = (String, String);

/// One live grant: when it ends, and a number that tells it from a later grant to the same holder.
type Lease = (Instant, u64);

/// The owner's session grants for Tier 1 steps. They live in the host, never in what the model
/// sends, so a page or a prompt cannot forge one, and each belongs to one session and one Chrome
/// profile: another session, or the same session in another profile, has none.
#[derive(Default)]
pub struct Grant {
    held: Mutex<HashMap<Holder, Lease>>,
    next: AtomicU64,
    /// Counts revokes, one count for every session together and one per session. A grant starts
    /// only if neither moved since the call that asked for it read them, so a revoke that
    /// returned cannot be undone by a grant still in flight, and another session's revoke does
    /// not get in its way.
    revokes: Mutex<Revokes>,
}

#[derive(Default)]
struct Revokes {
    all: u64,
    by_session: HashMap<String, u64>,
}

/// What [`Grant::revokes`] read: pass it back to [`Grant::start`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    all: u64,
    session: u64,
}

/// What a running batch holds from the moment it was admitted. `Grant::still` says whether the
/// grant it was admitted under is still the live one, so a revoke or an expiry stops the batch at
/// its next step.
#[derive(Debug, Clone)]
pub struct Ticket {
    holder: Holder,
    lease: Lease,
}

impl Grant {
    pub fn new() -> Self {
        Self::default()
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<Holder, Lease>> {
        self.held.lock().expect("grant lock poisoned")
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Revokes> {
        self.revokes.lock().expect("revoke count lock poisoned")
    }

    /// The revoke counts that matter to `session`. Read them before asking the owner, hand them
    /// to [`Grant::start`].
    pub fn revokes(&self, session: &str) -> Seen {
        let counts = self.counts();
        Seen {
            all: counts.all,
            session: counts.by_session.get(session).copied().unwrap_or(0),
        }
    }

    /// Starts a grant, unless a revoke of this session or of everything happened since `seen`
    /// (from [`Grant::revokes`]). Returns whether it started.
    pub fn start(&self, session: &str, profile: &str, seen: Seen, ttl: Duration) -> bool {
        let mut held = self.held();
        if self.revokes(session) != seen {
            return false;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        held.insert(
            (session.to_string(), profile.to_string()),
            (Instant::now() + ttl, id),
        );
        true
    }

    /// Ends one session's grants, in every profile.
    pub fn end_session(&self, session: &str) {
        let mut held = self.held();
        *self
            .counts()
            .by_session
            .entry(session.to_string())
            .or_insert(0) += 1;
        held.retain(|(s, _), _| s != session);
    }

    /// Ends every grant.
    pub fn end_all(&self) {
        let mut held = self.held();
        self.counts().all += 1;
        held.clear();
    }

    /// The ticket of this holder's live grant, or `None`.
    pub fn admit(&self, session: &str, profile: &str) -> Option<Ticket> {
        let holder = (session.to_string(), profile.to_string());
        let lease = *self.held().get(&holder)?;
        (Instant::now() < lease.0).then_some(Ticket { holder, lease })
    }

    /// Whether the grant `ticket` was admitted under is still the holder's live one.
    pub fn still(&self, ticket: &Ticket) -> bool {
        self.held()
            .get(&ticket.holder)
            .is_some_and(|lease| *lease == ticket.lease && Instant::now() < lease.0)
    }
}

#[cfg(test)]
mod tests;
