//! The owner's saved logins that an agent does not see unless the owner says so.

use std::path::{Path, PathBuf};

/// Directories under HOME that hold credentials and have no place in an agent.
pub(crate) const SECRET_HOME_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config/gh",
    ".config/gcloud",
    ".config/gws",
    ".local/share/com.vercel.cli",
    "Library/Application Support/com.vercel.cli",
];
/// Credential files under HOME, in a folder an agent otherwise uses.
pub(crate) const SECRET_HOME_FILES: &[&str] = &[
    ".netrc",
    ".npmrc",
    ".git-credentials",
    ".pypirc",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".terraform.d/credentials.tfrc.json",
];
/// More Google Workspace accounts sit beside the first, as `~/.config/gws-<name>`.
const GWS_PREFIX: &str = "gws-";

/// The login folders of `home`.
pub(super) fn dirs(home: &Path) -> Vec<PathBuf> {
    let config = home.join(".config");
    let more_accounts = std::fs::read_dir(&config)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(GWS_PREFIX))
        .map(|e| e.path());
    super::under(home, SECRET_HOME_DIRS)
        .into_iter()
        .chain(more_accounts)
        .collect()
}

/// The login files of `home`: the ones to hide, and the ones the owner gave to this agent, which
/// it may read and not change. `given` holds real paths.
pub(super) fn files(home: &Path, given: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    super::under(home, SECRET_HOME_FILES)
        .into_iter()
        .partition(|f| !f.canonicalize().is_ok_and(|real| given.contains(&real)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A login the owner can be asked for is one that is hidden until then.
    #[test]
    fn every_login_a_helper_may_ask_for_is_hidden_until_it_is_given() {
        for asked in hq_core::grants::ASKABLE_CREDENTIAL_DIRS {
            assert!(
                SECRET_HOME_DIRS.contains(asked) || SECRET_HOME_FILES.contains(asked),
                "{asked}"
            );
        }
    }

    #[test]
    fn each_workspace_account_is_a_login_and_a_given_file_is_not_hidden() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        for dir in [".config/gws", ".config/gws-work", ".config/other", ".cargo"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let found = dirs(&home);
        assert!(found.contains(&home.join(".config/gws-work")));
        assert!(!found.contains(&home.join(".config/other")));

        let token = home.join(".cargo/credentials.toml");
        std::fs::write(&token, "x").unwrap();
        let (hidden, given) = files(&home, std::slice::from_ref(&token));
        assert_eq!(given, vec![token.clone()]);
        assert!(!hidden.contains(&token) && hidden.contains(&home.join(".pypirc")));
        assert!(files(&home, &[]).0.contains(&token));
    }
}
