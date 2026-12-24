//! The app's own updates: one Update control that installs the new app and the new `hq`, then
//! brings the window back with everything still running (docs/DESKTOP.md, "Updates").
//!
//! A little after start and then every hour the app reads its signed desktop channel from
//! the project's `channel-main` release. When it names a newer build, both downloads are fetched,
//! checked against the signed hashes, unpacked and staged in the background; only then does the
//! window offer Update. The tap installs `hq` over the copies this Mac runs, restarts their launchd
//! jobs, swaps the bundle and reopens the app. The terminal host is never restarted by an update:
//! its shells keep running on the old build, and it moves to the new one by itself once it has no
//! terminal open ([`refresh_idle_host`]).
//!
//! Nothing leaves the Mac but these GETs. A build from source is offered the release (that is how
//! it gets onto this path); a build run from outside an Applications folder never updates itself.

mod arch;
pub mod channel;
pub mod fetch;
pub mod files;
pub mod versions;

use channel::{Arch, Build, Description};
use fetch::Fetch;
use files::{Installed, Receipt, Runner, Updated};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The first check, a little after the window opens.
pub const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How often a host that is on an older build and holds no terminal is looked for.
pub const HOSTS_EVERY: Duration = Duration::from_secs(60);
/// Between checks.
pub const EVERY: Duration = Duration::from_secs(60 * 60);
/// After a failed check or download (offline, a damaged file).
pub const RETRY: Duration = Duration::from_secs(30 * 60);
/// Turns updates off for this app, for a build someone is testing by hand.
pub const OFF_ENV: &str = "HQ_DESKTOP_NO_UPDATE";
/// The largest tarball accepted, whatever the description says.
const MAX_TARBALL: u64 = 512 * 1024 * 1024;

/// Where the app is and where it reads releases from.
#[derive(Debug, Clone)]
pub struct Options {
    /// `https://github.com` in production.
    pub base_url: String,
    /// `<owner>/<repo>` that publishes releases.
    pub repo: String,
    /// The live bundle, when the app runs from an Applications folder.
    pub bundle: Option<PathBuf>,
    /// `~/.hq/desktop`.
    pub desktop_dir: PathBuf,
    pub home: PathBuf,
    pub build: Build,
    /// The minisign key text descriptions must be signed with.
    pub key: String,
    /// Set when `HQ_DESKTOP_NO_UPDATE` is.
    pub turned_off: bool,
    /// The terminal host, moved onto a newly installed `hq` once it holds no terminal.
    pub idle_host_dir: Option<PathBuf>,
    /// The helper host (`hq host serve` as the launchd job), moved the same way.
    pub helper_host_dir: Option<PathBuf>,
}

impl Options {
    /// The app as it runs: the bundle from its own program's path, the build from what the
    /// Release workflow set when it was compiled (`version`, `git_sha`), the compiled-in key.
    pub fn for_app(
        home: PathBuf,
        exe: Option<PathBuf>,
        repo: String,
        version: Option<&str>,
        git_sha: Option<&str>,
    ) -> Self {
        let desktop_dir = home.join(".hq").join("desktop");
        Self {
            base_url: "https://github.com".into(),
            repo,
            bundle: exe
                .and_then(|e| std::fs::canonicalize(e).ok())
                .and_then(|e| files::installed_bundle(&e)),
            idle_host_dir: Some(crate::terminals::own_host::host_dir(&desktop_dir)),
            helper_host_dir: Some(hq_core::config::native_host_dir()),
            desktop_dir,
            home,
            build: Build::new(version, git_sha),
            key: channel::RELEASE_KEY.into(),
            turned_off: std::env::var_os(OFF_ENV).is_some_and(|v| !v.is_empty() && v != "0"),
        }
    }
}

