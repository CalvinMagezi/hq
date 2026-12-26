//! Updating this host's own binary from a release the host pulls itself.
//!
//! HQ on another machine (the owner's phone) can ask a host to update, and that is all it sends:
//! a version it expects and whether to go ahead with helpers running. It never sends a binary, an
//! address or a command. The host fetches the signed release from the project's own release
//! source through an [`Updater`] (the `hq` binary supplies one built on `hq-update`, which checks
//! the signed channel pointer and manifest, the platform's SHA-256 and the staged `--version`),
//! swaps the new file over its own, and becomes it: in place with its terminals kept, or, where
//! that cannot be done, by exiting so the service manager starts the new one.
//!
//! How the host was started does not matter. One that a service manager runs has it as the way
//! back from a new build that dies. One somebody started by hand has nothing like that, so it
//! takes a build only if that build says it can take the terminals over, and leaves the kept old
//! build behind as a [`guard`] until the update is confirmed.
//!
//! The swap is undone by the host itself, with no process left behind to do it. Before the swap
//! the old file is copied to `<run dir>/update/hq.previous` and a journal (`update.json`) says an
//! update is pending. A new host reads it at start:
//!
//! * the build that started is not the one the journal expects: nothing changed, the entry is
//!   dropped;
//! * it has started too many times without being confirmed (a crash loop): the old file goes
//!   back and the host exits so the service manager starts it;
//! * otherwise it serves, and waits for `host.update_confirm`, which HQ sends once it has talked
//!   to the new host. No confirmation inside the window puts the old file back the same way.
//!
//! What this cannot undo: a new binary that cannot start at all (a wrong platform, a refused
//! signature), because nothing of it ever runs. The staged file is run once with `--version`
//! before the swap to catch exactly that, and `hq host update --rollback` on the machine undoes
//! the swap by hand.

pub mod guard;

use crate::proto::ErrorBody;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const JOURNAL_FILE: &str = "update.json";
const BACKUP_DIR: &str = "update";
const BACKUP_FILE: &str = "hq.previous";
/// `EX_TEMPFAIL`: a non-zero exit, so a service that restarts only on failure starts the host again.
pub const RESTART_EXIT_CODE: i32 = 75;
/// How long a new host waits for HQ to confirm it before it puts the old file back.
pub const DEFAULT_CONFIRM_WINDOW: Duration = Duration::from_secs(300);
/// Starts of a new build without a confirmation, after which it is taken for a crash loop.
pub const MAX_UNCONFIRMED_BOOTS: u32 = 3;
/// What the swap's rename leaves beside the file for a moment.
const TEMP_SUFFIX: &str = ".hq-update-tmp";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub version: String,
    pub git_sha: String,
}

impl Build {
    /// The same commit, tolerating a short and a long form of its hash.
    pub fn same_commit(&self, other: &str) -> bool {
        sha_matches(&self.git_sha, other)
    }
}

