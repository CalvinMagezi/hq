//! `hq restart`: stops the running HQ and starts it again, through the service manager when that
//! is what runs it.

use anyhow::{Context, Result};
use hq_core::config::HqConfig;

use super::{service, stop};

pub async fn run(config: &HqConfig, component: &str) -> Result<()> {
    if service::restart_running(component).await? {
        return Ok(());
    }
    stop::stop(config, component, stop::PATIENCE)?;
    start_detached(component)
}

/// Starts `hq start` in a process group of its own, so it outlives this command, the terminal it
/// was typed in and the chat turn that asked for it.
#[cfg(unix)]
fn start_detached(component: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let binary = std::env::current_exe().context("cannot find the hq binary")?;
    let log = super::logs::daemon_log();
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let out = std::fs::File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log)
        .with_context(|| format!("opening {}", log.display()))?;
    let child = Command::new(&binary)
        .args(["start", component])
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {}", binary.display()))?;
    println!(
        "Started `hq start {component}` in the background (PID {}).",
        child.id()
    );
    println!("`hq ps` shows whether it answers, `hq logs` what it says, `hq stop` stops it.");
    Ok(())
}

#[cfg(not(unix))]
fn start_detached(component: &str) -> Result<()> {
    println!("Start it again with `hq start {component}`.");
    Ok(())
}
