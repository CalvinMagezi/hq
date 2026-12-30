//! `phone.*`: HQ reaches the owner's phone through `adb` from this computer (rung 3 of the phone
//! control ladder, `docs/PHONE_ADB.md`).
//!
//! The model never gets a shell on the phone. This module is the host's half of `phone_adb`
//! (`hq-tools`): the owner approves a session on a card, and for up to fifteen minutes HQ may ask for
//! the typed operations in [`allow`] and nothing else (grant a named permission to one of HQ's own
//! apps, make one the holder of a role, change a named setting, install or remove one of HQ's own
//! apps from a file the owner approved by digest, take a screenshot into a folder here). No word of
//! a command comes from the caller; the host builds each from a list entry and runs `adb` without a
//! shell on this side (`runner`).
//!
//! The session ends by itself:
//! - after [`SESSION_SECS`], and it cannot be extended, only started again by a new approval;
//! - when the phone is locked or its screen is off, noticed before every operation (and by `status`);
//! - when the phone is unplugged, unauthorised or stops answering;
//! - when the owner stops it (`phone.stop`), which `Stop everything` also does and which never waits
//!   on an operation in flight.
//!
//! Plain words for every way it can fail: a phone that has not accepted "Allow USB debugging" is told
//! so in a sentence, never as an `adb` error. The screen is never read for what is on it: a
//! screenshot is a file on this computer, refused when the app in front is on the deny list the
//! voice assistant uses (`allow::DENIED_WORDS`, kept equal to `ScreenContext.kt` by a test) or when
//! the host cannot tell which app that is. Text the phone prints is never returned as it came.

mod read;
mod runner;
pub(crate) use read::{Screen as PhoneScreen, lock_asks_nothing, screen as phone_screen};
#[cfg(test)]
mod script_tests;
#[cfg(test)]
mod tests;

