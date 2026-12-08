//! The app's own updates: one Update control that installs the new app and the new `hq`, then
//! brings the window back with everything still running (docs/DESKTOP.md, "Updates").
//!
//! A little after start and then every hour the app reads the signed `desktop-channel.json` from
//! the project's `channel-main` release. When it names a newer build, both downloads are fetched,
//! checked against the signed hashes, unpacked and staged in the background; only then does the
//! window offer Update. The tap installs `hq` over the copies this Mac runs, restarts their launchd
//! jobs, swaps the bundle and reopens the app. The terminal host is never restarted by an update:
//! its shells keep running on the old build, and it moves to the new one by itself once it has no
//! terminal open ([`refresh_idle_host`]).
//!
//! Nothing leaves the Mac but these GETs. A build from source is offered the release (that is how
//! it gets onto this path); a build run from outside an Applications folder never updates itself.

pub mod channel;
pub mod fetch;
pub mod files;
pub mod versions;

use channel::{Build, Description};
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
}

pub struct Updater {
    opts: Options,
    fetch: Arc<dyn Fetch>,
    run: Arc<dyn Runner>,
    state: Mutex<State>,
    kick: tokio::sync::Notify,
}

impl Updater {
    /// Reads the note a previous update left (and clears its leftovers).
    pub fn new(opts: Options, fetch: Arc<dyn Fetch>, run: Arc<dyn Runner>) -> Self {
        let updated = files::after_start(&opts.desktop_dir, opts.bundle.as_deref());
        let phase = if opts.turned_off {
            Phase::Off {
                reason: format!("{OFF_ENV} is set"),
            }
        } else if opts.bundle.is_none() {
            Phase::Off {
                reason: "this copy of the app is not in an Applications folder".into(),
            }
        } else if let Some(r) = opts.bundle.as_deref().and_then(files::staged) {
            Phase::Ready { version: r.version }
        } else {
            Phase::Idle
        };
        Self {
            opts,
            fetch,
            run,
            state: Mutex::new(State {
                phase,
                error: None,
                checked_at: None,
                updated,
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
        }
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

    fn phase(&self) -> Phase {
        self.state.lock().unwrap().phase.clone()
    }

    fn channel_url(&self, file: &str) -> String {
        format!(
            "{}/{}/releases/download/channel-main/{file}",
            self.opts.base_url.trim_end_matches('/'),
            self.opts.repo
        )
    }

    fn seen_path(&self) -> PathBuf {
        self.opts.desktop_dir.join("update-seen.json")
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
        if matches!(
            self.phase(),
            Phase::Off { .. } | Phase::Installing { .. } | Phase::Downloading { .. }
        ) {
            return Ok(false);
        }
        let before = self.phase();
        self.set_phase(Phase::Checking);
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
        let max = channel::MAX_DESCRIPTION_BYTES as u64;
        let body = self
            .fetch
            .bytes(&self.channel_url("desktop-channel.json"), max)
            .await?;
        let sig = self
            .fetch
            .bytes(&self.channel_url("desktop-channel.json.minisig"), 4096)
            .await?;
        let d = channel::verify(&self.opts.key, &body, &sig, self.seen_seq())
            .map_err(|e| e.to_string())?;
        self.remember_seq(d.seq);
        if !channel::is_newer(&d, &self.opts.build) {
            return Ok(None);
        }
        if files::staged(bundle).is_some_and(|r| r.version == d.version && r.seq == d.seq) {
            return Ok(Some(d.version));
        }
        self.set_phase(Phase::Downloading {
            version: d.version.clone(),
        });
        self.stage(bundle, &d).await?;
        Ok(Some(d.version))
    }

    async fn stage(&self, bundle: &Path, d: &Description) -> Result<(), String> {
        let work = self.opts.desktop_dir.join("update");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
        let hq_tar = work.join(&d.hq.name);
        self.fetch
            .to_file(&d.hq.url, &hq_tar, d.hq.size.min(MAX_TARBALL))
            .await?;
        files::check_hash(&hq_tar, &d.hq.sha256, "hq")?;
        let hq = files::stage_hq(self.run.as_ref(), &hq_tar, &work, d)?;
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
        files::stage_app(self.run.as_ref(), &app_tar, bundle, &receipt)?;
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
        let receipt = files::staged(&bundle).ok_or("no update is ready")?;
        self.set_phase(Phase::Installing {
            version: receipt.version.clone(),
        });
        let targets = files::hq_targets(&self.opts.home, configured);
        let (installed, failed) = files::install_hq(self.run.as_ref(), &receipt.hq, &targets);
        let restarted = files::restart_services(self.run.as_ref(), uid, &installed);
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
        if !force
            && let Some(count) = helpers_working(helper_host)
            && count > 0
        {
            return Ok(Tapped::HelpersWorking { count });
        }
        let applied = self.apply(configured, current_uid())?;
        Ok(Tapped::Reopening {
            version: applied.version,
            failed: applied.failed,
        })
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

    /// Ends the terminal host now, for the tap that says so after telling the owner how many
    /// terminals that ends. The next terminal starts the host on the installed build, and the
    /// window brings back the spaces and tabs. Returns how many terminals were open.
    pub fn restart_terminal_host(&self) -> Result<u64, String> {
        let dir = self
            .opts
            .idle_host_dir
            .as_deref()
            .ok_or("this app has no terminal host")?;
        let s = host_status(dir).ok_or("the terminal host is not running")?;
        let pid = s["pid"]
            .as_u64()
            .and_then(|p| i32::try_from(p).ok())
            .ok_or("the terminal host did not say which process it is")?;
        if !stop_pid(pid) {
            return Err("could not ask the terminal host to end".into());
        }
        Ok(s["agents"].as_u64().unwrap_or(0))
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
        if matches!(self.phase(), Phase::Off { .. }) {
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

/// Moves an idle terminal host onto the installed build: when the host at `dir` says its program
/// file was replaced and it holds no terminal, it is asked to end, and the next terminal starts the
/// new one. A host with any terminal open is left alone, so an update never ends a shell. Returns
/// whether it was asked to end.
pub fn refresh_idle_host(dir: &Path) -> bool {
    let Ok(mut c) = hq_host::Client::connect(dir) else {
        return false;
    };
    let Ok(s) = c.call("host.status", serde_json::json!({})) else {
        return false;
    };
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
