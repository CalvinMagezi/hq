//! `browser.*`: the owner's real Chrome profiles, reached through the Agent HQ extension over the
//! Native Messaging bridge (`chrome_bridge`). The host owns the registry: `hq host serve` binds the
//! bridge socket, the extension (via `hq chrome-bridge`) connects, and HQ asks through these
//! methods. Nothing here runs without a connected profile: the answer is `chrome_not_running`.
//!
//! Slice 1 reads and manages tabs. Slice 2 acts (`act`, `act_batch`), takes screenshots and reads
//! console and network errors, under the four tiers in `browser_policy`: this module is the host
//! layer that refuses a hard block, and an act without the owner's live session grant, before the
//! extension is asked.
//!
//! Signing in (`fill_secret`, in `fill`) types a saved login whose value never leaves this computer
//! except into the page.

mod fill;
mod lend;
mod scrub;

use crate::browser_approval::{self, Refusal};
use crate::browser_policy::{self, Grant, MAX_STEPS, STEP_KINDS, Seen, Ticket, Tier};
use crate::chrome_bridge::{ChromeBridgeError, ProbeServer, ProfileSnapshot, default_socket_path};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long the extension has to answer one command (a page read can be slow on a big page).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_URL_CHARS: usize = 2048;
const MAX_QUERY_CHARS: usize = 200;
const MIN_CHARS: u64 = 500;
const MAX_CHARS: u64 = 40_000;
/// `look`: the furthest into a page's lines a later read may start.
const MAX_FROM: u64 = 100_000;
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
/// `wait`: how long a page state is waited for. Kept under the command timeout.
const DEFAULT_UNTIL_MS: u64 = 8_000;
const MAX_UNTIL_MS: u64 = 15_000;
/// A batch can run several steps and settle after each, so it gets longer than one read.
const ACT_TIMEOUT: Duration = Duration::from_secs(30);

type Fail = (String, String);

/// Shared, so a call in flight never holds the lock a `revoke` or a `stop` would need.
static BRIDGE: Mutex<Option<Arc<ProbeServer>>> = Mutex::new(None);
static GRANT: LazyLock<Grant> = LazyLock::new(Grant::new);
/// The most diff entries of each kind a batch hands back, as one extension command does.
const MAX_DIFF_ENTRIES: usize = 40;

/// Whether this host still means to serve the bridge: `stop` ends a retry that is waiting.
static WANTED: AtomicBool = AtomicBool::new(false);
/// How often a host looks again at a bridge another one holds.
const RETRY_EVERY: Duration = Duration::from_secs(15);

/// Binds the bridge socket for this host process. Safe to call twice. A socket another host still
/// serves (the one this host replaces, on its way out) is left alone and asked for again until it
/// is free: without that, browser control stayed off until the next restart.
pub fn start() -> Result<(), ChromeBridgeError> {
    start_at(default_socket_path(), RETRY_EVERY)
}

fn start_at(socket: PathBuf, every: Duration) -> Result<(), ChromeBridgeError> {
    WANTED.store(true, Ordering::SeqCst);
    let first = bind(&socket);
    match &first {
        Ok(()) => {}
        Err(ChromeBridgeError::AlreadyServing(_)) => {
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(every);
                    if !matches!(bind(&socket), Err(ChromeBridgeError::AlreadyServing(_))) {
                        return;
                    }
                }
            });
        }
        Err(_) => WANTED.store(false, Ordering::SeqCst),
    }
    first
}

fn bind(socket: &Path) -> Result<(), ChromeBridgeError> {
    let mut slot = BRIDGE.lock().expect("bridge lock poisoned");
    if slot.is_none() && WANTED.load(Ordering::SeqCst) {
        let server = ProbeServer::bind(socket.to_path_buf())?;
        if let Some(home) = std::env::var_os("HOME") {
            server.set_chrome_data(crate::chrome_profiles::chrome_data_dir(Path::new(&home)));
        }
        *slot = Some(Arc::new(server));
    }
    Ok(())
}

