//! `hq host update`, and the updater a serving host hands to `hq-host` so HQ on another machine
//! can ask it to update itself. The host pulls a release the same way `hq update` does (signed
//! channel pointer, signed manifest, SHA-256, strict unpack, staged `--version`), then
//! `hq-host` swaps the file and exits for its service manager to start the new build.
//! Design, limits and the checks: "Updating a host from chat" in `docs/AGENT_HOST.md`.

use anyhow::{Context, Result, bail};
use hq_core::config::HostUpdateConfig;
use hq_host::update::{Available, Build, Fate, Staged, Updater};
use hq_update::config::{UpdateConfig, is_loopback_url};
use hq_update::engine::{Engine, Prepared};
use hq_update::error::UpdateError;
use hq_update::ports::{Health, HealthInfo, Restarter};
use hq_update::real::{RealHost, ReqwestHttp};
use hq_update::state::{Installed, Layout};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::host_install::LAUNCHD_LABEL;
/// Where the updater keeps its pointer high-water mark and lock, inside the host's own directory.
const STATE_DIR: &str = "update-state";

/// The public release key compiled into this build. A build without one (a source build) cannot
/// check a release, so it does not offer to update.
const EMBEDDED_PUBKEY: Option<&str> = option_env!("HQ_UPDATE_PUBKEY");

/// A restarter and a health probe the engine never calls here: `hq-host` swaps the file and exits
/// itself, and the owner's HQ confirms the new build.
struct Unused;

#[async_trait::async_trait]
impl Restarter for Unused {
    async fn restart(&self) -> hq_update::Result<()> {
        Err(UpdateError::Other(anyhow::anyhow!("not used by a host")))
    }
    async fn stop(&self) -> hq_update::Result<()> {
        Err(UpdateError::Other(anyhow::anyhow!("not used by a host")))
    }
}

#[async_trait::async_trait]
impl Health for Unused {
    async fn probe(&self) -> Option<HealthInfo> {
        None
    }
}

struct Inner {
    cfg: UpdateConfig,
    key_text: String,
    current: Installed,
    http: ReqwestHttp,
    host: RealHost,
}

impl Inner {
    fn engine(&self) -> Result<Engine<'_>, String> {
        let key = hq_update::verify::parse_public_key(&self.key_text).map_err(|e| e.to_string())?;
        let updater_version =
            hq_update::manifest::parse_version("running version", &self.current.version)
                .map_err(|e| e.to_string())?;
        Ok(Engine {
            cfg: &self.cfg,
            key,
            updater_version,
            current: self.current.clone(),
            layout: Layout::from_config(&self.cfg),
            http: &self.http,
            restarter: &Unused,
            health: &Unused,
            host: &self.host,
            platform: hq_update::manifest::host_platform(),
        })
    }
}

/// The updater a host serves with: `hq-update`'s checks, run on a thread of the host.
pub(crate) struct ReleaseUpdater {
    inner: Arc<Inner>,
    runtime: tokio::runtime::Handle,
}

fn build_of(i: &Installed) -> Build {
    Build {
        version: i.version.clone(),
        git_sha: i.git_sha.clone(),
    }
}

/// The updater for the host in `dir`, or why this build or machine cannot have one.
pub(crate) fn updater(
    dir: &Path,
    exe: &Path,
    cfg: &HostUpdateConfig,
    runtime: tokio::runtime::Handle,
) -> Result<ReleaseUpdater, String> {
    let key_text = EMBEDDED_PUBKEY
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or("this build has no release key (it was not built by the release pipeline)")?
        .to_string();
    if hq_update::config::running_as_root() {
        return Err("a host running as root does not update itself".into());
    }
    let state_dir = dir.join(STATE_DIR);
    let update_cfg = UpdateConfig {
        repo: cfg.repo().to_string(),
        channel: cfg.channel.clone(),
        bin_path: exe.to_path_buf(),
        // Not used: the host swaps one file and has no web tree or database of its own.
        web_dist: state_dir.join("unused-web"),
        snapshots_dir: state_dir.join("unused-snapshots"),
        state_dir,
        ..UpdateConfig::default()
    };
    update_cfg.validate().map_err(|e| e.to_string())?;
    let http =
        ReqwestHttp::new(is_loopback_url(&update_cfg.base_url)).map_err(|e| e.to_string())?;
    let host = RealHost::new(&update_cfg);
    Ok(ReleaseUpdater {
        inner: Arc::new(Inner {
            cfg: update_cfg,
            key_text,
            current: Installed {
                version: super::update::VERSION.to_string(),
                git_sha: super::update::GIT_SHA.to_string(),
            },
            http,
            host,
        }),
        runtime,
    })
}

/// A host running a source build has no `-main.N` in its version, which semver orders after
/// every release of the line: the channel head then looks like a downgrade. Say what to do.
fn explain(note: Option<String>, current: &str) -> Option<String> {
    match note {
        Some(n) if n.contains("older than installed") && !current.contains('-') => Some(format!(
            "this host runs a source build ({current}), which counts as newer than every release of its line. Install a release build once (install.sh) and it can follow the release channel from then on"
        )),
        other => other,
    }
}