/// What a tap changed, in the words the window shows after the reopen.
fn changed_lines(home: &Path, installed: &[Installed], restarted: &[String]) -> Vec<String> {
    let mut out = vec!["App replaced".to_string()];
    for i in installed {
        let name = i
            .path
            .strip_prefix(home)
            .map(|r| format!("~/{}", r.display()))
            .unwrap_or_else(|_| i.path.display().to_string());
        out.push(format!("hq replaced at {name}"));
    }
    for r in restarted {
        out.push(format!("{r} restarted"));
    }
    out
}

/// What the window shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    /// This app never updates itself; `reason` says why, for Check for updates.
    Off {
        reason: String,
    },
    Idle,
    Checking,
    Downloading {
        version: String,
    },
    /// Staged and checked: one tap installs it.
    Ready {
        version: String,
    },
    Installing {
        version: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// This build: `main.1003` or `a build from source`.
    pub build: String,
    #[serde(flatten)]
    pub phase: Phase,
    /// Why the last check or download failed, until the next one works.
    pub error: Option<String>,
    /// Seconds since the epoch of the last check that worked.
    pub checked_at: Option<i64>,
    /// Set on the first start after an update, until the window has shown it.
    pub updated: Option<Updated>,
    /// The owner chose to install once no desk or helper is working.
    pub when_idle: bool,
}

/// What a tap did, for the line the window shows before it reopens.
#[derive(Debug, Clone, Serialize)]
pub struct Applied {
    pub version: String,
    pub installed: Vec<Installed>,
    pub restarted: Vec<String>,
    pub failed: Vec<String>,
}

/// What a tap on Update got back.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Tapped {
    /// Helpers are working and a tap would restart them: ask once more first.
    HelpersWorking { count: u64 },
    /// Helpers are working and the owner chose to wait: it installs once none is.
    Waiting { count: u64 },
    /// Installed; the caller reopens the app and quits.
    Reopening {
        version: String,
        failed: Vec<String>,
    },
}

struct State {
    phase: Phase,
    error: Option<String>,
    checked_at: Option<i64>,
    updated: Option<Updated>,
    when_idle: bool,
}

pub struct Updater {
    opts: Options,
    arch: Arch,
    fetch: Arc<dyn Fetch>,
    run: Arc<dyn Runner>,
    state: Mutex<State>,
    kick: tokio::sync::Notify,
}

impl Updater {
    /// Reads the note a previous update left (and clears its leftovers).
    pub fn new(opts: Options, fetch: Arc<dyn Fetch>, run: Arc<dyn Runner>) -> Self {
        Self::with_arch(opts, fetch, run, Arch::current())
    }

    fn with_arch(opts: Options, fetch: Arc<dyn Fetch>, run: Arc<dyn Runner>, arch: Arch) -> Self {
        let updated = files::after_start(&opts.desktop_dir, opts.bundle.as_deref());
        let phase = if opts.turned_off {
            Phase::Off {
                reason: format!("{OFF_ENV} is set"),
            }
        } else if opts.bundle.is_none() {
            Phase::Off {
                reason: "this copy of the app is not in an Applications folder".into(),
            }
        } else if let Some(r) = opts.bundle.as_deref().and_then(|bundle| {
            files::staged(bundle).filter(|r| files::check_staged(bundle, r, arch).is_ok())
        }) {
            Phase::Ready { version: r.version }
        } else {
            Phase::Idle
        };
        Self {
            opts,
            arch,
            fetch,
            run,
            state: Mutex::new(State {
                phase,
                error: None,
                checked_at: None,
                updated,
                when_idle: false,
            }),
            kick: tokio::sync::Notify::new(),
        }
    }

    pub fn status(&self) -> Status {
        let s = self.state.lock().unwrap();
        Status {
            build: self.opts.build.label(),
            phase: s.phase.clone(),
            error: s.error.clone(),
            checked_at: s.checked_at,
            updated: s.updated.clone(),
            when_idle: s.when_idle,
        }
    }

    /// Turns "install when idle" on or off. Off is also what a finished install leaves.
    pub fn set_when_idle(&self, on: bool) {
        self.state.lock().unwrap().when_idle = on;
    }

    /// The live bundle this app replaces, when it updates itself at all.
    pub fn bundle(&self) -> Option<&Path> {
        self.opts.bundle.as_deref()
    }