/// Closes the bridge socket and every profile connection.
pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    browser_approval::forget_challenges();
    let taken = BRIDGE.lock().expect("bridge lock poisoned").take();
    // A call still in flight keeps the server alive; the last owner's drop closes it.
    if let Some(mut server) = taken.and_then(|arc| Arc::try_unwrap(arc).ok()) {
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
        "wait" => until_params(params),
        "describe" => describe_params(params),
        "login_form" => login_form_params(params),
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
    if kind == fill::KIND {
        return fill::clean(step, reference);
    }
    if browser_policy::TAB_STEPS.contains(&kind) {
        return Ok(json!({ "kind": kind }));
    }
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

/// The refs whose role and name the owner's card shows.
fn describe_params(params: &Value) -> Result<Value, Fail> {
    let list = params.get("refs").and_then(Value::as_array);
    let Some(list) = list.filter(|l| !l.is_empty() && l.len() <= MAX_STEPS) else {
        return Err(fail(
            "invalid_params",
            format!("describe needs one to {MAX_STEPS} `refs`"),
        ));
    };
    let refs: Result<Vec<String>, Fail> = list
        .iter()
        .map(|r| {
            clean_ref(&json!({ "ref": r }))?
                .ok_or_else(|| fail("invalid_params", "refs are codes such as e3"))
        })
        .collect();
    with_tab(json!({ "refs": refs? }), params)
}

/// The sites whose sign-in form is looked for: the login's own.
fn login_form_params(params: &Value) -> Result<Value, Fail> {
    let allow: Vec<String> = params["allow"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|o| o.as_str().and_then(browser_policy::origin_of))
        .collect();
    if allow.is_empty() {
        return Err(fail(
            "invalid_params",
            "login_form needs `allow`: the login's sites",
        ));
    }
    with_tab(json!({ "allow": allow }), params)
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

fn until_params(params: &Value) -> Result<Value, Fail> {
    let mut out = with_tab(json!({}), params)?;
    for key in ["url_contains", "text", "gone_text"] {
        if let Some(v) = text_field(params, key, MAX_QUERY_CHARS)?.filter(|v| !v.is_empty()) {
            out[key] = json!(v);
        }
    }
    for flag in ["new_tab", "download"] {
        if params.get(flag) == Some(&json!(true)) {
            out[flag] = json!(true);
        }
    }
    let limit = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_UNTIL_MS)
        .min(MAX_UNTIL_MS);
    out["timeout_ms"] = json!(limit);
    Ok(out)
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
    if let Some(n) = params.get("from").and_then(Value::as_u64) {
        out["from"] = json!(n.min(MAX_FROM));
    }
    if params.get("links") == Some(&json!(true)) {
        out["links"] = json!(true);
    }
    Ok(out)
}

fn approval_fail(why: Refusal) -> Fail {
    match why {
        Refusal::Stale => fail(
            "approval_expired",
            "The owner's card for this call was already used or ran out, or the host restarted. Ask again.",
        ),
        Refusal::NoKey => fail(
            "approval_unavailable",
            "The host cannot read this install's approval key.",
        ),
        Refusal::Missing | Refusal::Forged => fail(
            "approval_required",
            "This call needs the owner's card first. It arrives only through the browser tool after the owner said yes. From another computer, the hub\'s gate key must be listed in this host\'s gate_authorized_keys.",
        ),
    }
}

fn session_fail(why: Refusal) -> Fail {
    match why {
        Refusal::NoKey => approval_fail(why),
        _ => fail(
            "session_required",
            "This call must come from a chat through the browser tool: it names no signed session, or its proof is for another call or was already used.",
        ),
    }
}

/// The profile a call is for: the one it names, else the only one connected, else the one that
/// has the tab it names (tab ids are unique within one Chrome).
fn profile_of(server: &ProbeServer, params: &Value) -> Result<String, Fail> {
    let named = params
        .get("profile")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty());
    if named.is_none()
        && let Some(tab) = params.get("tab_id").and_then(Value::as_i64)
        && let Some(holder) = holder_of_tab(server, tab)
    {
        return Ok(holder);
    }
    server.resolve_profile(named).map_err(|e| match e {
        ChromeBridgeError::ChromeNotRunning => not_connected(server),
        other => bridge_fail(&other),
    })
}

/// The one connected profile that has tab `tab`, when there are several to choose from.
fn holder_of_tab(server: &ProbeServer, tab: i64) -> Option<String> {
    let connected = server.profiles();
    if connected.len() < 2 {
        return None;
    }
    let mut holding = connected.into_iter().filter(|p| {
        tabs_of(server, &p.profile_id).is_some_and(|r| {
            r["tabs"]
                .as_array()
                .is_some_and(|tabs| tabs.iter().any(|t| t["id"].as_i64() == Some(tab)))
        })
    });
    let found = holding.next()?;
    holding.next().is_none().then_some(found.profile_id)
}

