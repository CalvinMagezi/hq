//! `hq chrome install`: register the Native Messaging host and unpack the extension.

use anyhow::{Result, bail};
use std::path::PathBuf;

#[cfg(unix)]
pub fn run(sub: &str, hosts_dir: Option<PathBuf>) -> Result<()> {
    use anyhow::Context;
    if sub != "install" {
        bail!("unknown subcommand '{sub}': use `hq chrome install`");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")?;
    let plan = hq_host::InstallPlan {
        hq_exe: std::env::current_exe().context("finding this hq binary")?,
        hosts_dir: hosts_dir.unwrap_or_else(|| hq_host::default_hosts_dir(&home)),
        hq_dir: hq_core::config::HqConfig::hq_dir(),
    };
    let report = hq_host::install_chrome_host(&plan).context("installing the Chrome host")?;
    println!("Native host registered: {}", report.manifest_path.display());
    println!("  runs {} chrome-bridge", plan.hq_exe.display());
    println!(
        "  only chrome-extension://{}/ may start it",
        report.extension_id
    );
    println!();
    println!("Load the extension once:");
    println!("  1. open chrome://extensions and turn on Developer mode");
    println!(
        "  2. Load unpacked, then pick {}",
        report.extension_dir.display()
    );
    println!("Then keep `hq host serve` running; the extension connects by itself.");
    println!("Pause it any time from its toolbar popup.");
    Ok(())
}

#[cfg(not(unix))]
pub fn run(_sub: &str, _hosts_dir: Option<PathBuf>) -> Result<()> {
    bail!("hq chrome is only supported on Unix platforms")
}