    /// The window has shown "Updated to ...".
    pub fn seen_updated(&self) {
        self.state.lock().unwrap().updated = None;
    }

    /// Check for updates now (the menu item), instead of at the next hour.
    pub fn check_now(&self) {
        self.kick.notify_one();
    }

    fn set_phase(&self, phase: Phase) {
        self.state.lock().unwrap().phase = phase;
    }

    fn channel_url(&self, file: &str) -> String {
        format!(
            "{}/{}/releases/download/channel-main/{file}",
            self.opts.base_url.trim_end_matches('/'),
            self.opts.repo
        )
    }

    fn seen_path(&self) -> PathBuf {
        self.opts.desktop_dir.join(match self.arch {
            Arch::Aarch64 => "update-seen.json",
            Arch::X86_64 => "update-seen-x86_64.json",
        })
    }

    fn seen_seq(&self) -> u64 {
        std::fs::read(self.seen_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v["seq"].as_u64())
            .unwrap_or(0)
    }

    fn remember_seq(&self, seq: u64) {
        let _ = std::fs::write(
            self.seen_path(),
            serde_json::json!({ "seq": seq }).to_string(),
        );
    }

    /// One check: read and verify the description, and stage the update it names when it is
    /// newer than this build and not staged yet. Ok(true) when an update is ready to install.
    pub async fn check(&self) -> Result<bool, String> {
        let Some(bundle) = self.opts.bundle.clone() else {
            return Ok(false);
        };
        let before = {
            let mut s = self.state.lock().unwrap();
            if matches!(
                s.phase,
                Phase::Off { .. }
                    | Phase::Installing { .. }
                    | Phase::Downloading { .. }
                    | Phase::Checking
            ) {
                return Ok(false);
            }
            std::mem::replace(&mut s.phase, Phase::Checking)
        };
        let result = self.check_inner(&bundle).await;
        let mut s = self.state.lock().unwrap();
        match &result {
            Ok(Some(version)) => {
                s.phase = Phase::Ready {
                    version: version.clone(),
                };
                s.error = None;
                s.checked_at = Some(chrono::Utc::now().timestamp());
            }
            Ok(None) => {
                s.phase = Phase::Idle;
                s.error = None;
                s.checked_at = Some(chrono::Utc::now().timestamp());
            }
            Err(e) => {
                // A failed look never takes away an update already staged.
                s.phase = match before {
                    Phase::Ready { .. } => before,
                    _ => Phase::Idle,
                };
                s.error = Some(e.clone());
            }
        }
        result.map(|v| v.is_some())
    }

