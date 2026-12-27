//! `hq chrome install`: registers the Native Messaging host with Chrome and unpacks the extension.
//!
//! Chrome starts the host from a manifest named `online.agenthq.browser.json` in its
//! `NativeMessagingHosts` folder. Its `path` must be one executable with no arguments, so it points
//! at a small wrapper that runs `<this hq> chrome-bridge`. `allowed_origins` names exactly the
//! committed extension (the ID follows from the public key pinned in its manifest), so no other
//! extension can start the host.

use crate::chrome_bridge::{NATIVE_HOST_NAME, derive_extension_id};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The files of the unpacked extension, embedded so an installed `hq` needs no source tree. Bytes,
/// not text, because the toolbar icons are PNGs. `manifest.json` stays first: the ID and version
/// are read from it.
const EXTENSION_FILES: [(&str, &[u8]); 21] = [
    (
        "manifest.json",
        include_bytes!("../../../packages/chrome-extension/manifest.json"),
    ),
    (
        "background.js",
        include_bytes!("../../../packages/chrome-extension/background.js"),
    ),
    (
        "content.js",
        include_bytes!("../../../packages/chrome-extension/content.js"),
    ),
    (
        "cue.js",
        include_bytes!("../../../packages/chrome-extension/cue.js"),
    ),
    (
        "meet.js",
        include_bytes!("../../../packages/chrome-extension/meet.js"),
    ),
    (
        "meet-bg.js",
        include_bytes!("../../../packages/chrome-extension/meet-bg.js"),
    ),
    (
        "watch.js",
        include_bytes!("../../../packages/chrome-extension/watch.js"),
    ),
    (
        "popup.html",
        include_bytes!("../../../packages/chrome-extension/popup.html"),
    ),
    (
        "popup.js",
        include_bytes!("../../../packages/chrome-extension/popup.js"),
    ),
    (
        "icons/connected-16.png",
        include_bytes!("../../../packages/chrome-extension/icons/connected-16.png"),
    ),
    (
        "icons/connected-32.png",
        include_bytes!("../../../packages/chrome-extension/icons/connected-32.png"),
    ),
    (
        "icons/connected-48.png",
        include_bytes!("../../../packages/chrome-extension/icons/connected-48.png"),
    ),
    (
        "icons/connected-128.png",
        include_bytes!("../../../packages/chrome-extension/icons/connected-128.png"),
    ),
    (
        "icons/paused-16.png",
        include_bytes!("../../../packages/chrome-extension/icons/paused-16.png"),
    ),
    (
        "icons/paused-32.png",
        include_bytes!("../../../packages/chrome-extension/icons/paused-32.png"),
    ),
    (
        "icons/paused-48.png",
        include_bytes!("../../../packages/chrome-extension/icons/paused-48.png"),
    ),
    (
        "icons/paused-128.png",
        include_bytes!("../../../packages/chrome-extension/icons/paused-128.png"),
    ),
    (
        "icons/disconnected-16.png",
        include_bytes!("../../../packages/chrome-extension/icons/disconnected-16.png"),
    ),
    (
        "icons/disconnected-32.png",
        include_bytes!("../../../packages/chrome-extension/icons/disconnected-32.png"),
    ),
    (
        "icons/disconnected-48.png",
        include_bytes!("../../../packages/chrome-extension/icons/disconnected-48.png"),
    ),
    (
        "icons/disconnected-128.png",
        include_bytes!("../../../packages/chrome-extension/icons/disconnected-128.png"),
    ),
];

const WRAPPER_NAME: &str = "chrome-bridge-host.sh";
const PRIVATE_FILE: u32 = 0o600;
const PRIVATE_EXEC: u32 = 0o700;
const PRIVATE_DIR: u32 = 0o700;

/// Where things go. `Default` is the real per-user layout; tests point it at a temp folder.
pub struct InstallPlan {
    pub hq_exe: PathBuf,
    pub hosts_dir: PathBuf,
    pub hq_dir: PathBuf,
}

#[derive(Debug)]
pub struct InstallReport {
    pub extension_id: String,
    pub manifest_path: PathBuf,
    pub wrapper_path: PathBuf,
    pub extension_dir: PathBuf,
}