/// What a profile says its tabs are now.
fn tabs_of(server: &ProbeServer, profile: &str) -> Option<Value> {
    server
        .send_command(Some(profile), "tabs", &json!({}), COUNT_TIMEOUT)
        .ok()
        .and_then(|reply| unwrap_reply(&reply).ok())
}

/// `tabs` with several profiles and none named: every profile's tabs, each marked with its own.
/// One from each in turn, so a cut list still shows every profile.
fn all_tabs(server: &ProbeServer) -> Value {
    let mut lists = Vec::new();
    let mut profiles = Vec::new();
    let mut total = 0;
    for p in server.profiles() {
        let Some(reply) = tabs_of(server, &p.profile_id) else {
            profiles.push(json!({ "profile": p.profile_id, "label": p.name(), "answered": false }));
            continue;
        };
        let mut tabs = reply["tabs"].as_array().cloned().unwrap_or_default();
        tabs.sort_by_key(|t| t["active"] != json!(true));
        for tab in &mut tabs {
            tab["profile"] = json!(p.name());
            tab["profile_id"] = json!(p.profile_id);
        }
        let count = reply["tab_count"].as_u64().unwrap_or(tabs.len() as u64);
        total += count;
        profiles.push(json!({ "profile": p.profile_id, "label": p.name(), "tab_count": count }));
        lists.push(tabs.into_iter());
    }
    let mut tabs = Vec::new();
    loop {
        let round: Vec<Value> = lists.iter_mut().filter_map(Iterator::next).collect();
        if round.is_empty() {
            break;
        }
        tabs.extend(round);
    }
    json!({ "tabs": tabs, "tab_count": total, "profiles": profiles })
}

/// The tab and the origin an act is for: the `browser` tool resolves them from the owner's tab
/// list and they are part of what the owner's card covers, so a tab that navigated since is
/// refused.
fn act_target(params: &Value) -> Result<(i64, String), Fail> {
    let tab = tab_id(params).map_err(|_| {
        fail(
            "invalid_params",
            "act needs the resolved `tab_id`; the browser tool adds it",
        )
    })?;
    let expect = params
        .get("expect_url_origin")
        .and_then(Value::as_str)
        .filter(|o| browser_policy::origin_of(o).as_deref() == Some(*o))
        .ok_or_else(|| {
            fail(
                "invalid_params",
                "act needs `expect_url_origin`, such as https://example.com; the browser tool adds it",
            )
        })?;
    Ok((tab, expect.to_string()))
}

fn timeout_for(op: &str) -> Duration {
    match op {
        "act" | "act_batch" | "screenshot" | "console_errors" | "network_errors" | "wait" => {
            ACT_TIMEOUT
        }
        _ => COMMAND_TIMEOUT,
    }
}

fn unwrap_reply(reply: &Value) -> Result<Value, Fail> {
    if reply["ok"] == json!(true) {
        return Ok(reply["result"].clone());
    }
    let code = reply["error"]["code"].as_str().unwrap_or("extension_error");
    let message = reply["error"]["message"]
        .as_str()
        .unwrap_or("the extension refused");
    Err(fail(code, message))
}

/// The origin of tab `tab` right now, from the extension's own tab list.
fn origin_of_tab(
    server: &ProbeServer,
    profile: &str,
    tab: i64,
    left: Duration,
) -> Result<String, Fail> {
    let reply = server
        .send_command(Some(profile), "tabs", &json!({}), left.min(COMMAND_TIMEOUT))
        .map_err(|e| bridge_fail(&e))?;
    let result = unwrap_reply(&reply)?;
    let url = result["tabs"]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|t| t["id"].as_i64() == Some(tab)))
        .and_then(|t| t["url"].as_str())
        .ok_or_else(|| fail("tab_gone", "The tab this step is for is no longer open."))?;
    browser_policy::origin_of(url)
        .ok_or_else(|| fail("origin_mismatch", "The tab is not on a plain web page."))
}