    async fn check_inner(&self, bundle: &Path) -> Result<Option<String>, String> {
        let root = self.opts.desktop_dir.join("update");
        let previous =
            files::staged(bundle).filter(|r| files::check_staged(bundle, r, self.arch).is_ok());
        files::prune_update_dirs(&root, previous.as_ref().and_then(|r| r.hq.parent()));
        let max = channel::MAX_DESCRIPTION_BYTES as u64;
        let name = self.arch.channel();
        let body = self.fetch.bytes(&self.channel_url(name), max).await?;
        let sig = self
            .fetch
            .bytes(&self.channel_url(&format!("{name}.minisig")), 4096)
            .await?;
        let d = channel::verify(&self.opts.key, &body, &sig, self.seen_seq(), self.arch)
            .map_err(|e| e.to_string())?;
        self.remember_seq(d.seq);
        if !channel::is_newer(&d, &self.opts.build) {
            return Ok(None);
        }
        if previous
            .as_ref()
            .is_some_and(|r| r.version == d.version && r.seq == d.seq)
        {
            return Ok(Some(d.version));
        }
        self.set_phase(Phase::Downloading {
            version: d.version.clone(),
        });
        let number = d
            .number()
            .ok_or("the update is missing its release number")?;
        let work = root.join(format!("{number}-{}", d.seq));
        let result = self.stage(bundle, &d, &work).await;
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&work);
        } else if let Some(previous_dir) = previous.as_ref().and_then(|r| r.hq.parent())
            && previous_dir != work
            && previous_dir.parent() == Some(root.as_path())
        {
            let _ = std::fs::remove_dir_all(previous_dir);
        }
        result?;
        Ok(Some(d.version))
    }

    async fn stage(&self, bundle: &Path, d: &Description, work: &Path) -> Result<(), String> {
        std::fs::create_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;
        let hq_tar = work.join(&d.hq.name);
        self.fetch
            .to_file(&d.hq.url, &hq_tar, d.hq.size.min(MAX_TARBALL))
            .await?;
        files::check_hash(&hq_tar, &d.hq.sha256, "hq")?;
        let hq = files::stage_hq(self.run.as_ref(), &hq_tar, work, d, self.arch)?;
        let _ = std::fs::remove_file(&hq_tar);
        let app_tar = work.join(&d.app.name);
        self.fetch
            .to_file(&d.app.url, &app_tar, d.app.size.min(MAX_TARBALL))
            .await?;
        files::check_hash(&app_tar, &d.app.sha256, "app")?;
        let receipt = Receipt {
            version: d.version.clone(),
            seq: d.seq,
            git_sha: d.git_sha.clone(),
            hq,
        };
        files::stage_app(self.run.as_ref(), &app_tar, bundle, &receipt, self.arch)?;
        let _ = std::fs::remove_file(&app_tar);
        Ok(())
    }

    /// The tap. Installs the staged `hq` over this Mac's copies (plus `configured`, the program
    /// the app runs, when it is a file of yours), restarts their launchd jobs, swaps the bundle
    /// and leaves a note for the next start. The caller then reopens the app ([`files::relaunch`])
    /// and quits. Blocking: run it off the async runtime.
    pub fn apply(&self, configured: Option<&Path>, uid: u32) -> Result<Applied, String> {
        let bundle = self
            .opts
            .bundle
            .clone()
            .ok_or("this app does not update itself")?;
        let receipt = self.begin_apply(&bundle)?;
        let targets = files::hq_targets(&self.opts.home, configured);
        let (installed, failed) = files::install_hq(self.run.as_ref(), &receipt.hq, &targets);
        // The helper host reloads where it can, so its helpers keep running; restarting its
        // service would stop them.
        let reloaded = installed
            .iter()
            .any(|i| i.label.as_deref() == Some(files::HOST_LABEL))
            && self
                .opts
                .helper_host_dir
                .as_deref()
                .is_some_and(|dir| reload_host(dir).is_some());
        let to_restart: Vec<_> = installed
            .iter()
            .filter(|i| !(reloaded && i.label.as_deref() == Some(files::HOST_LABEL)))
            .cloned()
            .collect();
        let mut restarted = files::restart_services(self.run.as_ref(), uid, &to_restart);
        if reloaded {
            restarted.push(files::HOST_LABEL.to_string());
        }
        if let Err(e) = files::swap(&bundle) {
            let mut s = self.state.lock().unwrap();
            s.phase = Phase::Ready {
                version: receipt.version.clone(),
            };
            s.error = Some(e.clone());
            return Err(e);
        }
        let to = channel::release_number(&receipt.version)
            .map(|n| format!("main.{n}"))
            .unwrap_or(receipt.version.clone());
        files::write_marker(
            &self.opts.desktop_dir,
            &Updated {
                from: self.opts.build.label(),
                to,
                changed: changed_lines(&self.opts.home, &installed, &restarted),
                failed: failed.clone(),
            },
        );
        Ok(Applied {
            version: receipt.version,
            installed,
            restarted,
            failed,
        })
    }

    fn begin_apply(&self, bundle: &Path) -> Result<Receipt, String> {
        let mut s = self.state.lock().unwrap();
        if matches!(
            s.phase,
            Phase::Checking | Phase::Downloading { .. } | Phase::Installing { .. }
        ) {
            return Err("an update operation is already in progress".into());
        }
        let receipt = files::staged(bundle).ok_or("no update is ready")?;
        if let Err(e) = files::check_staged(bundle, &receipt, self.arch) {
            s.phase = Phase::Idle;
            s.error = Some(e.clone());
            return Err(e);
        }
        s.phase = Phase::Installing {
            version: receipt.version.clone(),
        };
        Ok(receipt)
    }

    /// The tap, as the window makes it: when helpers in the host at `helper_host` are working and
    /// this is not the second tap (`force`), says how many instead of going ahead; otherwise
    /// [`Updater::apply`]. Blocking.
    #[cfg(unix)]
    pub fn tap(
        &self,
        configured: Option<&Path>,
        helper_host: &Path,
        force: bool,
    ) -> Result<Tapped, String> {
        // Both hosts move: the helper host's helpers and the terminal host's agents resume after,
        // but a turn in the middle is cut short, so the owner is asked once when any is working.
        let working: u64 = [Some(helper_host), self.opts.idle_host_dir.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(helpers_working)
            .sum();
        if !force && working > 0 {
            return Ok(Tapped::HelpersWorking { count: working });
        }
        self.set_when_idle(false);
        let applied = self.apply(configured, current_uid())?;
        Ok(Tapped::Reopening {
            version: applied.version,
            failed: applied.failed,
        })
    }

    /// "Install when they finish": installs now when nothing is working, else waits and says how
    /// many are working. Blocking.
    #[cfg(unix)]
    pub fn tap_when_idle(
        &self,
        configured: Option<&Path>,
        helper_host: &Path,
    ) -> Result<Tapped, String> {
        match self.tap(configured, helper_host, false)? {
            Tapped::HelpersWorking { count } => {
                self.set_when_idle(true);
                Ok(Tapped::Waiting { count })
            }
            done => Ok(done),
        }
    }

    /// Whether a waiting install can go ahead now: the owner asked for it, an update is staged,
    /// and nothing in either host is working.
    pub fn due_when_idle(&self, helper_host: &Path) -> bool {
        let s = self.state.lock().unwrap();
        if !s.when_idle || !matches!(s.phase, Phase::Ready { .. }) {
            return false;
        }
        drop(s);
        due(&[Some(helper_host), self.opts.idle_host_dir.as_deref()])
    }

    /// Moves each idle host that runs an older `hq` onto the installed one.
    async fn refresh_hosts(&self) {
        let dirs: Vec<PathBuf> = [&self.opts.idle_host_dir, &self.opts.helper_host_dir]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        if dirs.is_empty() {
            return;
        }
        let _ = tokio::task::spawn_blocking(move || {
            for d in dirs {
                refresh_idle_host(&d);
            }
        })
        .await;
    }

    /// The build this app is, for comparing the hosts against.
    pub fn build(&self) -> &Build {
        &self.opts.build
    }

    /// Adds what the terminal host's move did to the note shown after an update: what came back,
    /// and what could not.
    pub fn add_notes(&self, changed: Vec<String>, failed: Vec<String>) {
        let mut s = self.state.lock().unwrap();
        if let Some(u) = s.updated.as_mut() {
            u.changed.extend(changed);
            u.failed.extend(failed);
        }
    }

    /// Which build each piece on this Mac is on, for the window's "Versions" list.
    pub fn versions(&self, configured: Option<&Path>) -> versions::Versions {
        let hosts = [
            ("Terminal host", &self.opts.idle_host_dir),
            ("Helper host", &self.opts.helper_host_dir),
        ]
        .into_iter()
        .filter_map(|(n, d)| Some((n, d.as_ref()?)))
        .map(|(n, d)| (n, host_status(d)))
        .collect();
        versions::collect(&versions::Probe {
            run: self.run.as_ref(),
            home: &self.opts.home,
            configured,
            build: &self.opts.build,
            hosts,
            now: chrono::Utc::now().timestamp(),
        })
    }

    /// Checks a little after start, then every hour (sooner after a failure, or when asked).
    pub async fn run_forever(self: Arc<Self>) {
        if matches!(self.state.lock().unwrap().phase, Phase::Off { .. }) {
            return;
        }
        // A host that was busy at the update moves onto the new build soon after its last terminal
        // closes, not at the next hourly check.
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(HOSTS_EVERY).await;
                this.refresh_hosts().await;
            }
        });
        let mut wait = FIRST_CHECK;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = self.kick.notified() => {}
            }
            self.refresh_hosts().await;
            wait = match self.check().await {
                Ok(_) => EVERY,
                Err(e) => {
                    tracing::warn!("desktop update check: {e}");
                    RETRY
                }
            };
        }
    }
}

