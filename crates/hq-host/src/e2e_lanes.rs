//! `e2e.*`: browser lanes on this computer. A lane is one `hq e2e-worker` process (the Ekyuma
//! engine, `docs/plans/agent-engine-pure-rust.md`) that reads web pages for a test run. HQ asks the
//! host to open one, send it requests and close it; the host is the egress boundary and the keeper
//! of secrets:
//!
//! - HQ names a **profile**, never a value. The host reads `~/.hq/browser/profiles/<name>.json`
//!   (written by the owner, readable by the owner only) and hands it to the worker on `init`. The
//!   values never travel back: the worker scrubs them from everything it says, and this file never
//!   copies a reply anywhere except to the caller and the run's event log.
//! - A lane may reach only the target's origin (plus origins the owner approved on the card), so
//!   a page cannot send the worker anywhere else. The engine's policy door enforces it too.
//! - The worker runs with an empty environment and its own CPU and memory caps, and is killed
//!   when idle too long, when a reply does not come, or when the host stops.
//! - One small file per lane, `~/.hq/desktop/lanes/<id>.json`, tells the desktop app what is
//!   running. It holds titles and origins HQ chose, never page text and never a secret.
//!
//! - A lane may run on an Android phone plugged into this computer instead (`phone`): in a browser app
//!   kept for tests, never the owner's Chrome.
//! - A lane belongs to whoever opened it (`holder`), as HQ proved who that is. Nobody else can use it
//!   unless they invite them: then one at a time acts and the others watch (`share.rs`).
//! - The owner's chat may have a lane of our engine recorded, and play it again with no network
//!   (`tape.rs`). HQ can also open a **sealed** lane, played from pages it hands over itself.
//!
//! The model never reaches this module by itself: `e2e` and `test_browser` (hq-tools) have the owner's
//! yes before `e2e.open`, and the gate lists these four methods.

use crate::browser_policy::LENT_LOGINS;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

mod check;
mod files;
mod phone;
mod setup;
mod share;
mod tape;

use share::Seats;
use tape::Tape;