/// Why the batch stops before its next step, or `None`. Checked before EACH step is sent, with
/// no lock held, so a revoke or an expiry takes effect at the next step boundary.
fn stop_before_step(
    ticket: Option<&Ticket>,
    since: Option<&(String, Seen)>,
    deadline: Instant,
) -> Option<Fail> {
    if since.is_some_and(|(session, seen)| GRANT.revokes(session) != *seen) {
        return Some(fail(
            "revoked",
            "The owner stopped the browser before this step ran.",
        ));
    }
    if ticket.is_some_and(|t| !GRANT.still(t)) {
        return Some(fail(
            "grant_ended",
            "The owner's grant ended before this step ran.",
        ));
    }
    (Instant::now() >= deadline).then(|| fail("timed_out", "The batch ran out of time."))
}

struct Progress {
    tab: Value,
    steps: Vec<Value>,
    from: Value,
    to: Value,
    lists: [Vec<Value>; 7],
    more: u64,
    error: Option<Value>,
}

const DIFF_LISTS: [&str; 7] = [
    "added",
    "removed",
    "dialogs",
    "popups",
    "pop_ups",
    "page_errors",
    "downloads",
];
/// The lists a reply carries even when nothing is in them. The rest (message boxes, page errors,
/// downloads) are named only when there is something to say.
const ALWAYS_LISTED: usize = 4;

impl Progress {
    fn new() -> Self {
        Self {
            tab: Value::Null,
            steps: Vec::new(),
            from: Value::Null,
            to: Value::Null,
            lists: Default::default(),
            more: 0,
            error: None,
        }
    }

    fn take(&mut self, piece: &Value) {
        self.tab = piece["tab_id"].clone();
        if let Some(steps) = piece["steps"].as_array() {
            self.steps.extend(steps.iter().cloned());
        }
        let diff = &piece["diff"];
        if self.from.is_null() {
            self.from = diff["url"]["from"].clone();
        }
        if !diff["url"]["to"].is_null() {
            self.to = diff["url"]["to"].clone();
        }
        for (list, key) in self.lists.iter_mut().zip(DIFF_LISTS) {
            if let Some(items) = diff[key].as_array() {
                list.extend(items.iter().cloned());
            }
        }
        self.more += diff["more"].as_u64().unwrap_or(0);
        if piece["ok"] == json!(false) {
            self.error = Some(piece["error"].clone());
        }
    }

    fn into_reply(self, total: usize) -> Value {
        let url = if self.from.is_null() || self.to.is_null() {
            Value::Null
        } else {
            json!({ "from": self.from, "to": self.to })
        };
        let mut diff = serde_json::Map::new();
        diff.insert("url".into(), url);
        diff.insert("more".into(), json!(self.more));
        for (i, (key, mut list)) in DIFF_LISTS.iter().zip(self.lists).enumerate() {
            list.truncate(MAX_DIFF_ENTRIES);
            if i < ALWAYS_LISTED || !list.is_empty() {
                diff.insert((*key).into(), Value::Array(list));
            }
        }
        let mut out = json!({
            "tab_id": self.tab,
            "ok": self.error.is_none(),
            "skipped": total - self.steps.len(),
            "steps": self.steps,
            "diff": diff,
        });
        if let Some(error) = self.error {
            out["error"] = error;
        }
        out
    }
}

/// What a batch runs under: the grant it was admitted by, or (for a call the owner approved) the
/// revoke counts read when it started, and the saved logins when a step types one.
struct Under {
    ticket: Option<Ticket>,
    since: Option<(String, Seen)>,
    store: Option<fill::Source>,
    /// A helper's lend: its session, the lend's number and the sites it may act on.
    lent: Option<(String, u64, Vec<String>)>,
}

/// Runs the steps one command at a time. The extension runs a batch as one command the host
/// cannot interrupt, so the host sends each step itself and looks at the grant, the clock and
/// the tab's origin first. When a batch that typed a saved login fails, the extension is told to
/// clear the fields it filled.
fn run_steps(
    server: &ProbeServer,
    steps: &[Value],
    profile: &str,
    under: &Under,
    (tab, expect): (i64, String),
) -> Result<Value, Fail> {
    let mut typed = false;
    let out = send_steps(server, steps, profile, under, (tab, &expect), &mut typed);
    let failed = out.as_ref().map_or(true, |r| r["ok"] != json!(true));
    if typed && failed {
        // Best effort: the page may be gone.
        let clear = json!({ "tab_id": tab });
        let _ = server.send_command(Some(profile), "clear_filled", &clear, COMMAND_TIMEOUT);
    }
    out
}