/// Nothing is working in any host that answers. A host that does not answer has nothing to cut short.
fn due(hosts: &[Option<&Path>]) -> bool {
    hosts
        .iter()
        .flatten()
        .filter_map(|d| helpers_working(d))
        .sum::<u64>()
        == 0
}

/// What the host at `dir` says about itself, when it answers.
pub fn host_status(dir: &Path) -> Option<serde_json::Value> {
    hq_host::Client::connect(dir)
        .ok()?
        .call("host.status", serde_json::json!({}))
        .ok()
}

/// Helpers working in the host at `dir` right now, which a tap restarts. None when the host does
/// not answer (nothing to stop).
pub fn helpers_working(dir: &Path) -> Option<u64> {
    let mut c = hq_host::Client::connect(dir).ok()?;
    let s = c.call("host.status", serde_json::json!({})).ok()?;
    s["agents_working"].as_u64()
}

/// How long a host gets to come back as the new build.
const RELOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
const RELOAD_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Asks the host at `dir` to become the build now on disk with its terminals still running, and
/// waits for it to answer again. Returns how many terminals it kept. None when it did not take the
/// request (not running, or a build that cannot do this): nothing has changed then.
pub fn reload_host(dir: &Path) -> Option<usize> {
    let mut c = hq_host::Client::connect(dir).ok()?;
    let answer = c.call("host.reload", serde_json::json!({})).ok()?;
    drop(c);
    let kept = answer["kept"].as_array().map_or(0, Vec::len);
    let deadline = std::time::Instant::now() + RELOAD_WAIT;
    while std::time::Instant::now() < deadline {
        std::thread::sleep(RELOAD_POLL);
        if host_status(dir).is_some_and(|s| s["binary_stale"].as_bool() == Some(false)) {
            break;
        }
    }
    Some(kept)
}