impl Updater for ReleaseUpdater {
    fn check(&self) -> Result<Available, String> {
        let inner = self.inner.clone();
        self.runtime.block_on(async move {
            let engine = inner.engine()?;
            let report = engine.check(None).await.map_err(|e| e.to_string())?;
            let latest = report
                .available
                .clone()
                .zip(report.available_git_sha.clone());
            Ok(Available {
                current: Build {
                    version: report.current.clone(),
                    git_sha: report.current_git_sha.clone(),
                },
                latest: latest.map(|(version, git_sha)| Build { version, git_sha }),
                update_available: report.update_available,
                platform_published: report.platform_published,
                blocked: report.blocked,
                channel: report.channel.clone(),
                note: explain(report.note.clone(), &report.current),
            })
        })
    }

    fn prepare(&self, expect_version: &str) -> Result<Staged, String> {
        let inner = self.inner.clone();
        let expect = expect_version.to_string();
        let prepared: Prepared = self.runtime.block_on(async move {
            let engine = inner.engine()?;
            engine
                .prepare_binary(Some(&expect))
                .await
                .map_err(|e| e.to_string())
        })?;
        let (from, to, path) = (
            build_of(&prepared.from),
            build_of(&prepared.to),
            prepared.staged.clone(),
        );
        let warnings = prepared.warnings.clone();
        let inner = self.inner.clone();
        Ok(Staged {
            from,
            to,
            path,
            warnings,
            finish: Box::new(move |fate| {
                if let Ok(engine) = inner.engine() {
                    match fate {
                        Fate::Swapped => engine.record_swapped(&prepared),
                        Fate::Dropped => engine.discard(prepared),
                    }
                }
            }),
        })
    }
}

/// The file this host runs from, with links resolved: the swap replaces the real file.
pub(crate) fn host_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding the running hq")?;
    std::fs::canonicalize(&exe).with_context(|| format!("resolving {}", exe.display()))
}

/// `hq host update [check|rollback]`, on the machine itself.
pub fn run(dir: &Path, what: Option<&str>) -> Result<()> {
    match what.unwrap_or("check") {
        "check" => check(dir),
        "rollback" => rollback(dir),
        other => bail!("hq host update takes check or rollback, not '{other}'"),
    }
}

fn check(dir: &Path) -> Result<()> {
    let cfg = hq_core::config::HqConfig::load()
        .map(|c| c.agent_host.update)
        .unwrap_or_default();
    let exe = host_exe()?;
    let runtime =
        tokio::runtime::Handle::try_current().context("hq host update check needs the runtime")?;
    let updater = updater(dir, &exe, &cfg, runtime).map_err(anyhow::Error::msg)?;
    // A blocking call from inside the runtime's own thread would deadlock it.
    let found = std::thread::spawn(move || updater.check())
        .join()
        .map_err(|_| anyhow::anyhow!("the check panicked"))?
        .map_err(anyhow::Error::msg)?;
    println!(
        "this host: {} ({})",
        found.current.version,
        short(&found.current.git_sha)
    );
    match &found.latest {
        Some(l) => println!(
            "{} channel: {} ({})",
            found.channel,
            l.version,
            short(&l.git_sha)
        ),
        None => println!("{} channel: nothing published", found.channel),
    }
    println!(
        "{}",
        if found.update_available && found.platform_published {
            "an update is available; HQ can apply it from a chat, or run hq update on a server"
        } else if found.update_available {
            "a newer release exists but has no build for this machine yet"
        } else {
            "up to date"
        }
    );
    if let Some(note) = &found.note {
        println!("note: {note}");
    }
    Ok(())
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Puts the build kept before the last update back over the running file. The host keeps
/// running the new one until it is restarted.
fn rollback(dir: &Path) -> Result<()> {
    let exe = host_exe()?;
    hq_host::update::restore_previous(dir, &exe)
        .with_context(|| format!("restoring the previous build over {}", exe.display()))?;
    println!(
        "put the previous build back at {}. Restart the host to run it: {}",
        exe.display(),
        restart_hint()
    );
    Ok(())
}

/// The command that restarts the host's login service.
pub(super) fn restart_hint() -> String {
    if cfg!(target_os = "macos") {
        format!("launchctl kickstart -k gui/$(id -u)/{LAUNCHD_LABEL}")
    } else {
        "systemctl --user restart hq-host".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_build_is_told_to_install_a_release_once() {
        let note = Some(
            "channel head 0.9.1-main.9 is older than installed 0.9.1; downgrades need --pin"
                .to_string(),
        );
        let said = explain(note.clone(), "0.9.1").unwrap();
        assert!(said.contains("source build (0.9.1)"), "{said}");
        // A release build with a real downgrade keeps the engine's own note.
        assert_eq!(explain(note.clone(), "0.9.1-main.12"), note);
        assert_eq!(explain(None, "0.9.1"), None);
    }
}