fn send_steps(
    server: &ProbeServer,
    steps: &[Value],
    profile: &str,
    under: &Under,
    (tab, expect): (i64, &str),
    typed: &mut bool,
) -> Result<Value, Fail> {
    let deadline = Instant::now() + ACT_TIMEOUT;
    let mut progress = Progress::new();
    let lent = under.lent.as_ref().map(|(h, id, _)| (h.clone(), *id));
    let stopped = || {
        stop_before_step(under.ticket.as_ref(), under.since.as_ref(), deadline).or_else(|| {
            lent.as_ref()
                .filter(|l| !lend::still(l))
                .map(|_| fail("lend_ended", "The browser lend ended before this step ran."))
        })
    };
    for step in steps {
        let stop = stopped()
            .or_else(|| {
                let left = deadline.saturating_duration_since(Instant::now());
                match origin_of_tab(server, profile, tab, left) {
                    Ok(origin) if origin == expect => None,
                    Ok(_) => Some(fail(
                        "origin_mismatch",
                        "The tab is on a different site than the owner approved.",
                    )),
                    Err(e) => Some(e),
                }
            })
            // The look at the tab takes a round trip to the browser: look at the grant again
            // right before the step goes out, so a revoke during it still stops this step.
            .or_else(stopped);
        // A saved login is read only here, after every check above passed for this step.
        let (command, stop) = match (stop, fill::is_secret(step), under.store.as_ref()) {
            (Some(stop), _, _) => (Value::Null, Some(stop)),
            (None, false, _) => (step.clone(), None),
            (None, true, Some(store)) => match fill::command(store, step, expect) {
                Ok(command) => (command, None),
                Err(e) => (Value::Null, Some(e)),
            },
            (None, true, None) => (
                Value::Null,
                Some(fail(
                    "approval_required",
                    "a saved login needs the owner's card",
                )),
            ),
        };
        if let Some((code, message)) = stop {
            if progress.steps.is_empty() {
                return Err((code, message));
            }
            progress.error = Some(json!({ "code": code, "message": message }));
            break;
        }
        *typed |= fill::is_secret(step);
        let left = deadline.saturating_duration_since(Instant::now());
        let mut sent = json!({ "step": command, "tab_id": tab, "expect_origin": expect });
        if let Some((_, _, origins)) = &under.lent {
            sent["allowed_origins"] = json!(origins);
        }
        let reply = server
            .send_command(Some(profile), "act", &sent, left)
            .map_err(|e| bridge_fail(&e))
            .and_then(|r| unwrap_reply(&r));
        fill::wipe(&mut sent);
        match reply {
            Ok(piece) if fill::is_secret(step) => progress.take(&fill::report(step, piece)),
            Ok(piece) => progress.take(&piece),
            Err(e) if progress.steps.is_empty() => return Err(e),
            Err((code, message)) => {
                progress.error = Some(json!({ "code": code, "message": message }));
            }
        }
        if progress.error.is_some() {
            break;
        }
    }
    Ok(progress.into_reply(steps.len()))
}

fn act(
    server: &ProbeServer,
    op: &str,
    params: &Value,
    open: fill::Open<'_>,
) -> Result<Value, Fail> {
    let tier = browser_policy::classify(op, params);
    let sent = extension_params(op, params)?;
    let method = format!("browser.{op}");
    let session = browser_approval::verified_session(&method, params).map_err(session_fail)?;
    let profile = profile_of(server, params)?;
    let target = act_target(params)?;
    let steps: Vec<Value> = match sent.get("steps").and_then(Value::as_array) {
        Some(list) => list.clone(),
        None => vec![sent["step"].clone()],
    };
    let under = match tier {
        Tier::Granted => {
            let ticket = GRANT.admit(&session, &profile).ok_or_else(|| {
                fail(
                    "grant_required",
                    "Acting in the browser needs the owner's grant. Call the `grant` action: it asks the owner on a card.",
                )
            })?;
            browser_approval::spend_call(&method, params).map_err(session_fail)?;
            Under {
                ticket: Some(ticket),
                since: None,
                store: None,
                lent: None,
            }
        }
        // Scrolling changes nothing on a page: no grant and no card, but the call still proves
        // which chat it comes from.
        Tier::Free => {
            browser_approval::spend_call(&method, params).map_err(session_fail)?;
            Under {
                ticket: None,
                since: None,
                store: None,
                lent: None,
            }
        }
        _ => {
            // Read before the card is spent: a stop from here on beats this call.
            let since = (session.clone(), GRANT.revokes(&session));
            browser_approval::consume(&method, params).map_err(approval_fail)?;
            let store = if steps.iter().any(fill::is_secret) {
                let store = fill::Source::of(params, &steps, open)?;
                fill::check_all(&store, &steps, &target.1)?;
                Some(store)
            } else {
                None
            };
            Under {
                ticket: None,
                since: Some(since),
                store,
                lent: None,
            }
        }
    };
    run_steps(server, &steps, &profile, &under, target)
}

