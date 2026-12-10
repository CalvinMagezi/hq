//! Folders under the home folder that tools a person installs for themselves land in. A service,
//! or an app opened from the Dock, starts with a PATH that has none of them.

use std::path::{Path, PathBuf};

/// `claude`, `codex` and `cursor-agent` go to `.local/bin`; the rest are package and version
/// managers, and `bin` is HQ's own.
pub const HOME_BIN_DIRS: &[&str] = &[
    ".local/bin",
    ".bun/bin",
    ".cargo/bin",
    ".npm-global/bin",
    ".volta/bin",
    ".local/share/mise/shims",
    ".asdf/shims",
    ".local/share/pnpm",
    ".claude/local",
    "bin",
];

/// `~/.nvm/versions/node/<version>/bin`: one folder per installed Node.
const NVM_VERSIONS: &str = ".nvm/versions/node";

/// Every such folder under `home`, each installed Node version's included.
pub fn home_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = HOME_BIN_DIRS.iter().map(|d| home.join(d)).collect();
    if let Ok(versions) = std::fs::read_dir(home.join(NVM_VERSIONS)) {
        dirs.extend(
            versions
                .filter_map(|v| v.ok())
                .map(|v| v.path().join("bin")),
        );
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_installed_by_nvm_is_included() {
        let home = tempfile::tempdir().unwrap();
        let node = home.path().join(NVM_VERSIONS).join("v22.1.0");
        std::fs::create_dir_all(&node).unwrap();
        let dirs = home_bin_dirs(home.path());
        assert!(dirs.contains(&home.path().join(".local/bin")));
        assert!(dirs.contains(&node.join("bin")));
    }
}