/// The extension ID the embedded manifest's key gives.
pub fn extension_id() -> io::Result<String> {
    let manifest: Value = serde_json::from_slice(EXTENSION_FILES[0].1)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let key = manifest["key"].as_str().unwrap_or_default();
    derive_extension_id(key).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Whether the owner ever ran `hq chrome install` for this user.
pub fn is_installed() -> bool {
    hq_core::config::HqConfig::hq_dir()
        .join("chrome-extension")
        .is_dir()
}

/// The version in the embedded manifest: what an extension built from this `hq` should report.
pub fn embedded_version() -> String {
    serde_json::from_slice::<Value>(EXTENSION_FILES[0].1)
        .ok()
        .and_then(|m| m["version"].as_str().map(ToString::to_string))
        .unwrap_or_default()
}

/// Chrome's `NativeMessagingHosts` folder for this user on this system.
pub fn default_hosts_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Google/Chrome/NativeMessagingHosts")
    } else {
        home.join(".config/google-chrome/NativeMessagingHosts")
    }
}

/// `'...'` for a POSIX shell, so a path with spaces or quotes stays one word.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Writes `bytes` to `path` through a temp file in the same folder, created with `mode` from the
/// first byte, then renames it into place, so the file is never visible looser than `mode`.
fn write_private(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(".{}.tmp{}", file_name(path), std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)?;
    let written = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Makes the folder a file goes in (the icons live in a subfolder), private like the rest.
fn ensure_parent(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) if !dir.is_dir() => make_dir(dir, PRIVATE_DIR),
        _ => Ok(()),
    }
}

fn make_dir(path: &Path, mode: u32) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// The native host manifest Chrome reads.
pub fn host_manifest(wrapper: &Path, extension_id: &str) -> Value {
    json!({
        "name": NATIVE_HOST_NAME,
        "description": "Agent HQ Chrome Native Messaging Bridge",
        "path": wrapper.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{extension_id}/")],
    })
}

/// Rewrites the unpacked extension when its files differ from this build's, so an updated `hq`
/// brings the extension along. Does nothing when the person never ran `hq chrome install` (no
/// folder), so a machine that did not opt in gets no files. Returns whether anything changed;
/// the running extension then learns of it from the host and reloads itself.
pub fn refresh_extension(hq_dir: &Path) -> io::Result<bool> {
    let dir = hq_dir.join("chrome-extension");
    if !dir.is_dir() {
        return Ok(false);
    }
    let mut changed = false;
    for (name, body) in EXTENSION_FILES {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|on_disk| on_disk == body) {
            continue;
        }
        ensure_parent(&path)?;
        write_private(&path, body, PRIVATE_FILE)?;
        changed = true;
    }
    Ok(changed)
}

/// Unpacks the extension, writes the wrapper and registers the host. Safe to run again: it
/// replaces what it wrote before and touches nothing else.
pub fn install(plan: &InstallPlan) -> io::Result<InstallReport> {
    if !plan.hq_exe.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the hq binary path must be absolute",
        ));
    }
    let id = extension_id()?;
    let extension_dir = plan.hq_dir.join("chrome-extension");
    make_dir(&plan.hq_dir, PRIVATE_DIR)?;
    make_dir(&extension_dir, PRIVATE_DIR)?;
    for (name, body) in EXTENSION_FILES {
        let path = extension_dir.join(name);
        ensure_parent(&path)?;
        write_private(&path, body, PRIVATE_FILE)?;
    }
    let wrapper_path = plan.hq_dir.join(WRAPPER_NAME);
    let script = format!(
        "#!/bin/sh\nexec {} chrome-bridge \"$@\"\n",
        shell_quote(&plan.hq_exe.to_string_lossy())
    );
    write_private(&wrapper_path, script.as_bytes(), PRIVATE_EXEC)?;
    std::fs::create_dir_all(&plan.hosts_dir)?;
    let manifest_path = plan.hosts_dir.join(format!("{NATIVE_HOST_NAME}.json"));
    let body = serde_json::to_vec_pretty(&host_manifest(&wrapper_path, &id))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_private(&manifest_path, &body, PRIVATE_FILE)?;
    Ok(InstallReport {
        extension_id: id,
        manifest_path,
        wrapper_path,
        extension_dir,
    })
}

#[cfg(test)]
mod tests;
