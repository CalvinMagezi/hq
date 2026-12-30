//! `hq host windows-screen`: on a Windows PC whose host runs in WSL2, sets up the link that lets
//! `hq-screen` on the Windows side show and control the desktop (`hq_screen`'s `link.rs`). The
//! Windows program runs `hq host windows-screen json` itself while it installs.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::json;

/// How long the self test waits for the Windows program to connect: it was only just started, and
/// the host looks for a new link every few seconds.
const TEST_WAIT: Duration = Duration::from_secs(30);
const TEST_PAUSE: Duration = Duration::from_secs(2);
/// A small picture is enough to show that looking works.
const TEST_WIDTH: u32 = 320;

pub(super) fn link_file() -> PathBuf {
    hq_core::config::HqConfig::hq_dir().join("windows-screen.json")
}

/// The path as Windows opens it.
fn windows_path(path: &Path) -> Result<String> {
    let out = std::process::Command::new("wslpath")
        .arg("-w")
        .arg(path)
        .output()
        .context("running wslpath, which is part of WSL")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || text.is_empty() {
        bail!(
            "wslpath could not give the Windows path of {}",
            path.display()
        );
    }
    Ok(text)
}

/// Looks at the Windows screen once through the running host, the way a chat would. The picture is
/// thrown away.
fn look_once(dir: &Path) -> Result<(), String> {
    let mut client = hq_host::Client::connect(dir)
        .map_err(|e| format!("the HQ host is not running here (`hq host install`): {e}"))?;
    let status = client
        .call("screen.status", json!({}))
        .map_err(|e| e.to_string())?;
    if status["platform"] != "windows" || status["supported"] != true {
        let note = status["note"].as_str();
        return Err(note
            .unwrap_or(
                "the host has not opened the link to Windows; restart it (`hq host install`)",
            )
            .to_string());
    }
    client
        .call("screen.look", json!({ "max_width": TEST_WIDTH }))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn test(dir: &Path) -> Result<()> {
    let until = Instant::now() + TEST_WAIT;
    loop {
        match look_once(dir) {
            Ok(()) => {
                println!("Screen control works: HQ looked at this PC's screen.");
                return Ok(());
            }
            Err(why) if Instant::now() >= until => bail!("Screen control does not work yet: {why}"),
            Err(_) => std::thread::sleep(TEST_PAUSE),
        }
    }
}

pub(super) fn run(arg: Option<&str>, host_dir: &Path) -> Result<()> {
    let path = link_file();
    match arg {
        Some("test") => return test(host_dir),
        Some("off") => {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            println!("Off. HQ no longer reaches the Windows desktop from this host.");
            println!("On Windows, `hq-screen uninstall` also stops the program there.");
        }
        None | Some("json") => {
            let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
            if !release.to_ascii_lowercase().contains("microsoft") {
                bail!("this is for a Windows PC whose HQ host runs in WSL2; this is not WSL2");
            }
            let link = hq_host::ensure_link_file(&path)
                .with_context(|| format!("writing {}", path.display()))?;
            let windows = windows_path(&path)?;
            if arg.is_some() {
                let answer = serde_json::json!({ "port": link.port, "key_file": windows });
                println!("{answer}");
            } else {
                println!("This side is ready. Now, in PowerShell on the same PC, run:");
                println!(
                    "  & ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Screen"
                );
                println!("The host here must be running (`hq host install`).");
            }
        }
        Some(other) => {
            bail!("`hq host windows-screen` takes nothing, `test` or `off`, not {other:?}")
        }
    }
    Ok(())
}
