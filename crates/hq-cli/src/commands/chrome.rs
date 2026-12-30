//! `hq chrome install`: register the Native Messaging host and unpack the extension.
//! `hq chrome profiles`: which Chrome profiles have it.
//! `hq chrome status`: which of them are connected right now, by name.
//! `hq chrome pair` / `unpair`: let a browser without Native Messaging (Firefox) connect, or stop.

use anyhow::{Result, bail};
use std::path::PathBuf;

#[cfg(unix)]
mod status;

#[cfg(unix)]
pub fn run(sub: &str, hosts_dir: Option<PathBuf>, json: bool) -> Result<()> {
    use anyhow::Context;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")?;
    match sub {
        "install" => {}
        "profiles" => return profiles(&home, &hq_core::config::HqConfig::hq_dir()),
        "pair" => return pair(),
        "unpair" => return unpair(),
        "status" => {
            let hosts_dir = hosts_dir.unwrap_or_else(|| hq_host::default_hosts_dir(&home));
            return status::run(
                &home,
                &hq_core::config::HqConfig::hq_dir(),
                &hosts_dir,
                json,
            );
        }
        _ => bail!(
            "unknown subcommand '{sub}': use `hq chrome install`, `profiles`, `status`, `pair` or `unpair`"
        ),
    }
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
    print_steps(&report.extension_dir);
    println!("Then keep `hq host serve` running; the extension connects by itself.");
    println!("Pause it any time from its toolbar popup.");
    // Best effort: a Mac that has no Chrome yet, or will not let us look, still installed.
    if profiles(&home, &plan.hq_dir).is_err() {
        println!("Repeat those steps in each Chrome profile you want HQ to reach.");
    }
    Ok(())
}

#[cfg(unix)]
fn pair() -> Result<()> {
    use anyhow::Context;
    let socket = hq_host::chrome_bridge::default_socket_path();
    let code = hq_host::browser_link::pair(&socket).context("making the pairing code")?;
    println!("Paste this into the Agent HQ extension's popup in Firefox, on this device only:");
    println!();
    println!("  {code}");
    println!();
    println!("Keep it to yourself: whoever has it on this device can stand in for your browser.");
    println!("`hq host serve` listens within a few seconds. `hq chrome unpair` ends it.");
    Ok(())
}

#[cfg(unix)]
fn unpair() -> Result<()> {
    use anyhow::Context;
    let socket = hq_host::chrome_bridge::default_socket_path();
    if hq_host::browser_link::unpair(&socket).context("removing the pairing code")? {
        println!("Unpaired. Open links close within a few seconds.");
    } else {
        println!("Nothing was paired.");
    }
    Ok(())
}

#[cfg(unix)]
fn print_steps(extension_dir: &std::path::Path) {
    println!("Chrome only takes this from you, once in each profile:");
    println!("  1. open chrome://extensions and turn on Developer mode (leave it on)");
    println!(
        "  2. Load unpacked, then pick {} (on a Mac, Cmd+Shift+G lets you paste the path)",
        extension_dir.display()
    );
}

#[cfg(unix)]
fn profiles(home: &std::path::Path, hq_dir: &std::path::Path) -> Result<()> {
    use anyhow::Context;
    use hq_host::ProfileExtension;
    let data = hq_host::chrome_data_dir(home);
    let id = hq_host::chrome_extension_id().context("reading the extension's id")?;
    let found = hq_host::chrome_profiles(&data, &id).map_err(|e| {
        let hint = if e.kind() == std::io::ErrorKind::PermissionDenied {
            ". If macOS is refusing, allow the app that runs this under System Settings, Privacy & Security, Full Disk Access"
        } else {
            ""
        };
        anyhow::anyhow!("could not read Chrome's profiles in {}: {e}{hint}", data.display())
    })?;
    println!();
    println!("Chrome profiles on this computer:");
    for p in &found {
        let state = match p.extension {
            ProfileExtension::On => "has HQ's extension",
            ProfileExtension::Off => "has it, switched off (turn it on in chrome://extensions)",
            ProfileExtension::Missing => "not added",
        };
        println!("  {} ({}): {state}", p.name, p.dir);
    }
    if found
        .iter()
        .any(|p| p.extension == ProfileExtension::Missing)
    {
        println!();
        print_steps(&hq_dir.join("chrome-extension"));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn run(_sub: &str, _hosts_dir: Option<PathBuf>, _json: bool) -> Result<()> {
    bail!("hq chrome is only supported on Unix platforms")
}