type Failure = (&'static str, String);

/// Most lanes alive at once. A lane of our engine holds some tens of MB, so a computer has room for
/// many testers at once. A phone does not: a lane is two processes, and Android 12 and later ends
/// child processes past 32 across the whole phone.
pub const MAX_LANES: usize = if cfg!(target_os = "android") { 8 } else { 24 };
/// Most of them that may be Chromium, which holds hundreds of MB each.
const MAX_CHROMIUM: usize = 8;
/// A lane nobody has talked to for this long is stopped.
const IDLE_SECS: u64 = 15 * 60;
/// How long after its start an Ekyuma run may still load pages, and how many requests it may make.
/// The engine's own limits are a minute and 200, for one page fetched by a script: a tester that
/// reads and thinks between steps spends a minute before it has seen two pages.
const EKYUMA_RUN_MILLIS: u64 = 60 * 60 * 1000;
const EKYUMA_RUN_REQUESTS: u32 = 2_000;
/// One reply must arrive within this long, or the lane is killed.
const REPLY_WAIT: Duration = Duration::from_secs(60);
const HELLO_WAIT: Duration = Duration::from_secs(10);
/// An ended lane's file stays this long so the owner sees how it ended.
const ENDED_KEEP_SECS: u64 = 24 * 60 * 60;
const MAX_TEXT: usize = 120;
/// The most one line from a worker may be. An engine's picture is a whole PNG, and a page as a PDF or
/// a download comes as one line too.
const MAX_REPLY_BYTES: usize = 24 * 1024 * 1024;
/// The largest picture passed on: HQ reads a reply from this host as one line of at most 1 MiB.
const MAX_PICTURE_B64: usize = 900 * 1024;
const PROTOCOL: u64 = 1;
/// Lanes one tester that is not HQ's own chat may have open, so it cannot take them all.
const MAX_PER_HOLDER: usize = 3;
/// The connections a chromium run can be tested over (`link.cjs`).
const NETWORKS: [&str; 6] = ["online", "3g", "2g", "flaky", "lossy", "offline"];
/// Who holds a lane when the caller names nobody: HQ's own chat.
const HQ: &str = "hq";
/// What the Chromium worker may inherit: where node and the browser are, and nothing else.
const CHROMIUM_ENV: [&str; 6] = [
    "PATH",
    "HOME",
    "NODE_PATH",
    "PLAYWRIGHT_BROWSERS_PATH",
    "HQ_E2E_NO_SANDBOX",
    "ANDROID_ADB_SERVER_PORT",
];

fn over_limit(meta: &Map<String, Value>) -> bool {
    meta.get("data_limit_kb")
        .and_then(Value::as_u64)
        .is_some_and(|limit| meta.get("data_kb").and_then(Value::as_u64) > Some(limit))
}

/// Keeps the data a lane's reply says it has used, and marks the reply once it is over its limit.
fn count_data(meta: &mut Map<String, Value>, reply: &mut Value) {
    let Some(used) = reply["result"]["data_kb"].as_u64() else {
        return;
    };
    meta.insert("data_kb".into(), json!(used));
    if over_limit(meta) {
        reply["result"]["over_data_limit"] = json!(true);
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn plain(s: &str, extra: &[char]) -> bool {
    !s.is_empty()
        && s.chars().count() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

/// Short single-line text HQ chose, safe to show in a sidebar.
fn short(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect::<String>()
        .trim()
        .to_string()
}

/// `scheme://host[:port]` of a URL, or `None` when it is not a plain http(s) origin.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || host.contains('@') || host.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

fn is_private_host(origin: &str) -> bool {
    let host = origin
        .split_once("://")
        .map_or("", |(_, h)| h)
        .rsplit_once(':')
        .map_or_else(
            || origin.split_once("://").map_or("", |(_, h)| h),
            |(h, _)| h,
        );
    let host = host.trim_matches(['[', ']']);
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host
            .strip_prefix("172.")
            .and_then(|r| r.split('.').next())
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (16..32).contains(&n))
}

/// What a mutex guards stays usable when a thread died holding it.
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A lane's lines in and out: one request at a time.
struct Pipes {
    stdin: ChildStdin,
    replies: Receiver<String>,
    next_id: u64,
    /// The last file or PDF asked for, in base64, until HQ has read it in pieces.
    file: Option<String>,
    /// What the last `speed` found, so that the next one says what changed. It stays here: it is
    /// long, and only the engine reads it.
    speed: Option<Value>,
}

impl Pipes {
    fn ask(&mut self, op: &Value) -> Result<Value, Failure> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = op.clone();
        request["id"] = json!(id);
        let line = request.to_string();
        if writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .is_err()
        {
            return Err(("lane_gone", "the lane's process has stopped".into()));
        }
        match self.replies.recv_timeout(REPLY_WAIT) {
            Ok(reply) => {
                let v: Value = serde_json::from_str(&reply).map_err(|_| {
                    (
                        "lane_protocol",
                        "the lane sent a line that is not JSON".into(),
                    )
                })?;
                if v["id"] != json!(id) {
                    return Err((
                        "lane_protocol",
                        "the lane answered a different request".into(),
                    ));
                }
                Ok(v)
            }
            Err(RecvTimeoutError::Timeout) => Err((
                "lane_timeout",
                format!("the lane did not answer within {} s", REPLY_WAIT.as_secs()),
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err(("lane_gone", "the lane's process has stopped".into()))
            }
        }
    }
}

/// A lane's process. Asked outside the runner's lock, so a slow lane holds up nobody else, and
/// killable while it is being asked.
struct Worker {
    child: Mutex<Child>,
    pipes: Mutex<Pipes>,
}

impl Worker {
    fn kill(&self) {
        let mut child = held(&self.child);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A lane stays in the runner's map from the moment it is ready until it ends, busy or not, so it is
/// counted, listed and stopped like any other.
struct Lane {
    id: String,
    /// Whose it is: only they, and whoever they invite, can use or see it.
    holder: String,
    seats: Seats,
    /// What the run may reach and do, as the owner's card said it: what an invited agent needs the
    /// owner's yes to.
    run: Value,
    worker: Arc<Worker>,
    /// Calls that are on their way to the worker or waiting for it.
    busy: usize,
    last_used: Instant,
    meta: Map<String, Value>,
    phone: Option<phone::Phone>,
}

impl Lane {
    fn set(&mut self, key: &str, value: Value) {
        self.meta.insert(key.to_string(), value);
    }

    fn kill(&mut self) {
        self.worker.kill();
        if let Some(phone) = &self.phone {
            phone.stop();
        }
    }
}

/// A lane that is starting. It has its place already, so that two starts cannot take the last one.
struct Opening {
    holder: String,
    /// What `list` says of it.
    meta: Value,
    /// It was closed before it was ready, so it ends as soon as it is.
    stopped: bool,
}

/// Gives a starting lane's place back however the start ends.
struct Place<'a> {
    lanes: &'a Lanes,
    id: String,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        held(&self.lanes.opening).remove(&self.id);
    }
}

/// The lane `p` names, when the caller has a seat on it. With `end` it is to be closed, which only
/// its owner may do, and HQ's own chat for any lane.
fn find<'a>(
    map: &'a mut HashMap<String, Lane>,
    p: &Value,
    end: bool,
) -> Result<&'a mut Lane, Failure> {
    let id = p["lane"].as_str().unwrap_or("");
    let holder = holder_of(p);
    let lane = map.get_mut(id).ok_or_else(no_lane)?;
    let allowed = if end {
        lane.holder == holder || holder == HQ
    } else {
        lane.seats.has(holder)
    };
    if allowed {
        Ok(lane)
    } else if lane.seats.has(holder) {
        Err((
            "not_yours",
            "only whoever started this run can finish it: `leave` it instead".into(),
        ))
    } else {
        Err(no_lane())
    }
}

fn no_lane() -> Failure {
    ("no_lane", "there is no running lane with that id".into())
}

/// A reply with a picture too large to pass on, turned into a refusal.
fn fitted(reply: Value) -> Value {
    let size = |key: &str| reply["result"][key].as_str().map_or(0, str::len);
    if size("png").max(size("data_b64")) <= MAX_PICTURE_B64 {
        return reply;
    }
    json!({ "id": reply["id"], "ok": false, "error": { "code": "too_large", "message": "the picture of this page is too large to send" } })
}

/// A login out of HQ's Lockbox, in the form a lane takes one. It lives as long as the lane.
fn lent_profile(name: &str, lent: &Value) -> Result<Value, Failure> {
    let origins = lent["origins"].as_array().filter(|o| !o.is_empty());
    match (origins, &lent["username"], &lent["password"]) {
        (Some(origins), Value::String(user), Value::String(pass)) => Ok(json!({
            "name": name, "origins": origins, "secrets": { "user": user, "pass": pass },
        })),
        _ => Err((
            "bad_profile",
            format!("the login {name} came without its sites or values"),
        )),
    }
}

fn holder_of(p: &Value) -> &str {
    p["holder"].as_str().filter(|h| !h.is_empty()).unwrap_or(HQ)
}

/// The lanes of one host: where their files go, where profiles live, and what to run.
pub struct Lanes {
    files: PathBuf,
    browser: PathBuf,
    command: Vec<String>,
    /// The node program for the chromium engine; `None` looks for one.
    node: Option<String>,
    /// How `adb` is found.
    adb: fn() -> Option<PathBuf>,
    /// Lock order: a lane's pipes, then `opening`, then `map`. Never ask a worker holding the last two.
    map: Mutex<HashMap<String, Lane>>,
    opening: Mutex<HashMap<String, Opening>>,
    counter: Mutex<u64>,
}

impl Lanes {
    pub fn new(files: PathBuf, browser: PathBuf, command: Vec<String>) -> Self {
        Self {
            files,
            browser,
            command,
            node: None,
            adb: crate::phone_adb::adb_program,
            map: Mutex::new(HashMap::new()),
            opening: Mutex::new(HashMap::new()),
            counter: Mutex::new(0),
        }
    }

    /// Uses this node program for the chromium engine (tests; otherwise one is looked for).
    #[cfg(test)]
    pub fn with_node(mut self, node: &str) -> Self {
        self.node = Some(node.to_string());
        self
    }

    /// Uses this for `adb` (tests; otherwise it is looked for).
    #[cfg(test)]
    pub fn with_adb(mut self, adb: fn() -> Option<PathBuf>) -> Self {
        self.adb = adb;
        self
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Lane>> {
        held(&self.map)
    }

    /// Writes the lane's file for the desktop app: temp file, then rename.
    fn write_meta(&self, meta: &Map<String, Value>) {
        let Some(id) = meta.get("id").and_then(Value::as_str) else {
            return;
        };
        if std::fs::create_dir_all(&self.files).is_err() {
            return;
        }
        let tmp = self.files.join(format!(".{id}.tmp"));
        let dest = self.files.join(format!("{id}.json"));
        if std::fs::write(&tmp, Value::Object(meta.clone()).to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &dest);
        }
    }

    /// Writes who did what beside a shared run's trace, however the run ends.
    fn keep_who(&self, lane: &Lane) -> Option<Value> {
        if !lane.seats.shared() {
            return None;
        }
        let who = json!(lane.seats.did());
        let dir = self.browser.join("runs").join(&lane.id);
        let kept = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("who.json"), who.to_string()));
        if let Err(e) = kept {
            eprintln!("hq host: who did what on {} was not kept: {e}", lane.id);
        }
        Some(who)
    }

    fn ended(&self, mut lane: Lane, state: &str) {
        self.keep_who(&lane);
        lane.kill();
        lane.set("state", json!(state));
        lane.set("ended_at", json!(now()));
        self.write_meta(&lane.meta);
    }

    /// Stops lanes that sat idle too long and deletes files of lanes that ended long ago.
    fn tidy(&self) {
        let stale: Vec<Lane> = {
            let mut map = self.lock();
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, l)| l.busy == 0 && l.last_used.elapsed().as_secs() > IDLE_SECS)
                .map(|(k, _)| k.clone())
                .collect();
            ids.iter().filter_map(|k| map.remove(k)).collect()
        };
        for lane in stale {
            self.ended(lane, "stopped");
        }
        let Ok(dir) = std::fs::read_dir(&self.files) else {
            return;
        };
        for e in dir.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let ended = v.get("ended_at").and_then(Value::as_u64);
            let id = v["id"].as_str().unwrap_or("");
            let orphan = v.get("ended_at").is_some_and(Value::is_null)
                && !held(&self.opening).contains_key(id)
                && !self.lock().contains_key(id);
            if ended.is_some_and(|t| now().saturating_sub(t) > ENDED_KEEP_SECS) || orphan {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn profile(&self, name: &str) -> Result<Value, Failure> {
        if !plain(name, &['-', '_']) {
            return Err((
                "bad_profile",
                "a profile name is letters, digits, - and _".into(),
            ));
        }
        let path = self.browser.join("profiles").join(format!("{name}.json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .map_err(|_| {
                    (
                        "no_profile",
                        format!("there is no profile named {name} on this computer"),
                    )
                })?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err((
                    "profile_too_open",
                    format!("the profile {name} can be read by other users: run chmod 600 on it"),
                ));
            }
        }
        let text = std::fs::read_to_string(&path).map_err(|_| {
            (
                "no_profile",
                format!("there is no profile named {name} on this computer"),
            )
        })?;
        let v: Value = serde_json::from_str(&text).map_err(|_| {
            (
                "bad_profile",
                format!("the profile {name} is not valid JSON"),
            )
        })?;
        if v["name"] != json!(name) {
            return Err((
                "bad_profile",
                format!("the profile file for {name} names another profile"),
            ));
        }
        Ok(v)
    }

    /// Starts the engine's process and reads its first line, which says who it is.
    fn start_worker(&self, engine: &str, extra: &[String]) -> Result<(Worker, Value), Failure> {
        let chromium = engine == "chromium";
        let command = if chromium {
            self.chromium_command()?
        } else {
            self.command.clone()
        };
        let (program, args) = command
            .split_first()
            .ok_or(("unsupported", "no worker command".into()))?;
        let mut cmd = Command::new(program);
        cmd.args(args).args(extra).env_clear();
        if chromium {
            for key in CHROMIUM_ENV {
                if let Some(v) = std::env::var_os(key) {
                    cmd.env(key, v);
                }
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| ("spawn_failed", format!("could not start the lane: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or(("spawn_failed", "no stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or(("spawn_failed", "no stdout".into()))?;
        let (tx, replies) = channel::<String>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) if line.len() > MAX_REPLY_BYTES => return,
                    Ok(_) => {
                        if tx.send(line.trim_end().to_string()).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        let hello = replies
            .recv_timeout(HELLO_WAIT)
            .ok()
            .and_then(|l| serde_json::from_str(&l).ok())
            .unwrap_or(Value::Null);
        let pipes = Pipes {
            stdin,
            replies,
            next_id: 0,
            file: None,
            speed: None,
        };
        Ok((
            Worker {
                child: Mutex::new(child),
                pipes: Mutex::new(pipes),
            },
            hello,
        ))
    }

    /// Takes a place for a lane that is about to start, or says why there is none.
    fn reserve(&self, id: &str, holder: &str, meta: Value) -> Result<Place<'_>, Failure> {
        let chromium = meta["engine"] == json!("chromium");
        let mut opening = held(&self.opening);
        let map = self.lock();
        let all = map.len() + opening.len();
        let theirs = map.values().filter(|l| l.holder == holder).count()
            + opening.values().filter(|o| o.holder == holder).count();
        let browsers = map
            .values()
            .map(|l| &l.meta["engine"])
            .chain(opening.values().map(|o| &o.meta["engine"]))
            .filter(|e| **e == json!("chromium"))
            .count();
        if all >= MAX_LANES {
            return Err((
                "too_many_lanes",
                format!("{MAX_LANES} lanes are already running on this computer"),
            ));
        }
        if holder != HQ && theirs >= MAX_PER_HOLDER {
            return Err((
                "too_many_lanes",
                format!("you have {MAX_PER_HOLDER} runs open: finish one first"),
            ));
        }
        if chromium && browsers >= MAX_CHROMIUM {
            return Err((
                "too_many_lanes",
                format!("{MAX_CHROMIUM} chromium lanes are already running on this computer"),
            ));
        }
        opening.insert(
            id.to_string(),
            Opening {
                holder: holder.to_string(),
                meta,
                stopped: false,
            },
        );
        Ok(Place {
            lanes: self,
            id: id.to_string(),
        })
    }

    /// `e2e.open`: starts a lane. Returns its id and its first reply.
    pub fn open(&self, p: &Value) -> Result<Value, Failure> {
        self.tidy();
        let engine = p.get("engine").and_then(Value::as_str).unwrap_or("ekyuma");
        if engine != "ekyuma" && engine != "chromium" {
            return Err(("unsupported", format!("there is no {engine} engine")));
        }
        let device = p.get("device").and_then(Value::as_str).unwrap_or("desktop");
        if !matches!(device, "desktop" | "phone" | "weak_phone") {
            return Err((
                "unsupported",
                "device is desktop, phone or weak_phone".into(),
            ));
        }
        if device != "desktop" && engine != "chromium" {
            return Err((
                "unsupported",
                "a run as a phone needs the chromium engine".into(),
            ));
        }
        let network = p.get("network").and_then(Value::as_str);
        if let Some(n) = network
            && !NETWORKS.contains(&n)
        {
            let list = NETWORKS.join(", ");
            return Err(("unsupported", format!("network is one of {list}")));
        }
        if network == Some("lossy") && engine != "ekyuma" {
            return Err(("unsupported", "a lossy link needs the ekyuma engine".into()));
        }
        let data_limit = p.get("data_limit_kb").and_then(Value::as_u64);
        let keep_files = p.get("keep_files").and_then(Value::as_bool) == Some(true);
        if keep_files && engine != "ekyuma" {
            return Err((
                "unsupported",
                "keeping files needs the ekyuma engine".into(),
            ));
        }
        let uploads = files::uploads(p).map_err(|why| ("bad_request", why.into()))?;
        if !uploads.is_empty() && engine != "ekyuma" {
            return Err((
                "unsupported",
                "uploading files needs the ekyuma engine".into(),
            ));
        }
        let upload_names: Vec<&str> = uploads.iter().map(|(name, _)| name.as_str()).collect();
        let target = p.get("target").and_then(Value::as_str).unwrap_or("");
        let target = origin_of(target).ok_or((
            "bad_target",
            "target is an origin like http://localhost:3000".into(),
        ))?;
        let mut allow = vec![target.clone()];
        for extra in p
            .get("allow")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let o = extra.as_str().and_then(origin_of).ok_or((
                "bad_target",
                "allow lists origins like https://api.example.com".to_string(),
            ))?;
            if !allow.contains(&o) {
                allow.push(o);
            }
        }
        if allow.len() > 6 {
            return Err(("bad_target", "at most 6 origins per lane".into()));
        }
        let on_phone = match p["phone"].as_str().unwrap_or("") {
            "" => None,
            _ if engine != "chromium" => {
                return Err(("unsupported", "a phone takes the chromium engine".into()));
            }
            id => {
                let app = p["phone_app"].as_str().unwrap_or("");
                let notes = self.browser.join("phones");
                Some(phone::Phone::find((self.adb)(), id, app, &notes)?)
            }
        };
        let holder = holder_of(p).to_string();
        let tape = Tape::asked(p, engine, &holder)?;
        // Old recordings go whenever a run starts, asked for or not.
        self.recordings();
        let mut profiles = Vec::new();
        let mut kept_login = false;
        for name in p
            .get("profiles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = name.as_str().unwrap_or("");
            profiles.push(match p[LENT_LOGINS].get(name) {
                Some(lent) => lent_profile(name, lent)?,
                // A login kept on this computer is for the owner's own chat.
                None if holder != HQ => {
                    return Err((
                        "no_profile",
                        format!("there is no login named {name} to use"),
                    ));
                }
                None => {
                    kept_login = true;
                    self.profile(name)?
                }
            });
        }
        let id = {
            let mut n = held(&self.counter);
            *n += 1;
            format!("l{}-{}", now(), *n)
        };
        let starting = json!({ "id": id, "engine": engine, "target": target, "state": "starting", "steps_done": 0, "started_at": now() });
        let _place = self.reserve(&id, &holder, starting)?;
        let extra = self.tape_args(tape.as_ref(), &id)?;
        let first = self.start_worker(engine, &extra);
        if matches!(tape, Some(Tape::Sealed(_))) {
            self.unseal(&id);
        }
        let (mut worker, mut hello) = first?;
        if hello["error"] == json!(setup::NO_DRIVER) {
            worker.kill();
            self.fetch_driver()?;
            (worker, hello) = self.start_worker(engine, &extra)?;
        }
        if hello["error"] == json!(setup::NO_DRIVER) {
            worker.kill();
            return Err((
                "needs_setup",
                "the browser driver does not start on this computer: it needs node 20 or newer (nodejs.org)".into(),
            ));
        }
        if hello["hello"] != json!("ekyuma") || hello["protocol"] != json!(PROTOCOL) {
            worker.kill();
            self.drop_tape(tape.as_ref(), &id);
            return Err((
                "lane_protocol",
                "the lane did not say hello in a protocol this host knows".into(),
            ));
        }
        let started = now();
        let mut meta = Map::new();
        meta.insert("id".into(), json!(id));
        meta.insert("engine".into(), json!(engine));
        meta.insert(
            "title".into(),
            json!(short(
                p.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("browser test")
            )),
        );
        meta.insert("target".into(), json!(target));
        if let Some(phone) = &on_phone {
            meta.insert("phone".into(), json!(short(&phone.name)));
        }
        meta.insert("state".into(), json!("starting"));
        meta.insert("step".into(), json!("starting"));
        meta.insert("steps_done".into(), json!(0));
        meta.insert("steps_total".into(), Value::Null);
        meta.insert("started_at".into(), json!(started));
        meta.insert("ended_at".into(), Value::Null);
        meta.insert(
            "started_by".into(),
            json!(match p.get("started_by").and_then(Value::as_str) {
                Some("owner") => "owner",
                _ => "hq",
            }),
        );
        meta.insert("trace".into(), Value::Null);
        meta.insert("frame".into(), Value::Null);
        meta.insert("pane".into(), Value::Null);
        meta.insert("network".into(), json!(network));
        meta.insert("data_limit_kb".into(), json!(data_limit));
        meta.insert("data_kb".into(), Value::Null);
        meta.insert("keep_files".into(), json!(keep_files));
        meta.insert("uploads".into(), json!(upload_names));
        let private = if tape.is_some() {
            Some("a recorded or replayed run is for the owner's own chat and is not shared")
        } else if kept_login {
            Some(
                "this run uses a login kept on this computer for the owner's own chat: start one with a Lockbox login to share it",
            )
        } else if on_phone.is_some() {
            Some("a run on a real phone is not shared")
        } else {
            None
        };
        let name = p["name"].as_str().filter(|n| !n.is_empty());
        let name = name.unwrap_or(if holder == HQ { "HQ" } else { "the starter" });
        let mut lane = Lane {
            id: id.clone(),
            holder: holder.clone(),
            seats: Seats::new(&holder, name, private),
            run: Value::Null,
            worker: Arc::new(worker),
            busy: 0,
            last_used: Instant::now(),
            meta,
            phone: on_phone,
        };
        let (own, private): (Vec<_>, Vec<_>) =
            allow.iter().cloned().partition(|o| !is_private_host(o));
        let on = |key: &str| p.get(key).and_then(Value::as_bool) == Some(true);
        let mut policy = json!({
            "scope": "listed",
            "allow": own,
            "allow_private": private,
            "scripts": engine == "ekyuma" && on("scripts"),
        });
        // A data limit is about a poor connection too: it needs the data counted, and on Chromium
        // the app's own copy of itself.
        let link = network.or(data_limit.map(|_| "online"));
        lane.run = json!({
            "engine": engine,
            "addresses": allow,
            "services": engine == "chromium" && on("services"),
            "network": link.is_some(),
            "profiles": p.get("profiles").cloned().unwrap_or_else(|| json!([])),
            "uploads": upload_names,
            "scripts": engine == "ekyuma" && on("scripts"),
        });
        // Our own engine refuses a request with words it does not know.
        if engine == "chromium" {
            policy["services"] = json!(on("services"));
            policy["target"] = json!(target);
            policy["device"] = json!(device);
            policy["network"] = json!(link);
        } else {
            if let Some(link) = link {
                policy["network"] = json!(link);
            }
            if let Some(zone) = p.get("time_zone").and_then(Value::as_str) {
                policy["time_zone"] = json!(zone);
            }
        }
        if engine == "ekyuma" {
            policy["max_millis"] = json!(EKYUMA_RUN_MILLIS);
            policy["max_requests"] = json!(EKYUMA_RUN_REQUESTS);
        }
        if keep_files {
            policy["downloads"] = files::download_policy();
        }
        let mut init = json!({ "op": "init", "policy": policy, "profiles": profiles });
        if !uploads.is_empty() {
            init["files"] = files::upload_specs(&uploads, &allow);
        }
        if let Some(phone) = &lane.phone {
            init["phone"] = phone.for_worker();
        }
        let asked = held(&lane.worker.pipes).ask(&init);
        let reply = match asked {
            Ok(r) if r["ok"] == json!(true) => r,
            Ok(r) => {
                lane.kill();
                self.drop_tape(tape.as_ref(), &id);
                return Err((
                    "lane_init",
                    r["error"]["message"]
                        .as_str()
                        .unwrap_or("init refused")
                        .to_string(),
                ));
            }
            Err(e) => {
                lane.kill();
                self.drop_tape(tape.as_ref(), &id);
                return Err(e);
            }
        };
        if matches!(tape, Some(Tape::Record)) {
            self.label_tape(&id, &lane.meta, &allow);
        }
        lane.set("state", json!("running"));
        lane.set("step", json!("ready"));
        lane.last_used = Instant::now();
        {
            // Held across the insert, so that a close finds the lane in one place or the other.
            let opening = held(&self.opening);
            if opening.get(&id).is_some_and(|o| o.stopped) {
                drop(opening);
                self.ended(lane, "stopped");
                return Err((
                    "stopped",
                    "the run was stopped while it was starting".into(),
                ));
            }
            self.write_meta(&lane.meta);
            self.lock().insert(id.clone(), lane);
        }
        Ok(
            // `record` and `play` back, so HQ knows a host that took no notice of them.
            json!({ "lane": id, "keep_files": keep_files, "uploads": upload_names, "engine": engine, "device": device, "network": network, "data_limit_kb": data_limit, "target": target, "holder": holder, "profiles": reply["result"]["profiles"], "record": matches!(tape, Some(Tape::Record)), "play": match &tape { Some(Tape::Play(from)) => Some(from), _ => None } }),
        )
    }

    /// `e2e.call`: one request to a lane (`open`, `snapshot`, `diff`, `act`, `sign_in`, `screenshot`, `log`,
    /// `fork`, `pdf`, `download`), for the lane itself or one of its branches. Returns the worker's reply
    /// as it is, which has every secret scrubbed, except that a file's bytes are held and read with
    /// `piece`.
    pub fn call(&self, p: &Value) -> Result<Value, Failure> {
        self.tidy();
        let id = p
            .get("lane")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let request = p.get("request").cloned().unwrap_or(Value::Null);
        let op = request
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if share::OPS.contains(&op.as_str()) {
            return self.seats_call(p, &op);
        }
        let Ok(branch) = files::branch_of(&request) else {
            return Err(("bad_request", "branch is a name that fork answered".into()));
        };
        let branched = branch.is_some();
        // `close` here ends one branch. Ending the whole run is `e2e.close`'s job.
        if !matches!(
            op.as_str(),
            "open"
                | "snapshot"
                | "diff"
                | "act"
                | "sign_in"
                | "screenshot"
                | "wait"
                | "log"
                | "network"
                | "problems"
                | "usage"
                | "fork"
                | "pdf"
                | "download"
                | "piece"
                | "audit"
                | "layout"
                | "layout_diff"
                | "speed"
                | "save_check"
                | "check"
        ) && !(op == "close" && branched)
        {
            return Err((
                "bad_request",
                "a lane takes open, snapshot, diff, act, sign_in, screenshot, wait, log, network, problems, usage, fork, pdf, download, audit, layout, layout_diff, speed, save_check, check, or close for a branch"
                    .into(),
            ));
        }
        // The host chooses the request id; nothing but the op's own fields passes through.
        let mut clean = request.clone();
        if let Some(o) = clean.as_object_mut() {
            o.remove("id");
        }
        let holder = holder_of(p).to_string();
        // Only the seat with the wheel changes the page. Scrolling to an element does too.
        let scrolls = op == "screenshot" && clean.get("reference").is_some();
        let as_op = if scrolls { "act" } else { op.as_str() };
        if op == "piece" {
            let worker = {
                let mut map = self.lock();
                let lane = find(&mut map, p, false)?;
                if let Some(why) = lane.seats.refusal(&holder, &op) {
                    return Ok(
                        json!({ "ok": false, "error": { "code": "not_your_turn", "message": why } }),
                    );
                }
                lane.last_used = Instant::now();
                Arc::clone(&lane.worker)
            };
            let pipes = held(&worker.pipes);
            let at = request["at"].as_u64().unwrap_or(0);
            return Ok(files::piece(pipes.file.as_deref(), at));
        }
        let (worker, ours, unfit) = {
            let mut map = self.lock();
            let lane = find(&mut map, p, false)?;
            lane.busy += 1;
            lane.last_used = Instant::now();
            (
                Arc::clone(&lane.worker),
                lane.meta["engine"] == json!("ekyuma"),
                files::cannot(&op, branched, &lane.meta),
            )
        };
        // What one engine can do and the other cannot is said here, before its worker is asked.
        let cannot = if scrolls && ours {
            Some("an ekyuma run cannot scroll to an element: ask without reference")
        } else if !ours && matches!(op.as_str(), "problems" | "usage") {
            Some("only an ekyuma run answers `problems` and `usage`: a chromium run has `log`")
        } else if !ours
            && matches!(
                op.as_str(),
                "audit" | "layout" | "layout_diff" | "speed" | "save_check" | "check"
            )
        {
            Some("only an ekyuma run can do this: start one without engine chromium")
        } else if !ours && (clean.get("find").is_some() || clean.get("from").is_some()) {
            Some("only an ekyuma run searches a page or reads it in parts: leave out find and from")
        } else if !ours && clean["action"]["type"] == json!("attach") {
            Some("only an ekyuma run uploads files: start one without engine chromium")
        } else if !ours && clean.get("accept_dialogs").is_some() {
            Some("only an ekyuma run answers yes to pop-ups: leave out accept_dialogs")
        } else if !ours && clean.get("force").is_some() {
            Some("only an ekyuma run takes force: leave it out")
        } else if !ours && op == "network" && clean["network"] == json!("lossy") {
            Some("a lossy link needs the ekyuma engine")
        } else {
            None
        };
        // A second call to a busy lane waits its turn here. The pipes are let go only once the
        // lane's record is up to date, so a close that was waiting reads it whole.
        let mut pipes = held(&worker.pipes);
        // Looked at in turn order: the wheel may have passed, or the seat gone, while this waited.
        let (whole, watching) = {
            let mut map = self.lock();
            let lane = match find(&mut map, p, false) {
                Ok(lane) => lane,
                Err(gone) => {
                    if let Some(lane) = map.get_mut(&id) {
                        lane.busy = lane.busy.saturating_sub(1);
                    }
                    return Err(gone);
                }
            };
            if let Some(why) = lane.seats.refusal(&holder, as_op) {
                lane.busy = lane.busy.saturating_sub(1);
                return Ok(
                    json!({ "ok": false, "error": { "code": "not_your_turn", "message": why } }),
                );
            }
            // `changes` counts from the last read by anyone, so after somebody else's it would miss
            // things: the whole page is read instead.
            let read = matches!(op.as_str(), "snapshot" | "diff");
            let other = read && lane.seats.read_after_another(&holder);
            // Settled now: the wheel may pass while the worker is busy with this very step.
            let watching = lane.seats.refusal(&holder, "act").is_some();
            (other && op == "diff", watching)
        };
        if whole {
            clean["op"] = json!("snapshot");
        }
        let result = match cannot.or(unfit) {
            Some(message) => {
                Ok(json!({ "ok": false, "error": { "code": "unsupported", "message": message } }))
            }
            None if op == "check" => Ok(self.check(&id, clean["file"].as_str())),
            None => {
                if op == "speed"
                    && let Some(before) = &pipes.speed
                {
                    clean["baseline"] = before.clone();
                }
                pipes.ask(&clean).map(fitted).map(|mut reply| {
                    if let Some(found) = reply["result"]
                        .as_object_mut()
                        .filter(|_| op == "speed")
                        .and_then(|r| r.remove("baseline"))
                    {
                        pipes.speed = Some(found);
                    }
                    files::hold(&mut pipes.file, &op, reply)
                })
            }
        };
        let mut map = self.lock();
        match result {
            Ok(mut reply) => {
                if let Some(lane) = map.get_mut(&id) {
                    lane.busy = lane.busy.saturating_sub(1);
                    lane.last_used = Instant::now();
                    // A branch counts what it used from the fork on: the run's own total is
                    // the trunk's.
                    if !branched {
                        count_data(&mut lane.meta, &mut reply);
                    }
                    if whole && reply["ok"] == json!(true) {
                        reply["result"]["whole_page"] = json!(true);
                    }
                    if watching {
                        reply["watching"] = json!(true);
                    }
                    let done = lane.meta["steps_done"].as_u64().unwrap_or(0) + 1;
                    lane.set("steps_done", json!(done));
                    let step = match op.as_str() {
                        "open" => format!(
                            "open {}",
                            request["url"]
                                .as_str()
                                .and_then(origin_of)
                                .unwrap_or_default()
                        ),
                        "act" => format!(
                            "act {}",
                            request["action"]["type"]
                                .as_str()
                                .unwrap_or("?")
                                .chars()
                                .take(20)
                                .collect::<String>()
                        ),
                        "sign_in" => "sign in".to_string(),
                        "screenshot" => "take a picture".to_string(),
                        other => other.to_string(),
                    };
                    lane.set("step", json!(short(&step)));
                    if matches!(op.as_str(), "open" | "act" | "sign_in" | "wait" | "network") {
                        let failed = if reply["ok"] == json!(true) {
                            ""
                        } else {
                            " (failed)"
                        };
                        lane.seats
                            .record(&holder, &format!("{}{failed}", short(&step)));
                    }
                    self.write_meta(&lane.meta);
                }
                Ok(reply)
            }
            Err(e) => {
                let lane = map.remove(&id);
                drop(map);
                if let Some(lane) = lane {
                    self.ended(lane, "failed");
                }
                Err(e)
            }
        }
    }

    /// The `check` op: a check file run beside the lane, on what the lane may reach.
    fn check(&self, id: &str, file: Option<&str>) -> Value {
        let reach = self.lock().get(id).map(|lane| check::Reach {
            addresses: lane.run["addresses"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_string))
                .collect(),
            scripts: lane.run["scripts"] == json!(true),
        });
        let prepared = match (reach, file) {
            (Some(reach), Some(file)) => check::prepared(file, &reach),
            _ => Err("check needs `file`: the check file as text".into()),
        };
        match prepared {
            Ok(text) => check::run(
                &self.command,
                &self.browser.join("checks"),
                id,
                &text,
                || self.lock().contains_key(id),
            ),
            Err(message) => {
                json!({ "ok": false, "error": { "code": "bad_check", "message": message } })
            }
        }
    }

    /// `e2e.close`: ends a lane. `outcome` is `passed`, `failed` or `stopped`. Saves the run's
    /// event log (redacted URLs, no page text) beside it as the trace.
    pub fn close(&self, p: &Value) -> Result<Value, Failure> {
        let id = p
            .get("lane")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut state = match p.get("outcome").and_then(Value::as_str) {
            Some("passed") => "passed",
            Some("failed") => "failed",
            _ => "stopped",
        };
        {
            let mut opening = held(&self.opening);
            let holder = holder_of(p);
            if let Some(o) = opening.get_mut(&id)
                && (o.holder == holder || holder == HQ)
            {
                o.stopped = true;
                return Ok(
                    json!({ "closed": id, "state": "stopped", "steps": 0, "trace": null, "data_kb": null }),
                );
            }
        }
        let (worker, busy) = {
            let mut map = self.lock();
            let lane = find(&mut map, p, true)?;
            (Arc::clone(&lane.worker), lane.busy > 0)
        };
        // Stopping does not wait for a lane that is in the middle of a call, and so gets no trace of it.
        if busy && state == "stopped" {
            let lane = self.lock().remove(&id).ok_or_else(no_lane)?;
            let (steps, data_kb) = (
                lane.meta["steps_done"].clone(),
                lane.meta["data_kb"].clone(),
            );
            let who = self.keep_who(&lane);
            self.ended(lane, state);
            let mut out = json!({ "closed": id, "state": state, "steps": steps, "trace": null, "data_kb": data_kb });
            if let Some(who) = who {
                out["did"] = json!(who);
            }
            return Ok(out);
        }
        let mut pipes = held(&worker.pipes);
        let mut lane = self.lock().remove(&id).ok_or_else(no_lane)?;
        let mut trace = Value::Null;
        if let Ok(log) = pipes.ask(&json!({ "op": "log", "since": 0 })) {
            let dir = self.browser.join("runs").join(&lane.id);
            if std::fs::create_dir_all(&dir).is_ok()
                && std::fs::write(dir.join("events.json"), log["result"].to_string()).is_ok()
            {
                trace = json!(dir.to_string_lossy());
            }
        }
        // The chromium worker says what the run used in all, pictures and late requests included.
        if let Ok(mut last) = pipes.ask(&json!({ "op": "close" })) {
            count_data(&mut lane.meta, &mut last);
        }
        let who = self.keep_who(&lane);
        lane.set("trace", trace.clone());
        let steps = lane.meta["steps_done"].clone();
        let (data_kb, limit) = (
            lane.meta["data_kb"].clone(),
            lane.meta["data_limit_kb"].clone(),
        );
        // A run that used more mobile data than it was allowed did not pass, whatever else did.
        let over = over_limit(&lane.meta);
        if over && state == "passed" {
            state = "failed";
        }
        self.ended(lane, state);
        let mut out = json!({ "closed": id, "state": state, "steps": steps, "trace": trace, "data_kb": data_kb });
        if let Some(who) = who {
            out["did"] = json!(who);
        }
        if over {
            out["over_data_limit"] = json!(true);
            out["data_limit_kb"] = limit;
        }
        Ok(out)
    }

    /// `e2e.list`: the caller's running lanes, as their files say. HQ's own chat sees them all.
    pub fn list(&self, p: &Value) -> Value {
        self.tidy();
        let holder = holder_of(p);
        // Asked before the lanes are held: adb can take its time.
        let phones = (p["phones"] == json!(true)).then(|| phone::ready((self.adb)()));
        let opening = held(&self.opening);
        let map = self.lock();
        let mut lanes: Vec<Value> = map
            .values()
            .filter(|l| holder == HQ || l.seats.has(holder))
            .map(|l| Value::Object(l.meta.clone()))
            .chain(
                opening
                    .iter()
                    .filter(|(id, o)| {
                        !map.contains_key(*id) && !o.stopped && (holder == HQ || o.holder == holder)
                    })
                    .map(|(_, o)| o.meta.clone()),
            )
            .collect();
        drop((map, opening));
        lanes.sort_by_key(|v| v["started_at"].as_u64());
        // `holders`: this host keeps one tester's lanes from another, which HQ checks before it lets
        // anybody but its own chat start one.
        let mut out = json!({ "lanes": lanes, "max": MAX_LANES, "holders": true });
        if holder == HQ {
            out["profiles"] = json!(self.profile_names());
            out["recordings"] = json!(self.recordings());
        }
        if let Some(phones) = phones {
            out["phones"] = json!(phones);
        }
        out
    }

    /// The logins kept on this computer, by name, so that a run naming one that is not here is
    /// stopped before the owner is asked about it.
    fn profile_names(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.browser.join("profiles")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = dir
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                name.strip_suffix(".json").map(str::to_string)
            })
            .collect();
        names.sort_unstable();
        names
    }

    /// Stops every lane. A host that dies needs no call: each worker's stdin closes with it and
    /// the worker exits.
    #[cfg(test)]
    pub fn stop_all(&self) {
        let all: Vec<Lane> = self.lock().drain().map(|(_, l)| l).collect();
        for lane in all {
            self.ended(lane, "stopped");
        }
    }
}

