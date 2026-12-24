use super::MachineProfile;
use super::probe::probe_machine;
use super::render::render_markdown;
use crate::fs_atomic::write_atomic;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn markdown_path(vault_path: &Path) -> PathBuf {
    vault_path.join("_system").join("MACHINE.md")
}

fn json_path(vault_path: &Path) -> PathBuf {
    vault_path.join("_system").join("machine.json")
}

/// Probe and write both cache files. Blocking.
pub fn refresh(vault_path: &Path) -> anyhow::Result<MachineProfile> {
    let profile = probe_machine(Some(vault_path));
    store(vault_path, &profile)?;
    Ok(profile)
}

/// Writes the cache files for `profile`, or only renews the markdown's age when it reads the same.
pub(super) fn store(vault_path: &Path, profile: &MachineProfile) -> anyhow::Result<()> {
    let system_dir = vault_path.join("_system");
    std::fs::create_dir_all(&system_dir)?;
    let markdown = render_markdown(profile);
    // Unchanged since the last probe: write nothing, only renew the file's age, which is what a
    // prompt build reads to call a profile stale. Flash writes are a phone's battery.
    if std::fs::read_to_string(markdown_path(vault_path)).is_ok_and(|old| old == markdown) {
        touch(&markdown_path(vault_path));
        return Ok(());
    }
    // The markdown is compared above, so it goes last: a stop between the two writes both again.
    write_atomic(
        &json_path(vault_path),
        serde_json::to_string_pretty(profile)?.as_bytes(),
    )?;
    write_atomic(&markdown_path(vault_path), markdown.as_bytes())?;
    Ok(())
}

/// Sets a file's modified time to now without rewriting it. Best effort.
fn touch(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// How long ago the cached profile was last found to be true.
pub fn cached_age(vault_path: &Path) -> Option<Duration> {
    std::fs::metadata(markdown_path(vault_path))
        .and_then(|m| m.modified())
        .ok()?
        .elapsed()
        .ok()
}

/// Read the cached structured profile, if the daemon has written one.
pub fn load_cached_profile(vault_path: &Path) -> Option<MachineProfile> {
    let raw = std::fs::read_to_string(json_path(vault_path)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Read the cached markdown block for prompt injection.
///
/// A stale profile is still returned, flagged inline — a prompt build must
/// never block on a subprocess fan-out. `None` only when nothing is cached,
/// which callers answer with [`super::probe_machine_fast`].
pub fn load_cached(vault_path: &Path, max_age: Duration) -> Option<String> {
    let path = markdown_path(vault_path);
    let content = std::fs::read_to_string(&path).ok()?;
    if content.trim().is_empty() {
        return None;
    }
    match cached_age(vault_path) {
        Some(a) if a > max_age => {
            tracing::warn!(?path, age_secs = a.as_secs(), "machine profile is stale");
            Some(format!(
                "{content}\n_(profile is stale — call `system_info` to confirm before relying on it)_\n"
            ))
        }
        _ => Some(content),
    }
}