fn sha_matches(a: &str, b: &str) -> bool {
    let n = a.len().min(b.len());
    n >= 7
        && a.get(..n)
            .zip(b.get(..n))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// An update that has been swapped in and not yet confirmed by HQ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub from: Build,
    pub to: Build,
    /// The file that was replaced, and where the old one is kept.
    pub exe: PathBuf,
    pub backup: PathBuf,
    pub swapped_at: i64,
    /// Starts of the new build so far.
    pub boots: u32,
    /// The host was stopped on purpose since the swap, so a [`guard`] leaves it stopped.
    #[serde(default)]
    pub stopped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Confirmed,
    RolledBack,
    /// The journal expected a new build and the old one was running: the swap never took effect.
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finished {
    pub from: Build,
    pub to: Build,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    #[serde(default)]
    pub pending: Option<Pending>,
    #[serde(default)]
    pub last: Option<Finished>,
}

impl Journal {
    /// A missing or unreadable journal is an empty one: a damaged file must not stop the host.
    pub fn load(dir: &Path) -> Self {
        fs::read(dir.join(JOURNAL_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let tmp = dir.join(format!("{JOURNAL_FILE}.tmp"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dir.join(JOURNAL_FILE))?;
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A temp file next to `target`, so the final rename never crosses a filesystem.
fn temp_beside(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(|| "hq".to_string(), |n| n.to_string_lossy().into_owned());
    target.with_file_name(format!(".{name}{TEMP_SUFFIX}"))
}

fn copy_executable(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = fs::remove_file(to);
    fs::copy(from, to)?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    fs::File::open(to)?.sync_all()
}

/// Keeps the file about to be replaced, writes the journal, then renames `staged` over `exe`.
/// A rename gives the new file its own inode, which is also what macOS needs: writing into a
/// binary that has run keeps its cached signature check and kills the next start.
/// On any failure before the rename the journal entry is removed and `exe` is untouched.
pub fn begin(dir: &Path, exe: &Path, staged: &Path, from: Build, to: Build) -> std::io::Result<()> {
    let keep = dir.join(BACKUP_DIR);
    fs::create_dir_all(&keep)?;
    fs::set_permissions(&keep, fs::Permissions::from_mode(0o700))?;
    let backup = keep.join(BACKUP_FILE);
    let tmp = keep.join(format!("{BACKUP_FILE}.tmp"));
    copy_executable(exe, &tmp)?;
    fs::rename(&tmp, &backup)?;
    let mut journal = Journal::load(dir);
    journal.pending = Some(Pending {
        from,
        to,
        exe: exe.to_path_buf(),
        backup,
        swapped_at: now(),
        boots: 0,
        stopped: false,
    });
    journal.save(dir)?;
    let swap = fs::set_permissions(staged, fs::Permissions::from_mode(0o755))
        .and_then(|()| fs::rename(staged, exe));
    if let Err(e) = swap {
        journal.pending = None;
        let _ = journal.save(dir);
        return Err(e);
    }
    if let Some(parent) = exe.parent()
        && let Ok(d) = fs::File::open(parent)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

/// What a starting host does about an update in the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Boot {
    /// No update is waiting for a confirmation.
    Normal,
    /// The new build is running; it has this long to be confirmed.
    Probation,
    /// Put the old file back and exit.
    Rollback(String),
}

/// Called once as a host starts, by the build that is running (`running`). Counts the start.
pub fn on_boot(dir: &Path, running: &Build, max_boots: u32) -> Boot {
    let mut journal = Journal::load(dir);
    let Some(pending) = journal.pending.as_mut() else {
        return Boot::Normal;
    };
    if !pending.to.same_commit(&running.git_sha) {
        // The old build is running: the swap never took, or the file was put back by hand.
        let done = Finished {
            from: pending.from.clone(),
            to: pending.to.clone(),
            outcome: Outcome::NotStarted,
            reason: Some(format!(
                "{} was expected after the swap, but {} started",
                pending.to.version, running.version
            )),
            at: now(),
        };
        journal.pending = None;
        journal.last = Some(done);
        let _ = journal.save(dir);
        return Boot::Normal;
    }
    pending.boots += 1;
    let boots = pending.boots;
    let _ = journal.save(dir);
    if boots > max_boots {
        Boot::Rollback(format!(
            "the new build started {boots} times without being confirmed"
        ))
    } else {
        Boot::Probation
    }
}

/// Notes that the host was stopped on purpose while an update waits, so no guard starts it again.
pub fn stood_down(dir: &Path) {
    let mut journal = Journal::load(dir);
    if let Some(pending) = journal.pending.as_mut() {
        pending.stopped = true;
        let _ = journal.save(dir);
    }
}

/// The new build has been seen working by HQ: the update is final.
pub fn confirm(dir: &Path, running: &Build, to_sha: &str) -> Result<Finished, String> {
    let mut journal = Journal::load(dir);
    let Some(pending) = journal.pending.clone() else {
        // A repeated confirmation of what already happened is not an error.
        return match &journal.last {
            Some(last) if last.outcome == Outcome::Confirmed && last.to.same_commit(to_sha) => {
                Ok(last.clone())
            }
            _ => Err("no update is waiting to be confirmed".into()),
        };
    };
    if !pending.to.same_commit(to_sha) || !pending.to.same_commit(&running.git_sha) {
        return Err(format!(
            "the update waiting is to {}, not {to_sha}",
            pending.to.version
        ));
    }
    let done = Finished {
        from: pending.from,
        to: pending.to,
        outcome: Outcome::Confirmed,
        reason: None,
        at: now(),
    };
    journal.pending = None;
    journal.last = Some(done.clone());
    journal.save(dir).map_err(|e| e.to_string())?;
    Ok(done)
}

/// Puts the kept file back over the one that was swapped in, and records why. The caller then
/// exits so the service manager starts the old build.
pub fn roll_back(dir: &Path, reason: &str) -> std::io::Result<Finished> {
    let mut journal = Journal::load(dir);
    let Some(pending) = journal.pending.clone() else {
        return Err(std::io::Error::other(
            "no update is pending, nothing to undo",
        ));
    };
    let tmp = temp_beside(&pending.exe);
    copy_executable(&pending.backup, &tmp)?;
    fs::rename(&tmp, &pending.exe)?;
    let done = Finished {
        from: pending.from,
        to: pending.to,
        outcome: Outcome::RolledBack,
        reason: Some(reason.to_string()),
        at: now(),
    };
    journal.pending = None;
    journal.last = Some(done.clone());
    journal.save(dir)?;
    Ok(done)
}

/// Puts the build kept by the last update back over `exe`, whether or not that update was
/// confirmed. For the owner at the machine; the running host is not touched until it restarts.
pub fn restore_previous(dir: &Path, exe: &Path) -> std::io::Result<()> {
    let backup = dir.join(BACKUP_DIR).join(BACKUP_FILE);
    if !backup.is_file() {
        return Err(std::io::Error::other(
            "no previous build is kept: this host has not been updated by HQ",
        ));
    }
    let tmp = temp_beside(exe);
    copy_executable(&backup, &tmp)?;
    fs::rename(&tmp, exe)
}

/// What the machine holds for the owner to see, for `host.status`.
pub fn summary(dir: &Path) -> Value {
    let journal = Journal::load(dir);
    json!({ "pending": journal.pending, "last": journal.last })
}

/// What an [`Updater`] found when it looked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Available {
    pub current: Build,
    pub latest: Option<Build>,
    pub update_available: bool,
    /// The release has a binary for this machine's platform.
    pub platform_published: bool,
    pub blocked: bool,
    pub channel: String,
    pub note: Option<String>,
}

/// How a staged release ended up, told to its [`Staged`] so it can record or clean up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Swapped,
    Dropped,
}

/// A verified release binary waiting beside the install path.
pub struct Staged {
    pub from: Build,
    pub to: Build,
    pub path: PathBuf,
    pub warnings: Vec<String>,
    pub finish: Box<dyn FnOnce(Fate) + Send>,
}

/// Where a host gets a newer build of itself. The `hq` binary implements it over `hq-update`;
/// tests implement it with a file they wrote.
pub trait Updater: Send + Sync {
    fn check(&self) -> Result<Available, String>;
    /// Downloads and verifies the release the owner approved (`expect_version`), and stages it.
    fn prepare(&self, expect_version: &str) -> Result<Staged, String>;
}

/// How long a host waits before it looks at the other services, and between looks.
const BRING_ALONG_AFTER: Duration = Duration::from_secs(30);

/// Set by a script that starts the host again when it exits, on a machine with no service
/// manager (Ubuntu under PRoot on a phone).
pub const SUPERVISED_ENV: &str = "HQ_HOST_SUPERVISED";

/// Whether something will start this host again after it exits. A host run by hand would simply
/// end, so an update there needs a [`guard`]. `launchd_label` is the label `hq host install`
/// writes.
pub fn service_managed(env: &dyn Fn(&str) -> Option<String>, launchd_label: &str) -> bool {
    let set = |k: &str| env(k).filter(|v| !v.is_empty());
    set("XPC_SERVICE_NAME").is_some_and(|v| v == launchd_label)
        || set("INVOCATION_ID").is_some()
        || set(SUPERVISED_ENV).is_some_and(|v| v == "1")
}

/// What an update is doing right now, in this process.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Run {
    Idle,
    Working { phase: &'static str, to: String },
    Failed { error: String, to: String },
}

/// Agents that a restart would cut off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Busy {
    pub working: usize,
    pub blocked: usize,
    /// Plain commands (an install, a sign-in) that would be killed.
    pub commands: usize,
}

impl Busy {
    pub fn any(&self) -> bool {
        self.working + self.blocked + self.commands > 0
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        for (n, what) in [
            (self.working, "working"),
            (self.blocked, "waiting for an answer"),
            (self.commands, "running a command"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        parts.join(", ")
    }
}

/// Why a host cannot update itself, and what it runs from, so HQ can say what would fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Off {
    /// Plain words: "this build has no release key (it was built from source)", "updates are off
    /// in this host's config", and so on.
    pub why: String,
    /// The file this host runs from, links resolved.
    pub exe: PathBuf,
    pub service_managed: bool,
}

impl Off {
    /// The message of `update_unavailable`: the reason, where it runs from and the way out.
    pub fn message(&self) -> String {
        format!(
            "this host cannot update itself: {}. It runs from {} ({}). It can be moved to a release build once by installing one over that file and restarting or reloading the host; after that it updates from chat.",
            self.why,
            self.exe.display(),
            if self.service_managed {
                "started by its service manager"
            } else {
                "started by hand"
            }
        )
    }

    /// What `host.status` shows, so HQ knows before it asks.
    pub fn report(&self) -> Value {
        json!({
            "why": self.why,
            "exe": self.exe.display().to_string(),
            "service_managed": self.service_managed,
        })
    }
}

/// The `update_unavailable` answer: the reason when the host knows it.
pub fn unavailable(off: Option<&Off>) -> ErrorBody {
    let message = off.map_or_else(
        || "this host was started without the ability to update itself".to_string(),
        Off::message,
    );
    err("update_unavailable", message)
}

/// Everything the server needs to take part in an update.
pub struct Support {
    pub updater: Arc<dyn Updater>,
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub running: Build,
    pub service_managed: bool,
    pub confirm_window: Duration,
    /// Bring this computer's other HQ services onto the host's build once it is confirmed.
    /// Only `hq host serve` sets it.
    pub bring_others: bool,
}

/// Shared by every connection of one host.
pub struct State {
    pub support: Support,
    run: Mutex<Run>,
}

fn err(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyParams {
    /// The version the owner approved.
    to: String,
    /// The version the owner saw this host running; a mismatch means the card is out of date.
    #[serde(default)]
    from: Option<String>,
    /// Go ahead although agents are working or waiting; they stop and are resumed.
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmParams {
    to_sha: String,
}

impl State {
    pub fn new(support: Support) -> Self {
        Self {
            support,
            run: Mutex::new(Run::Idle),
        }
    }

    pub fn service_managed(&self) -> bool {
        self.support.service_managed
    }

    fn run(&self) -> std::sync::MutexGuard<'_, Run> {
        self.run.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The `update` part of `host.status`.
    pub fn status(&self) -> Value {
        let (state, to, error) = match &*self.run() {
            Run::Idle => ("idle", None, None),
            Run::Working { phase, to } => (*phase, Some(to.clone()), None),
            Run::Failed { error, to } => ("failed", Some(to.clone()), Some(error.clone())),
        };
        let mut v = summary(&self.support.dir);
        v["state"] = json!(state);
        v["to"] = json!(to);
        v["error"] = json!(error);
        v["service_managed"] = json!(self.support.service_managed);
        v["others"] = json!(crate::ops::follow::last(&self.support.dir).map(|r| r.services));
        v
    }

    /// Once this build is past its probation and no plain command is running (a restarted bridge
    /// would lose its answer), moves the computer's other HQ services onto it.
    pub(crate) fn bring_along(self: &Arc<Self>, host: &Arc<crate::host::Host>) {
        if !self.support.bring_others {
            return;
        }
        let (state, host) = (Arc::clone(self), Arc::clone(host));
        let _ = std::thread::Builder::new()
            .name("host-update-others".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(BRING_ALONG_AFTER);
                    let waiting = Journal::load(&state.support.dir).pending.is_some();
                    if !waiting && crate::server::busy_of(&host).commands == 0 {
                        break;
                    }
                }
                let support = &state.support;
                let host = crate::ops::follow::Host {
                    exe: &support.exe,
                    version: &support.running.version,
                    sha: &support.running.git_sha,
                };
                crate::ops::follow_host(&host, &support.dir);
            });
    }

    pub fn check(&self, busy: Busy) -> Result<Value, ErrorBody> {
        let found = self
            .support
            .updater
            .check()
            .map_err(|e| err("update_check_failed", e))?;
        let reason = self.blocker(&found);
        Ok(json!({
            "current": found.current,
            "latest": found.latest,
            "update_available": found.update_available,
            "platform_published": found.platform_published,
            "blocked": found.blocked,
            "channel": found.channel,
            "note": found.note,
            "service_managed": self.support.service_managed,
            "busy": busy,
            "can_update": found.update_available && reason.is_none(),
            "cannot_because": reason,
        }))
    }

    /// Why an update that exists cannot be applied by this host, or `None`.
    fn blocker(&self, found: &Available) -> Option<String> {
        if !found.platform_published && found.update_available {
            return Some(format!(
                "the {} release has no build for this machine yet",
                found
                    .latest
                    .as_ref()
                    .map_or("newest", |l| l.version.as_str())
            ));
        }
        if found.blocked {
            return Some(
                "the newest release failed on this machine before and is skipped for a day".into(),
            );
        }
        let journal = Journal::load(&self.support.dir);
        journal
            .pending
            .map(|p| format!("an update to {} is waiting to be confirmed", p.to.version))
    }

    /// Starts the update in the background and answers at once: the download and the restart
    /// outlast any call. HQ follows it through `host.status`.
    pub fn apply(
        self: &Arc<Self>,
        params: &Value,
        busy: impl Fn() -> Busy + Send + 'static,
        restart: impl FnOnce() + Send + 'static,
    ) -> Result<Value, ErrorBody> {
        let p: ApplyParams = serde_json::from_value(params.clone())
            .map_err(|e| err("invalid_params", e.to_string()))?;
        if let Some(from) = &p.from
            && *from != self.support.running.version
        {
            return Err(err(
                "version_mismatch",
                format!(
                    "this host runs {}, not {from}: look again before updating",
                    self.support.running.version
                ),
            ));
        }
        if let Some(pending) = Journal::load(&self.support.dir).pending {
            return Err(err(
                "update_pending",
                format!(
                    "an update to {} is waiting to be confirmed",
                    pending.to.version
                ),
            ));
        }
        let held = busy();
        if held.any() && !p.force {
            return Err(err(
                "agents_busy",
                format!(
                    "{} would be cut off by the restart. Wait for them, or say to go ahead anyway.",
                    held.describe()
                ),
            ));
        }
        {
            let mut run = self.run();
            if let Run::Working { phase, to } = &*run {
                return Err(err(
                    "update_running",
                    format!("an update to {to} is already {phase}"),
                ));
            }
            *run = Run::Working {
                phase: "preparing",
                to: p.to.clone(),
            };
        }
        let state = Arc::clone(self);
        let to = p.to.clone();
        std::thread::Builder::new()
            .name("host-update".into())
            .spawn(move || state.work(&p, busy, restart))
            .map_err(|e| {
                *self.run() = Run::Idle;
                err("internal", e.to_string())
            })?;
        Ok(json!({ "started": true, "to": to, "state": "preparing" }))
    }

    fn set(&self, phase: &'static str, to: &str) {
        *self.run() = Run::Working {
            phase,
            to: to.to_string(),
        };
    }

    fn fail(&self, to: &str, error: String) {
        eprintln!("hq host update failed: {error}");
        *self.run() = Run::Failed {
            error,
            to: to.to_string(),
        };
    }

    fn work(&self, p: &ApplyParams, busy: impl Fn() -> Busy, restart: impl FnOnce()) {
        let staged = match self.support.updater.prepare(&p.to) {
            Ok(s) => s,
            Err(e) => return self.fail(&p.to, e),
        };
        // The download took a while: helpers may have started in the meantime.
        let held = busy();
        if held.any() && !p.force {
            (staged.finish)(Fate::Dropped);
            let _ = fs::remove_file(&staged.path);
            return self.fail(
                &p.to,
                format!(
                    "{} started while the release was downloading, so nothing was changed",
                    held.describe()
                ),
            );
        }
        // Nothing would start a host somebody ran by hand, so the new build has to be able to
        // take over from this one. Asking it also shows that it runs on this machine.
        let by_hand = !self.support.service_managed;
        if by_hand {
            let _ = fs::set_permissions(&staged.path, fs::Permissions::from_mode(0o755));
            if !crate::handoff::supports(&staged.path) {
                (staged.finish)(Fate::Dropped);
                let _ = fs::remove_file(&staged.path);
                return self.fail(
                    &p.to,
                    "the new build cannot take over from this one, and nothing else would start it, so nothing was changed".into(),
                );
            }
        }
        self.set("swapping", &p.to);
        let swapped = begin(
            &self.support.dir,
            &self.support.exe,
            &staged.path,
            staged.from.clone(),
            staged.to.clone(),
        );
        match swapped {
            Ok(()) => (staged.finish)(Fate::Swapped),
            Err(e) => {
                (staged.finish)(Fate::Dropped);
                let _ = fs::remove_file(&staged.path);
                return self.fail(&p.to, format!("could not put the new build in place: {e}"));
            }
        }
        if by_hand && let Err(e) = guard::leave(&self.support.dir, self.support.confirm_window) {
            let why = format!("nothing could be left to bring the old build back: {e}");
            if let Err(undo) = roll_back(&self.support.dir, &why) {
                return self.fail(&p.to, format!("{why}; and putting it back failed: {undo}"));
            }
            return self.fail(&p.to, why);
        }
        self.set("restarting", &p.to);
        // Long enough for a status call in flight to be answered.
        std::thread::sleep(Duration::from_millis(700));
        restart();
    }

    pub fn confirm(&self, params: &Value) -> Result<Value, ErrorBody> {
        let p: ConfirmParams = serde_json::from_value(params.clone())
            .map_err(|e| err("invalid_params", e.to_string()))?;
        let done = confirm(&self.support.dir, &self.support.running, &p.to_sha)
            .map_err(|e| err("nothing_to_confirm", e))?;
        *self.run() = Run::Idle;
        Ok(json!({ "finished": done }))
    }

    /// The window a new build is given to be confirmed.
    pub fn watch(self: &Arc<Self>, restart: impl FnOnce() + Send + 'static) {
        let state = Arc::clone(self);
        let window = self.support.confirm_window;
        let _ = std::thread::Builder::new()
            .name("host-update-watch".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + window;
                while std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(500));
                    if Journal::load(&state.support.dir).pending.is_none() {
                        return;
                    }
                }
                let why = format!(
                    "HQ did not confirm the new build within {} seconds",
                    window.as_secs()
                );
                match roll_back(&state.support.dir, &why) {
                    Ok(_) => restart(),
                    Err(e) => eprintln!("hq host could not put the old build back: {e}"),
                }
            });
    }
}

#[cfg(test)]
mod tests;