/// The lanes of this host process. The worker is this program's own `e2e-worker` subcommand, with
/// caps the engine enforces on itself.
fn global() -> &'static Lanes {
    static LANES: OnceLock<Lanes> = OnceLock::new();
    LANES.get_or_init(|| {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut command = vec![
            exe,
            "e2e-worker".into(),
            "--max-cpu-secs".into(),
            "900".into(),
        ];
        if cfg!(any(target_os = "linux", target_os = "android")) {
            command.extend(["--max-memory-mb".into(), "1536".into()]);
        }
        Lanes::new(
            crate::desk::desktop_dir().join("lanes"),
            hq_core::config::HqConfig::hq_dir().join("browser"),
            command,
        )
    })
}

/// Answers an `e2e.*` method with the lanes of this program. A host calls it, and so does a hub that
/// has no host program (the phone).
pub fn call(method: &str, p: &Value) -> Result<Value, Failure> {
    run(global(), method, p)
}

pub(crate) fn run(lanes: &Lanes, method: &str, p: &Value) -> Result<Value, Failure> {
    match method {
        "e2e.open" => lanes.open(p),
        "e2e.call" => lanes.call(p),
        "e2e.close" => lanes.close(p),
        "e2e.list" => Ok(lanes.list(p)),
        other => Err(("unknown_method", format!("no method {other:?}"))),
    }
}

#[cfg(test)]
mod tests;
