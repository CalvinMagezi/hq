//! Files the config names that an agent's tools must not read or replace.
//!
//! The bash sandbox and the secret classifier run per command, far from the
//! loaded config, so `HqConfig::load` registers these here once and they read
//! the registered set. A process that never loads the config (most tests)
//! registers nothing, and the callers fall back to their built-in lists.

use std::path::PathBuf;
use std::sync::RwLock;

use super::HqConfig;

/// Paths taken from the config, as written there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProtectedFiles {
    /// Key material: masked from the bash sandbox and denied to the read tools.
    /// The backup key file opens every backup, and a backup may hold `config.yaml`.
    pub secret: Vec<PathBuf>,
    /// Readable but never writable from the bash sandbox: the self-update install
    /// paths, where a write would replace the binary the daemon runs.
    pub readonly: Vec<PathBuf>,
}

impl ProtectedFiles {
    pub fn from_config(config: &HqConfig) -> Self {
        Self {
            secret: config.backup.key_file.iter().cloned().collect(),
            readonly: config.self_update.install_paths.clone(),
        }
    }
}

static REGISTERED: RwLock<Option<ProtectedFiles>> = RwLock::new(None);

/// Replace the registered set (the newest loaded config wins).
pub fn register(files: ProtectedFiles) {
    let mut slot = REGISTERED.write().unwrap_or_else(|e| e.into_inner());
    *slot = Some(files);
}

/// The registered set, empty when no config was loaded in this process.
pub fn registered() -> ProtectedFiles {
    REGISTERED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// Whether `path` is HQ's config file, or a copy HQ keeps beside it (`.bak-*`, `.new-*`,
/// `.check-*`). A file tool that edits by path refuses these and points at `config_edit`, which
/// checks that the result loads, keeps a backup and changes only the asked keys.
pub fn is_config_file(path: &std::path::Path) -> bool {
    is_config_file_of(
        path,
        &[HqConfig::config_file_path(), HqConfig::config_read_path()],
    )
}

fn is_config_file_of(path: &std::path::Path, configs: &[PathBuf]) -> bool {
    let resolve = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let given = resolve(path);
    let (Some(dir), Some(name)) = (given.parent(), given.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    configs.iter().map(|c| resolve(c)).any(|config| {
        let (Some(cdir), Some(cname)) = (config.parent(), config.file_name()) else {
            return false;
        };
        let cname = cname.to_string_lossy();
        dir == cdir
            && (name == cname
                || ["bak-", "new-", "check-"]
                    .iter()
                    .any(|kind| name.starts_with(&format!("{cname}.{kind}"))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backup_key_and_the_install_paths_are_taken_from_the_config() {
        let mut config = HqConfig::default();
        config.backup.key_file = Some(PathBuf::from("/srv/keys/backup.key"));
        config.self_update.install_paths = vec![PathBuf::from("/opt/bin/hq")];
        let files = ProtectedFiles::from_config(&config);
        assert_eq!(files.secret, vec![PathBuf::from("/srv/keys/backup.key")]);
        assert_eq!(files.readonly, vec![PathBuf::from("/opt/bin/hq")]);
    }

    #[test]
    fn the_config_file_and_its_copies_are_recognised() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        std::fs::write(&config, "x: 1\n").unwrap();
        let configs = [config.clone()];
        assert!(is_config_file_of(&config, &configs));
        assert!(is_config_file_of(
            &dir.path().join("config.yaml.bak-1700000000000"),
            &configs
        ));
        assert!(is_config_file_of(
            &dir.path().join("config.yaml.new-12"),
            &configs
        ));
        assert!(!is_config_file_of(&dir.path().join("notes.md"), &configs));
        assert!(!is_config_file_of(
            &dir.path().join("config.yamlx"),
            &configs
        ));
    }

    #[test]
    fn no_backup_key_means_no_secret_file() {
        let files = ProtectedFiles::from_config(&HqConfig::default());
        assert!(files.secret.is_empty());
    }
}
