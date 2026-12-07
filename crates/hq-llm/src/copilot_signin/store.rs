//! Where a Mac or server keeps the Copilot sign-in: one file beside `config.yaml`, readable by
//! the owner only. A phone does not use it; the phone app seals the token in its key store and
//! hands it to HQ as `COPILOT_GITHUB_TOKEN`.

use hq_core::config::HqConfig;
use std::io::Write;
use std::path::PathBuf;

pub const FILE_NAME: &str = "copilot-token";

/// The file's path: next to the config file in force for writing.
pub fn token_path() -> PathBuf {
    let config = HqConfig::config_file_path();
    config
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default()
        .join(FILE_NAME)
}

/// The stored token, trimmed, or `None` when there is none.
pub fn read_stored() -> Option<String> {
    read_from(&token_path())
}

fn read_from(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let token = text.trim();
    (!token.is_empty() && !token.chars().any(|c| c.is_whitespace() || c.is_control()))
        .then(|| token.to_string())
}

/// Keep `token` for later runs: written beside the target, owner-only from the first byte, then
/// renamed over it, so a reader sees the old token or the new one, never half of one.
pub fn write_stored(token: &str) -> std::io::Result<()> {
    write_to(&token_path(), token)
}

fn write_to(path: &std::path::Path, token: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let result = (|| {
        let mut f = opts.open(&tmp)?;
        f.write_all(token.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Forget the stored token. True when there was one.
pub fn clear_stored() -> std::io::Result<bool> {
    match std::fs::remove_file(token_path()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_round_trips_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE_NAME);
        assert_eq!(read_from(&path), None);
        write_to(&path, "gho_abc").unwrap();
        assert_eq!(read_from(&path).as_deref(), Some("gho_abc"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "group and others must have no access");
        }
        write_to(&path, "gho_new").unwrap();
        assert_eq!(read_from(&path).as_deref(), Some("gho_new"));
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn a_damaged_file_reads_as_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "two words").unwrap();
        assert_eq!(read_from(&path), None);
        std::fs::write(&path, "  \n").unwrap();
        assert_eq!(read_from(&path), None);
    }
}