use crate::phone_allow::{self as allow, Class, Op};
use read::{Listed, Screen, State};
use runner::{Adb, Out, RealAdb, RunError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

type Failure = (&'static str, String);

/// The `adb` program on this computer, when there is one.
pub(crate) fn adb_program() -> Option<PathBuf> {
    runner::program()
}

/// Whether the phone is on and unlocked, from its `dumpsys power` and `dumpsys window policy`.
pub(crate) fn is_open(power: &str, policy: &str) -> bool {
    read::screen(power, policy) == Screen::Open
}

/// The apps the phone's focus lines name; empty when a line names none it can read.
pub(crate) fn front_apps(dump: &str) -> Vec<String> {
    read::foreground(dump)
}

/// How long a session lasts. Fixed: no argument changes it.
pub use crate::phone_allow::SESSION_SECS;
/// Operations one session may run, so a loop cannot hammer the phone for the whole quarter hour.
pub const MAX_OPS: u32 = 60;
const LOOK: Duration = Duration::from_secs(20);
const CHANGE: Duration = Duration::from_secs(60);
const INSTALL: Duration = Duration::from_secs(180);
/// Screenshots kept on this computer, newest first.
const KEEP_SHOTS: usize = 10;
/// The audit file is moved aside once it is bigger than this.
const AUDIT_CAP: u64 = 256 * 1024;
const PHONE_SHOT: &str = "/data/local/tmp/hq-shot.png";

fn fail<T>(code: &'static str, message: impl Into<String>) -> Result<T, Failure> {
    Err((code, message.into()))
}

#[derive(Clone)]
struct Session {
    /// Which session this is. A newer one has a different id, so a late step of an older one never
    /// touches it.
    id: u64,
    serial: String,
    /// When it ends, on the engine's clock and on the wall clock. Either one passing ends it: a
    /// monotonic clock can stand still while the computer sleeps, the wall clock cannot.
    expires: u64,
    expires_wall: u64,
    ops: u32,
}

/// One engine: the adb it runs, a clock, the folder it keeps files in, and the live session.
pub struct Engine {
    adb: Box<dyn Adb>,
    /// Seconds on a clock that only moves forward.
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    dir: PathBuf,
    session: Mutex<Option<Session>>,
    next_id: AtomicU64,
    /// One operation at a time. Not taken by `stop`, so a stop never waits.
    one_at_a_time: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers one `phone.*` method.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, Failure> {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        let began = Instant::now();
        Engine::new(
            Box::new(RealAdb::new()),
            Box::new(move || began.elapsed().as_secs()),
            hq_core::config::HqConfig::hq_dir().join("phone"),
        )
    });
    engine.call(method, params)
}

/// Ends any live session without asking the phone anything. For a host that is shutting down or
/// locked down; `phone.stop` is the same thing over the wire.
pub(crate) fn end_session() -> bool {
    matches!(call("phone.stop", &json!({})), Ok(v) if v["was_open"] == true)
}

impl Engine {
    pub fn new(adb: Box<dyn Adb>, clock: Box<dyn Fn() -> u64 + Send + Sync>, dir: PathBuf) -> Self {
        Self {
            adb,
            clock,
            dir,
            session: Mutex::new(None),
            next_id: AtomicU64::new(1),
            one_at_a_time: Mutex::new(()),
        }
    }

    pub fn call(&self, method: &str, params: &Value) -> Result<Value, Failure> {
        let result = self.dispatch(method, params);
        // Both come from the list or from this file, never from a word the caller typed.
        let (event, what) = match method {
            "phone.start" => ("start", "-"),
            "phone.stop" => ("stop", "-"),
            "phone.status" => ("status", "-"),
            _ => allow::check(params).map_or(("run", "-"), |op| (op.kind(), op.entry())),
        };
        let outcome = match &result {
            Ok(_) => "done",
            Err((code, _)) => code,
        };
        if event != "status" {
            self.audit(event, what, outcome);
        }
        result
    }

    fn dispatch(&self, method: &str, params: &Value) -> Result<Value, Failure> {
        match method {
            "phone.status" => self.status(),
            "phone.start" => self.start(params),
            "phone.stop" => Ok(self.stop()),
            "phone.run" => self.run(params),
            other => fail("unknown_method", format!("no method {other:?}")),
        }
    }

    /// One line in `audit.log` beside the screenshots: the time, what kind of thing, which entry of
    /// the list (or `-`), how it ended. The three words are `&'static str`, so nothing the phone or the caller said can get in. Only the
    /// owner can read it (mode 0600); it is trimmed when it passes [`AUDIT_CAP`].
    fn audit(&self, event: &'static str, what: &'static str, outcome: &'static str) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::create_dir_all(&self.dir);
        tighten(&self.dir);
        let path = self.dir.join("audit.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > AUDIT_CAP) {
            let _ = std::fs::rename(&path, self.dir.join("audit.log.old"));
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)
        {
            let _ = writeln!(file, "{} {event} {what} {outcome}", epoch_secs());
        }
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    /// The live session, or `None`; one past its time is closed here.
    fn live(&self) -> Option<Session> {
        let mut slot = lock(&self.session);
        if slot
            .as_ref()
            .is_some_and(|s| self.now() >= s.expires || epoch_secs() >= s.expires_wall)
        {
            *slot = None;
        }
        slot.clone()
    }

    /// Ends this session, and only this one.
    fn close(&self, s: &Session) {
        let mut slot = lock(&self.session);
        if slot.as_ref().is_some_and(|live| live.id == s.id) {
            *slot = None;
        }
    }

    /// Whether `s` is still the live session. Checked right before and right after the step that
    /// touches the phone, so a stop (or a lock noticed elsewhere) that came meanwhile is honoured.
    fn still(&self, s: &Session) -> Result<(), Failure> {
        match self.live() {
            Some(now) if now.id == s.id => Ok(()),
            _ => fail(
                "no_session",
                "The phone session ended. Ask the owner to approve a new one.",
            ),
        }
    }

    fn adb(&self, args: &[&str], limit: Duration) -> Result<Out, Failure> {
        let words: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        self.adb_words(&words, limit)
    }

    fn adb_words(&self, args: &[String], limit: Duration) -> Result<Out, Failure> {
        self.adb.run(args, limit).map_err(|e| match e {
            RunError::Missing => (
                "adb_missing",
                "adb is not installed on this computer. Install Android's platform-tools (on a Mac: brew install android-platform-tools), then ask again.".to_string(),
            ),
            RunError::Failed(why) => (
                "adb_failed",
                format!("adb could not be started: {}", read::plain_line(&why, 160)),
            ),
        })
    }

    fn listed(&self) -> Result<Vec<Listed>, Failure> {
        let out = self.adb(&["devices"], LOOK)?;
        if !out.ok() {
            return fail(
                "adb_failed",
                format!(
                    "adb did not list phones: {}",
                    read::plain_line(&out.stderr, 160)
                ),
            );
        }
        Ok(read::devices(&out.stdout))
    }

    fn session_json(&self, s: &Session) -> Value {
        json!({
            "open": true,
            "seconds_left": s.expires.saturating_sub(self.now()),
            "operations_used": s.ops,
            "operations_left": MAX_OPS.saturating_sub(s.ops),
        })
    }

    /// `phone.status`: which phones are plugged in and how each stands, and the session. It asks
    /// adb only for the list, never the phone, so it works on a phone that is locked.
    fn status(&self) -> Result<Value, Failure> {
        let phones = self.listed()?;
        let rows: Vec<Value> = phones
            .iter()
            .map(|p| json!({ "serial": p.serial, "state": p.state.word() }))
            .collect();
        let session = self
            .live()
            .map_or_else(|| json!({ "open": false }), |s| self.session_json(&s));
        Ok(json!({
            "phones": rows,
            "session": session,
            "in_words": describe(&phones),
        }))
    }

    /// `phone.start`: opens a session on exactly one phone that is plugged in, authorised, awake
    /// and unlocked.
    fn start(&self, params: &Value) -> Result<Value, Failure> {
        let wanted = match params.get("serial") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if read::serial_ok(s) => Some(s.clone()),
            Some(_) => return fail("bad_params", "serial is the phone's id as status lists it"),
        };
        if let Some(open) = self.live() {
            let mut v = self.session_json(&open);
            v["already_open"] = json!(true);
            return Ok(v);
        }
        let phones = self.listed()?;
        let chosen = pick(&phones, wanted.as_deref())?;
        let screen = self.screen_of(&chosen.serial)?;
        match screen {
            Screen::Open => {}
            Screen::Locked => {
                return fail(
                    "phone_locked",
                    "The phone is locked or its screen is off. Unlock it and ask again; HQ only acts while the phone is unlocked.",
                );
            }
            Screen::Unknown => return fail("screen_unknown", UNKNOWN_SCREEN),
        }
        let session = Session {
            id: self.next_id.fetch_add(1, Ordering::SeqCst),
            serial: chosen.serial.clone(),
            expires: self.now() + SESSION_SECS,
            expires_wall: epoch_secs() + SESSION_SECS,
            ops: 0,
        };
        let reply = self.session_json(&session);
        // Check and set under one lock, so two starts that overlap leave one session, not a reset.
        let mut slot = lock(&self.session);
        if let Some(open) = slot.as_ref() {
            let mut v = self.session_json(open);
            v["already_open"] = json!(true);
            return Ok(v);
        }
        *slot = Some(session);
        Ok(reply)
    }

    /// `phone.stop`: ends the session at once. Never waits for an operation that is running; the
    /// next one finds no session.
    fn stop(&self) -> Value {
        let was = lock(&self.session).take().is_some();
        json!({ "stopped": true, "was_open": was })
    }

    fn screen_of(&self, serial: &str) -> Result<Screen, Failure> {
        let power = self.adb(&["-s", serial, "shell", "dumpsys", "power"], LOOK)?;
        let policy = self.adb(
            &["-s", serial, "shell", "dumpsys", "window", "policy"],
            LOOK,
        )?;
        for out in [&power, &policy] {
            if read::says_device_gone(&out.stderr) {
                return fail("device_gone", GONE);
            }
        }
        Ok(read::screen(&power.stdout, &policy.stdout))
    }

    /// What must hold before every operation: the phone is still there and authorised, and its
    /// screen is on and unlocked. A phone that is gone or locked ends the session.
    fn guard(&self, s: &Session) -> Result<(), Failure> {
        self.still(s)?;
        let phones = self.listed()?;
        match phones.iter().find(|p| p.serial == s.serial) {
            None => {
                self.close(s);
                return fail("device_gone", GONE);
            }
            Some(p) if p.state == State::Unauthorized => {
                self.close(s);
                return fail("unauthorized", UNAUTHORIZED);
            }
            Some(p) if p.state != State::Ready => {
                self.close(s);
                return fail("device_offline", OFFLINE);
            }
            Some(_) => {}
        }
        match self.screen_of(&s.serial) {
            Ok(Screen::Open) => Ok(()),
            Ok(Screen::Locked) => {
                self.close(s);
                fail(
                    "phone_locked",
                    "The phone locked, so HQ's session on it ended. Unlock the phone and approve a new session to go on.",
                )
            }
            Ok(Screen::Unknown) => fail("screen_unknown", UNKNOWN_SCREEN),
            Err((code, message)) => {
                if code == "device_gone" {
                    self.close(s);
                }
                Err((code, message))
            }
        }
    }

    /// `phone.run`: one typed operation inside the live session.
    fn run(&self, params: &Value) -> Result<Value, Failure> {
        // Everything that needs no phone is decided before touching it.
        let op = allow::check(params).map_err(|m| ("not_allowed", m))?;
        let _one = lock(&self.one_at_a_time);
        let Some(live) = self.live() else {
            return fail(
                "no_session",
                "No phone session is open (it ends after 15 minutes, when the phone locks, or when you stop it). Ask the owner to approve a new one.",
            );
        };
        if live.ops >= MAX_OPS {
            self.close(&live);
            return fail(
                "too_many_ops",
                "This session used all its operations. Ask the owner to approve a new one.",
            );
        }
        self.guard(&live)?;
        // The phone was asked three things above; a stop that came meanwhile wins before the fourth.
        self.still(&live)?;
        let done = match &op {
            Op::Screenshot {} => self.screenshot(&live),
            Op::Install { package, sha256 } => self.install(&live, package, sha256),
            Op::Uninstall { package } => self.uninstall(&live, package),
            other => self.change(&live, other),
        };
        // Count what was tried, whether it worked or not.
        if let Some(s) = lock(&self.session).as_mut()
            && s.id == live.id
        {
            s.ops += 1;
        }
        let mut reply = done?;
        reply["op"] = json!(op.kind());
        reply["class"] = json!(match op.class() {
            Class::Change => "change",
            Class::Install => "install",
        });
        if let Some(now) = self.live() {
            reply["seconds_left"] = json!(now.expires.saturating_sub(self.now()));
        }
        Ok(reply)
    }

    /// Turns a finished adb call into success or a plain failure.
    fn judge(&self, s: &Session, out: &Out, must_say: Option<&str>) -> Result<(), Failure> {
        if out.timed_out {
            return fail(
                "timed_out",
                "The phone did not answer in time. Nothing more was done.",
            );
        }
        let both = format!("{}\n{}", out.stderr, out.stdout);
        if read::says_device_gone(&both) {
            self.close(s);
            return fail("device_gone", GONE);
        }
        let clean = out.ok()
            && !read::says_failed(&both)
            && must_say.is_none_or(|word| out.stdout.contains(word));
        if clean {
            return Ok(());
        }
        let both_lower = both.to_ascii_lowercase();
        let reason = read::cause(&both)
            .map(|w| format!(" The phone's reason code: {w}."))
            .unwrap_or_default();
        if both_lower.contains("securityexception") || both_lower.contains("permission denial") {
            return fail(
                "phone_refused",
                format!(
                    "The phone refused this.{reason} Some phones need a setting turned on first, such as USB debugging (security settings) on Xiaomi or Samsung."
                ),
            );
        }
        fail(
            "adb_failed",
            format!("The phone did not accept it.{reason}"),
        )
    }

    fn change(&self, s: &Session, op: &Op) -> Result<Value, Failure> {
        let words = allow::shell_words(op).map_err(|m| ("not_allowed", m))?;
        let mut args = vec!["-s".to_string(), s.serial.clone(), "shell".to_string()];
        args.extend(words);
        let out = self.adb_words(&args, CHANGE)?;
        self.judge(s, &out, None)?;
        Ok(json!({ "done": true }))
    }

    fn uninstall(&self, s: &Session, package: &str) -> Result<Value, Failure> {
        let args: Vec<String> = ["-s", &s.serial, "uninstall", package]
            .iter()
            .map(|w| (*w).to_string())
            .collect();
        let out = self.adb_words(&args, CHANGE)?;
        self.judge(s, &out, Some("Success"))?;
        Ok(json!({ "done": true }))
    }

    fn install(&self, s: &Session, package: &str, sha256: &str) -> Result<Value, Failure> {
        let missing = |why: &str| ("apk_missing", why.to_string());
        let path = allow::apk_path(&self.dir, package).map_err(|m| ("not_allowed", m))?;
        // The folder must really be inside the phone folder: a link in its place leads elsewhere.
        let inside = self
            .dir
            .canonicalize()
            .ok()
            .zip(path.parent().and_then(|p| p.canonicalize().ok()))
            .is_some_and(|(root, apks)| self.dir.is_absolute() && apks.starts_with(root));
        if !inside {
            return Err(missing(
                "There is no file to install for that app in HQ's phone folder on this computer. Put the app file there (as <package>.apk), then ask again.",
            ));
        }
        let meta = std::fs::symlink_metadata(&path).map_err(|_| {
            missing(
                "There is no file to install for that app in HQ's phone folder on this computer. Put the app file there (as <package>.apk), then ask again.",
            )
        })?;
        if !meta.is_file() {
            return Err(missing(
                "The file to install must be a plain file, not a link or a folder.",
            ));
        }
        if meta.len() == 0 || meta.len() > allow::MAX_APK_BYTES {
            return Err(missing("The file to install is empty or too big."));
        }
        // Copy it to a private file while hashing, then install that copy: the bytes that were
        // checked are the bytes that are installed, even if the original is swapped meanwhile.
        let staged = self.dir.join(format!("staged-{}.apk", s.id));
        let have = copy_and_hash(&path, &staged)
            .map_err(|_| missing("The file to install could not be read."))?;
        let result = (|| {
            if !have.eq_ignore_ascii_case(sha256) {
                return fail(
                    "apk_changed",
                    "The file waiting to be installed is not the one the owner approved (its digest differs). Nothing was installed.",
                );
            }
            self.still(s)?;
            let args = vec![
                "-s".to_string(),
                s.serial.clone(),
                "install".to_string(),
                "-r".to_string(),
                staged.to_string_lossy().into_owned(),
            ];
            let out = self.adb_words(&args, INSTALL)?;
            self.judge(s, &out, Some("Success"))?;
            Ok(json!({ "done": true }))
        })();
        let _ = std::fs::remove_file(&staged);
        result
    }

    fn screenshot(&self, s: &Session) -> Result<Value, Failure> {
        self.screen_is_allowed(s)?;
        let shots = self.dir.join("shots");
        std::fs::create_dir_all(&shots).map_err(|e| {
            (
                "adb_failed",
                format!("could not make the screenshots folder: {e}"),
            )
        })?;
        tighten(&shots);
        let name = format!("shot-{}-{}.png", epoch_secs(), s.ops);
        let dest = shots.join(&name);
        let cap = self.adb(
            &["-s", &s.serial, "shell", "screencap", "-p", PHONE_SHOT],
            CHANGE,
        )?;
        let pull = if cap.ok() {
            let dest_text = dest.to_string_lossy().into_owned();
            self.adb(&["-s", &s.serial, "pull", PHONE_SHOT, &dest_text], CHANGE)
        } else {
            Ok(Out::default())
        };
        // Whatever happened, the copy on the phone goes.
        let _ = self.adb(&["-s", &s.serial, "shell", "rm", "-f", PHONE_SHOT], LOOK);
        // From here a failure or a refusal leaves no picture behind.
        let kept = (|| {
            self.judge(s, &cap, None)?;
            self.judge(s, &pull?, None)?;
            // The app in front may have changed while the picture was taken, and a stop may have come.
            self.screen_is_allowed(s)?;
            self.still(s)
        })();
        if let Err(e) = kept {
            let _ = std::fs::remove_file(&dest);
            return Err(e);
        }
        let bytes = std::fs::metadata(&dest).map_or(0, |m| m.len());
        prune(&shots, KEEP_SHOTS);
        // The file's name only, never its path, and never its pixels.
        Ok(
            json!({ "done": true, "file": name, "folder_on_the_computer": "phone/shots", "bytes": bytes }),
        )
    }

    /// Refuses a screenshot of a screen on the deny list, and of one it cannot identify. Looks at
    /// the focused window and at the focused app behind it: a permission dialog or a share sheet
    /// over a bank app is the focused window, and the bank is the focused app.
    fn screen_is_allowed(&self, s: &Session) -> Result<(), Failure> {
        let out = self.adb(
            &[
                "-s",
                &s.serial,
                "shell",
                "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'",
            ],
            LOOK,
        )?;
        let packages = read::foreground(&out.stdout);
        if packages.is_empty() {
            return fail(
                "screen_denied",
                "HQ could not tell which app is on the screen, so it took no screenshot. Open an ordinary app and ask again.",
            );
        }
        if packages
            .iter()
            .any(|p| allow::screen_denied(p) || allow::owner_keeps_out(&self.dir, p))
        {
            return fail(
                "screen_denied",
                "The app on the screen is one HQ never looks at (a bank, wallet, password manager, the lock screen, a launcher, or HQ itself), so it took no screenshot.",
            );
        }
        Ok(())
    }
}

const GONE: &str = "The phone is no longer connected. Plug it in, check that USB debugging is on, and approve a new session.";
const UNAUTHORIZED: &str = "The phone is asking whether to allow USB debugging from this computer. Look at the phone's screen and tap Allow (tick Always allow from this computer, so it asks only once). Then approve a new session.";
const OFFLINE: &str = "The phone is plugged in but not answering. Unplug the cable, plug it back in, and unlock the phone. Then approve a new session.";
const UNKNOWN_SCREEN: &str = "HQ could not tell whether the phone's screen is on and unlocked, so it did nothing. This phone's answer is not one HQ knows yet.";

/// Picks the one phone to work on, or says in plain words why there is not exactly one.
fn pick<'a>(phones: &'a [Listed], wanted: Option<&str>) -> Result<&'a Listed, Failure> {
    let chosen = match wanted {
        Some(serial) => phones.iter().find(|p| p.serial == serial).ok_or((
            "no_device",
            format!(
                "No phone with the id {serial} is plugged in. Ask for the status to see which are."
            ),
        ))?,
        None => match phones {
            [] => {
                return fail(
                    "no_device",
                    "No phone is connected to this computer. Plug it in with a cable and turn on USB debugging (Developer options).",
                );
            }
            [one] => one,
            many => {
                return fail(
                    "several_devices",
                    format!(
                        "More than one phone is connected ({}). Say which one by its id.",
                        many.iter()
                            .map(|p| p.serial.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
        },
    };
    match chosen.state {
        State::Ready => Ok(chosen),
        State::Unauthorized => fail("unauthorized", UNAUTHORIZED),
        State::Offline => fail("device_offline", OFFLINE),
        State::Other => fail(
            "device_offline",
            "The phone is connected but not in a state HQ can use (it may still be starting, or in recovery). Wait a moment and try again.",
        ),
    }
}

/// One line about the phones, for the owner.
fn describe(phones: &[Listed]) -> String {
    match phones {
        [] => "No phone is connected.".to_string(),
        [p] => format!("One phone is connected and {}.", state_words(p.state)),
        many => format!(
            "{} phones are connected: {}.",
            many.len(),
            many.iter()
                .map(|p| format!("{} ({})", p.serial, state_words(p.state)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn state_words(s: State) -> &'static str {
    match s {
        State::Ready => "ready",
        State::Unauthorized => "waiting for the owner to allow USB debugging on the phone",
        State::Offline => "not answering",
        State::Other => "not in a usable state",
    }
}

/// Copies `from` to a new private file `to` and returns the SHA-256 of what was copied.
fn copy_and_hash(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<String> {
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    let mut input = std::fs::File::open(from)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > allow::MAX_APK_BYTES {
            let _ = std::fs::remove_file(to);
            return Err(std::io::Error::other("too big"));
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Only the owner reads what is in here.
fn tighten(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

/// Keeps the newest `keep` files in `dir`.
fn prune(dir: &std::path::Path, keep: usize) {
    let Ok(rows) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rows
        .filter_map(Result::ok)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, path) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}
