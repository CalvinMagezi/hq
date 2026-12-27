//! `hq host windows-screen`: on a Windows PC whose host runs in WSL2, sets up the link that lets
//! `hq-screen` on the Windows side show and control the desktop (`hq_screen`'s `link.rs`). The
//! Windows program runs `hq host windows-screen json` itself while it installs.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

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

pub(super) fn run(arg: Option<&str>) -> Result<()> {
    let path = link_file();
    match arg {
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
        Some(other) => bail!("`hq host windows-screen` takes nothing or `off`, not {other:?}"),
    }
    Ok(())
}