fn run(
    server: &ProbeServer,
    op: &str,
    params: &Value,
    open: fill::Open<'_>,
) -> Result<Value, Fail> {
    if browser_policy::classify(op, params) == Tier::Blocked {
        return Err(fail("blocked", browser_policy::HARD_BLOCK_MESSAGE));
    }
    if matches!(op, "act" | "act_batch") {
        return act(server, op, params, open);
    }
    let sent = extension_params(op, params)?;
    let named = params
        .get("profile")
        .and_then(Value::as_str)
        .is_some_and(|n| !n.is_empty());
    if op == "tabs" && !named && server.profiles().len() > 1 {
        return Ok(all_tabs(server));
    }
    let profile = profile_of(server, params)?;
    let reply = server
        .send_command(Some(&profile), op, &sent, timeout_for(op))
        .map_err(|e| match e {
            ChromeBridgeError::ChromeNotRunning => not_connected(server),
            other => bridge_fail(&other),
        })?;
    unwrap_reply(&reply)
}

/// Ends the grants of the session that asked. The session must prove itself: a call that names
/// none, or whose proof does not hold, ends nothing. Takes no bridge lock and waits for no command
/// in flight.
fn revoke(params: &Value) -> Result<Value, Fail> {
    let session = browser_approval::spend_call("browser.revoke", params).map_err(session_fail)?;
    GRANT.end_session(&session);
    lend::end_by(&session);
    Ok(json!({ "granted": false }))
}

/// Ends every grant of every session, for the owner's own "stop" (a typed command on this
/// computer). The `browser` tool cannot name it, and nothing a page or a model sends reaches it.
/// Nothing signed before it can be used after it.
fn revoke_all() -> Value {
    GRANT.end_all();
    lend::end_all();
    browser_approval::forget_challenges();
    json!({ "granted": false })
}

fn grant(server: &ProbeServer, params: &Value) -> Result<Value, Fail> {
    if browser_policy::classify("grant", params) == Tier::Blocked {
        return Err(fail("blocked", browser_policy::HARD_BLOCK_MESSAGE));
    }
    // Read before the owner's card is spent: a revoke from here on beats this grant.
    let session =
        browser_approval::verified_session("browser.grant", params).map_err(session_fail)?;
    let seen = GRANT.revokes(&session);
    let profile = profile_of(server, params)?;
    browser_approval::consume("browser.grant", params).map_err(approval_fail)?;
    let minutes = browser_policy::grant_minutes(params);
    if !GRANT.start(&session, &profile, seen, Duration::from_secs(minutes * 60)) {
        return Err(fail(
            "grant_revoked",
            "A revoke came in while this grant was being made, so it did not start. Ask again.",
        ));
    }
    Ok(json!({ "granted_for_secs": minutes * 60 }))
}

/// Answers a `browser.*` method.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, Fail> {
    match method {
        "browser.challenge" => {
            return Ok(json!({ "challenge": browser_approval::challenge() }));
        }
        "browser.revoke" => return revoke(params),
        "browser.revoke_all" => return Ok(revoke_all()),
        "browser.logins" => return fill::list(&fill::Store::system),
        // Meetings the owner took notes of are on disk, so Chrome need not be open.
        m if m.starts_with("browser.meet_") => {
            return meetings(
                &crate::meet_journal::dir_for(&default_socket_path()),
                m,
                params,
            );
        }
        _ => {}
    }
    let server = BRIDGE.lock().expect("bridge lock poisoned").clone();
    let Some(server) = server else {
        return Err(match WANTED.load(Ordering::SeqCst) {
            true => fail(
                "already_serving",
                "another HQ host on this computer holds the connection to Chrome; this one takes it over as soon as that one lets go",
            ),
            false => bridge_fail(&ChromeBridgeError::ChromeNotRunning),
        });
    };
    answer(&server, method, params)
}