/// Moves a host onto the installed build when its program file was replaced. One that can reload
/// does so with whatever is open still running. An older one is asked to end only when it holds no
/// terminal, and the next terminal starts the new one, so an update never ends a shell. Returns
/// whether it moved or was asked to end.
pub fn refresh_idle_host(dir: &Path) -> bool {
    let Ok(mut c) = hq_host::Client::connect(dir) else {
        return false;
    };
    let Ok(s) = c.call("host.status", serde_json::json!({})) else {
        return false;
    };
    if s["binary_stale"].as_bool() == Some(true)
        && s["reload"].as_bool() == Some(true)
        && reload_host(dir).is_some()
    {
        return true;
    }
    if !idle_and_stale(&s) {
        return false;
    }
    let Some(pid) = s["pid"].as_u64().and_then(|p| i32::try_from(p).ok()) else {
        return false;
    };
    stop_pid(pid)
}

/// This user's id, for the launchd domain the `hq` jobs run in.
#[cfg(unix)]
pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

fn idle_and_stale(status: &serde_json::Value) -> bool {
    status["binary_stale"].as_bool() == Some(true) && status["agents"].as_u64() == Some(0)
}

#[cfg(unix)]
fn stop_pid(pid: i32) -> bool {
    if pid <= 1 {
        return false;
    }
    // SAFETY: kill with a positive pid and SIGTERM has no memory effects.
    unsafe { libc::kill(pid, libc::SIGTERM) == 0 }
}

#[cfg(not(unix))]
fn stop_pid(_: i32) -> bool {
    false
}

#[cfg(test)]
mod tests;
