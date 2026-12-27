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
//! - A lane belongs to whoever opened it (`holder`), as HQ proved who that is. Nobody else can use it.
//! - The owner's chat may have a lane of our engine recorded, and play it again with no network
//!   (`tape.rs`).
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
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

mod files;
mod phone;
mod setup;
mod tape;

use tape::Tape;

type Failure = (&'static str, String);

/// Most lanes alive at once on one computer.
pub const MAX_LANES: usize = 8;
/// A lane nobody has talked to for this long is stopped.
const IDLE_SECS: u64 = 15 * 60;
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

/// A lane's process, with its lines in and out.
struct Worker {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<String>,
}

impl Worker {
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Lane {
    id: String,
    /// Who opened it: nobody else can use, close or see it.
    holder: String,
    worker: Worker,
    next_id: u64,
    last_used: Instant,
    meta: Map<String, Value>,
    phone: Option<phone::Phone>,
    /// The last file or PDF asked for, in base64, until HQ has read it in pieces.
    held: Option<String>,
}

impl Lane {
    fn set(&mut self, key: &str, value: Value) {
        self.meta.insert(key.to_string(), value);
    }

    fn ask(&mut self, op: &Value) -> Result<Value, Failure> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = op.clone();
        request["id"] = json!(id);
        let line = request.to_string();
        if writeln!(self.worker.stdin, "{line}")
            .and_then(|()| self.worker.stdin.flush())
            .is_err()
        {
            return Err(("lane_gone", "the lane's process has stopped".into()));
        }
        self.last_used = Instant::now();
        match self.worker.replies.recv_timeout(REPLY_WAIT) {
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

    fn kill(&mut self) {
        self.worker.kill();
        if let Some(phone) = &self.phone {
            phone.stop();
        }
    }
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
    map: Mutex<HashMap<String, Lane>>,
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

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Lane>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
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

    fn ended(&self, mut lane: Lane, state: &str) {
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
                .filter(|(_, l)| l.last_used.elapsed().as_secs() > IDLE_SECS)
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
            let orphan = v.get("ended_at").is_some_and(Value::is_null)
                && !self.lock().contains_key(v["id"].as_str().unwrap_or(""));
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
        Ok((
            Worker {
                child,
                stdin,
                replies,
            },
            hello,
        ))
    }

    /// Takes a lane out of the map for one call, when it is the caller's. HQ's own chat may also end
    /// (`any`) a lane somebody else holds.
    fn take(&self, p: &Value, any: bool) -> Result<Lane, Failure> {
        let id = p["lane"].as_str().unwrap_or("");
        let holder = holder_of(p);
        let mut map = self.lock();
        map.get(id)
            .is_some_and(|l| l.holder == holder || (any && holder == HQ))
            .then(|| map.remove(id))
            .flatten()
            .ok_or(("no_lane", "there is no running lane with that id".into()))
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
                None => self.profile(name)?,
            });
        }
        let (all, theirs) = {
            let map = self.lock();
            let theirs = map.values().filter(|l| l.holder == holder).count();
            (map.len(), theirs)
        };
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
        let id = {
            let mut n = self.counter.lock().unwrap_or_else(|p| p.into_inner());
            *n += 1;
            format!("l{}-{}", now(), *n)
        };
        let extra = self.tape_args(tape.as_ref(), &id)?;
        let (mut worker, mut hello) = self.start_worker(engine, &extra)?;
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
        let mut lane = Lane {
            id: id.clone(),
            holder: holder.clone(),
            worker,
            next_id: 0,
            last_used: Instant::now(),
            meta,
            phone: on_phone,
            held: None,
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
        // Our own engine refuses a request with words it does not know.
        if engine == "chromium" {
            policy["services"] = json!(on("services"));
            policy["target"] = json!(target);
            policy["device"] = json!(device);
            policy["network"] = json!(link);
        } else if let Some(link) = link {
            policy["network"] = json!(link);
        }
        if keep_files {
            policy["downloads"] = files::download_policy();
        }
        let mut init = json!({ "op": "init", "policy": policy, "profiles": profiles });
        if let Some(phone) = &lane.phone {
            init["phone"] = phone.for_worker();
        }
        let reply = match lane.ask(&init) {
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
        self.write_meta(&lane.meta);
        self.lock().insert(id.clone(), lane);
        Ok(
            // `record` and `play` back, so HQ knows a host that took no notice of them.
            json!({ "lane": id, "keep_files": keep_files, "engine": engine, "device": device, "network": network, "data_limit_kb": data_limit, "target": target, "holder": holder, "profiles": reply["result"]["profiles"], "record": matches!(tape, Some(Tape::Record)), "play": match &tape { Some(Tape::Play(from)) => Some(from), _ => None } }),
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
        ) && !(op == "close" && branched)
        {
            return Err((
                "bad_request",
                "a lane takes open, snapshot, diff, act, sign_in, screenshot, wait, log, network, problems, usage, fork, pdf, download, or close for a branch"
                    .into(),
            ));
        }
        // The host chooses the request id; nothing but the op's own fields passes through.
        let mut clean = request.clone();
        if let Some(o) = clean.as_object_mut() {
            o.remove("id");
        }
        let mut lane = self.take(p, false)?;
        if op == "piece" {
            let at = request["at"].as_u64().unwrap_or(0);
            let reply = files::piece(lane.held.as_deref(), at);
            lane.last_used = Instant::now();
            self.lock().insert(id, lane);
            return Ok(reply);
        }
        // Our own engine has no way to scroll to an element, and would refuse the word.
        let scrolls = op == "screenshot" && clean.get("reference").is_some();
        let ours = lane.meta["engine"] == json!("ekyuma");
        // What one engine can do and the other cannot is said here, before its worker is asked.
        let cannot = if scrolls && ours {
            Some("an ekyuma run cannot scroll to an element: ask without reference")
        } else if !ours && matches!(op.as_str(), "problems" | "usage") {
            Some("only an ekyuma run answers `problems` and `usage`: a chromium run has `log`")
        } else if !ours && (clean.get("find").is_some() || clean.get("from").is_some()) {
            Some("only an ekyuma run searches a page or reads it in parts: leave out find and from")
        } else if !ours && clean.get("accept_dialogs").is_some() {
            Some("only an ekyuma run answers yes to pop-ups: leave out accept_dialogs")
        } else if !ours && op == "network" && clean["network"] == json!("lossy") {
            Some("a lossy link needs the ekyuma engine")
        } else {
            None
        };
        let cannot = cannot.or_else(|| files::cannot(&op, branched, &lane.meta));
        let result = if let Some(message) = cannot {
            Ok(json!({ "ok": false, "error": { "code": "unsupported", "message": message } }))
        } else {
            lane.ask(&clean)
                .map(fitted)
                .map(|reply| files::hold(&mut lane, &op, reply))
        };
        match result {
            Ok(mut reply) => {
                // A branch counts what it used from the fork on: the run's own total is the trunk's.
                if !branched {
                    count_data(&mut lane.meta, &mut reply);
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
                self.write_meta(&lane.meta);
                self.lock().insert(id, lane);
                Ok(reply)
            }
            Err(e) => {
                self.ended(lane, "failed");
                Err(e)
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
        let mut lane = self.take(p, true)?;
        let mut trace = Value::Null;
        if let Ok(log) = lane.ask(&json!({ "op": "log", "since": 0 })) {
            let dir = self.browser.join("runs").join(&lane.id);
            if std::fs::create_dir_all(&dir).is_ok()
                && std::fs::write(dir.join("events.json"), log["result"].to_string()).is_ok()
            {
                trace = json!(dir.to_string_lossy());
            }
        }
        // The chromium worker says what the run used in all, pictures and late requests included.
        if let Ok(mut last) = lane.ask(&json!({ "op": "close" })) {
            count_data(&mut lane.meta, &mut last);
        }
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
        let map = self.lock();
        let mut lanes: Vec<Value> = map
            .values()
            .filter(|l| holder == HQ || l.holder == holder)
            .map(|l| Value::Object(l.meta.clone()))
            .collect();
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