/// `browser.meet_list`, `meet_read` and `meet_done`: the caption journals in `dir`.
fn meetings(dir: &std::path::Path, method: &str, params: &Value) -> Result<Value, Fail> {
    let session = || params["session"].as_str().unwrap_or("");
    let failed = |e: std::io::Error| fail("meeting_unavailable", e.to_string());
    match method {
        "browser.meet_list" => Ok(json!({
            "meetings": crate::meet_journal::list(dir, std::time::SystemTime::now()),
        })),
        "browser.meet_read" => crate::meet_journal::read(dir, session()).map_err(failed),
        "browser.meet_done" => {
            crate::meet_journal::remove(dir, session()).map_err(failed)?;
            Ok(json!({}))
        }
        _ => Err(fail("unknown_method", "no such meeting method")),
    }
}

/// How long a profile has to say how many tabs it has open now.
const COUNT_TIMEOUT: Duration = Duration::from_secs(3);

/// The tabs open in a profile now. The list from its `hello` is as old as the connection, so it is
/// only the fallback.
fn live_tab_count(server: &ProbeServer, profile: &ProfileSnapshot) -> usize {
    server
        .send_command(Some(&profile.profile_id), "tabs", &json!({}), COUNT_TIMEOUT)
        .ok()
        .and_then(|reply| unwrap_reply(&reply).ok())
        .and_then(|r| r["tab_count"].as_u64())
        .map_or(profile.tabs.len(), |n| n as usize)
}

/// Why no Chrome profile is connected, in words the owner can act on.
fn not_connected(server: &ProbeServer) -> Fail {
    let why = if server.paused_by_owner() {
        "The Agent HQ extension is paused: press Resume in its toolbar popup."
    } else if !crate::chrome_install::is_installed() {
        "The Agent HQ extension was never set up on this computer: run `hq chrome install` there and load the folder it prints."
    } else {
        "No Chrome profile with the Agent HQ extension is connected: Chrome is closed, or the extension is turned off in chrome://extensions."
    };
    fail(ChromeBridgeError::ChromeNotRunning.code(), why)
}

fn answer(server: &ProbeServer, method: &str, params: &Value) -> Result<Value, Fail> {
    answer_with(server, method, params, &fill::Store::system)
}

/// [`answer`] with the saved logins opened by `open`. Whatever a page hands back passes the
/// scrub on the way out, errors included.
fn answer_with(
    server: &ProbeServer,
    method: &str,
    params: &Value,
    open: fill::Open<'_>,
) -> Result<Value, Fail> {
    match dispatch(server, method, params, open) {
        Ok(mut out) => {
            scrub::value(&mut out);
            Ok(out)
        }
        Err((code, message)) => Err((code, scrub::text(&message))),
    }
}

fn dispatch(
    server: &ProbeServer,
    method: &str,
    params: &Value,
    open: fill::Open<'_>,
) -> Result<Value, Fail> {
    match method {
        "browser.profiles" => {
            let profiles: Vec<Value> = server
                .profiles()
                .iter()
                .map(|p| {
                    json!({
                        "profile": p.profile_id,
                        "label": p.name(),
                        "chrome_profile": p.chrome_name,
                        "chrome_dir": p.chrome_dir,
                        "tab_count": live_tab_count(server, p),
                        "extension_version": p.version,
                        "last_seen_ms": p.last_seen_ms,
                    })
                })
                .collect();
            if profiles.is_empty() {
                return Err(not_connected(server));
            }
            Ok(json!({ "profiles": profiles }))
        }
        "browser.grant" => grant(server, params),
        "browser.lend" => lend::lend(server, params),
        "browser.helper" => lend::call(server, params),
        "browser.revoke" => revoke(params),
        "browser.revoke_all" => Ok(revoke_all()),
        "browser.tabs"
        | "browser.focus"
        | "browser.open"
        | "browser.close"
        | "browser.look"
        | "browser.changes"
        | "browser.act"
        | "browser.act_batch"
        | "browser.describe"
        | "browser.login_form"
        | "browser.screenshot"
        | "browser.wait"
        | "browser.console_errors"
        | "browser.network_errors" => run(server, &method["browser.".len()..], params, open),
        other => Err(fail("unknown_method", format!("no method {other:?}"))),
    }
}

#[cfg(test)]
mod tests;
