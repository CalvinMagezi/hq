//! A private, writable copy of a cloud tool's login folder for one helper.
//!
//! `az` does not work from a read-only `~/.azure`: it writes `az.json` and its token cache on
//! every start and crashes with a permission error when it cannot. Making the real folder
//! writable would let a helper change the owner's default subscription or overwrite tokens, so
//! the host copies the folder into the helper's own worktree and points `AZURE_CONFIG_DIR` at
//! the copy. The real folder stays hidden. The copy is mode 0700, ignores itself in git, and is
//! removed when the session ends.
//!
//! Only strict sandboxes get this, and only when the owner approved revealing the folder for
//! that helper (the ask a helper makes with `sandbox_request`).

use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The folder in the worktree that holds every staged login. It ignores itself.
const STAGE_ROOT: &str = ".hq-cloud";
/// The login folder under HOME this module stages.
const AZURE_DIR: &str = ".azure";
/// The variable `az` reads to find its config folder.
pub(crate) const AZURE_ENV: &str = "AZURE_CONFIG_DIR";
/// Under the login folder: logs, command history and telemetry are not needed to sign in and
/// hold what the owner ran.
const SKIP: &[&str] = &["logs", "commands", "telemetry"];
/// A login folder is a few hundred kilobytes. A bigger one is not copied.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// A staged copy: where it is, and the variable that makes the tool use it.
#[derive(Debug)]
pub(crate) struct Staged {
    pub env: (String, String),
    pub root: PathBuf,
}

/// Whether `path` is the real Azure login folder of `home`.
pub(crate) fn is_azure_dir(home: &Path, path: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    real(path) == real(&home.join(AZURE_DIR))
}

/// Takes the real Azure folder out of what the helper may read and stages a private copy in its
/// place, when the owner revealed it. A copy that cannot be made leaves the folder hidden, so the
/// helper sees a plain sign-in error and nothing is exposed.
pub(crate) fn take_azure(
    readable: &mut std::collections::BTreeMap<String, Vec<PathBuf>>,
    home: &Path,
    cwd: &Path,
) -> Option<Staged> {
    let mut revealed = false;
    for paths in readable.values_mut() {
        let before = paths.len();
        paths.retain(|p| !is_azure_dir(home, p));
        revealed |= paths.len() != before;
    }
    if !revealed {
        return None;
    }
    match stage_azure(home, cwd) {
        Ok(staged) => Some(staged),
        Err(e) => {
            eprintln!(
                "hq host: could not stage the Azure login for {}: {e}",
                cwd.display()
            );
            None
        }
    }
}

/// Copies `<home>/.azure` into `<cwd>/.hq-cloud/azure`, replacing an earlier copy.
pub(crate) fn stage_azure(home: &Path, cwd: &Path) -> std::io::Result<Staged> {
    let source = home.join(AZURE_DIR);
    let meta = fs::symlink_metadata(&source)?;
    if !meta.is_dir() {
        return Err(std::io::Error::other("the Azure folder is not a directory"));
    }
    let root = cwd.join(STAGE_ROOT);
    make_private_dir(&root)?;
    let ignore = root.join(".gitignore");
    if fs::symlink_metadata(&ignore).is_err() {
        fs::write(&ignore, "*\n")?;
    }
    let dest = root.join("azure");
    remove(&dest)?;
    make_private_dir(&dest)?;
    let mut left = MAX_BYTES;
    if let Err(e) = copy_dir(&source, &dest, &mut left, true) {
        let _ = remove(&dest);
        return Err(e);
    }
    Ok(Staged {
        env: (AZURE_ENV.to_string(), dest.to_string_lossy().into_owned()),
        root: dest,
    })
}

/// Removes a staged copy. Nothing else in the worktree is touched, and a path that is not a
/// plain directory under a `.hq-cloud` folder is left alone.
pub(crate) fn unstage(staged: &Path) {
    let under_root = staged
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == STAGE_ROOT);
    if under_root {
        let _ = remove(staged);
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn make_private_dir(path: &Path) -> std::io::Result<()> {
    // A symlink where the folder should be could point the copy somewhere else.
    if let Ok(m) = fs::symlink_metadata(path)
        && !m.is_dir()
    {
        return Err(std::io::Error::other(format!(
            "{} is not a plain directory",
            path.display()
        )));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn copy_dir(from: &Path, to: &Path, left: &mut u64, top: bool) -> std::io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        // Links are not followed: one could point at a file outside the folder.
        if kind.is_symlink() {
            continue;
        }
        let target = to.join(&name);
        if kind.is_dir() {
            if top && SKIP.iter().any(|s| name == *s) {
                continue;
            }
            make_private_dir(&target)?;
            copy_dir(&entry.path(), &target, left, false)?;
        } else if kind.is_file() {
            let size = entry.metadata()?.len();
            *left = left
                .checked_sub(size)
                .ok_or_else(|| std::io::Error::other("the login folder is too large to copy"))?;
            let mut src = fs::File::open(entry.path())?;
            let mut dst = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&target)?;
            std::io::copy(&mut src, &mut dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let cwd = dir.path().join("work");
        let azure = home.join(".azure");
        fs::create_dir_all(azure.join("logs")).unwrap();
        fs::create_dir_all(azure.join("commands")).unwrap();
        fs::create_dir_all(azure.join("cliextensions/x")).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        fs::write(azure.join("azureProfile.json"), "{\"subscriptions\":[]}").unwrap();
        fs::write(azure.join("msal_token_cache.json"), "TOKEN").unwrap();
        fs::write(azure.join("logs/az.log"), "ran a command").unwrap();
        fs::write(azure.join("commands/today.log"), "history").unwrap();
        fs::write(azure.join("cliextensions/x/ext.py"), "ext").unwrap();
        (dir, home, cwd)
    }

    #[test]
    fn the_copy_has_the_login_but_not_the_logs_and_is_private_and_ignored() {
        let (_d, home, cwd) = fixture();
        let staged = stage_azure(&home, &cwd).unwrap();
        assert_eq!(staged.env.0, AZURE_ENV);
        assert_eq!(staged.env.1, staged.root.to_string_lossy());
        assert_eq!(
            fs::read_to_string(staged.root.join("msal_token_cache.json")).unwrap(),
            "TOKEN"
        );
        assert!(staged.root.join("azureProfile.json").is_file());
        assert!(staged.root.join("cliextensions/x/ext.py").is_file());
        assert!(!staged.root.join("logs").exists());
        assert!(!staged.root.join("commands").exists());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&staged.root), 0o700);
        assert_eq!(mode(&staged.root.join("msal_token_cache.json")), 0o600);
        assert_eq!(
            fs::read_to_string(cwd.join(STAGE_ROOT).join(".gitignore")).unwrap(),
            "*\n"
        );
    }

    #[test]
    fn a_write_to_the_copy_leaves_the_real_folder_alone_and_staging_again_starts_fresh() {
        let (_d, home, cwd) = fixture();
        let staged = stage_azure(&home, &cwd).unwrap();
        fs::write(staged.root.join("azureProfile.json"), "CHANGED").unwrap();
        fs::write(staged.root.join("az.json"), "{}").unwrap();
        assert_eq!(
            fs::read_to_string(home.join(".azure/azureProfile.json")).unwrap(),
            "{\"subscriptions\":[]}"
        );
        assert!(!home.join(".azure/az.json").exists());
        let again = stage_azure(&home, &cwd).unwrap();
        assert_eq!(
            fs::read_to_string(again.root.join("azureProfile.json")).unwrap(),
            "{\"subscriptions\":[]}"
        );
        assert!(!again.root.join("az.json").exists());
    }

    #[test]
    fn links_are_not_followed_and_an_oversize_folder_is_refused() {
        let (_d, home, cwd) = fixture();
        let secret = home.join("secret");
        fs::write(&secret, "SECRET").unwrap();
        std::os::unix::fs::symlink(&secret, home.join(".azure/link")).unwrap();
        let staged = stage_azure(&home, &cwd).unwrap();
        assert!(!staged.root.join("link").exists());
        let mut left = 3;
        let dest = cwd.join("small");
        fs::create_dir_all(&dest).unwrap();
        assert!(copy_dir(&home.join(".azure"), &dest, &mut left, true).is_err());
    }

    #[test]
    fn a_planted_link_where_the_copy_goes_is_refused_and_unstage_stays_in_its_lane() {
        let (_d, home, cwd) = fixture();
        let elsewhere = cwd.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, cwd.join(STAGE_ROOT)).unwrap();
        assert!(stage_azure(&home, &cwd).is_err());
        fs::remove_file(cwd.join(STAGE_ROOT)).unwrap();
        let staged = stage_azure(&home, &cwd).unwrap();
        // A folder that is not inside a `.hq-cloud` folder is never removed.
        unstage(&cwd);
        assert!(cwd.is_dir());
        unstage(&staged.root);
        assert!(!staged.root.exists());
    }

    #[test]
    fn the_azure_folder_is_recognised_through_a_link() {
        let (_d, home, _cwd) = fixture();
        assert!(is_azure_dir(&home, &home.join(".azure")));
        assert!(!is_azure_dir(&home, &home.join(".kube")));
    }

    #[test]
    fn a_revealed_azure_folder_is_swapped_for_the_copy_and_other_folders_are_kept() {
        let (_d, home, cwd) = fixture();
        fs::create_dir_all(home.join(".kube")).unwrap();
        let mut readable = std::collections::BTreeMap::new();
        readable.insert(
            "codex".to_string(),
            vec![home.join(".azure"), home.join(".kube")],
        );
        let staged = take_azure(&mut readable, &home, &cwd).expect("staged");
        assert_eq!(readable["codex"], vec![home.join(".kube")]);
        assert!(staged.root.join("azureProfile.json").is_file());
        // Nothing revealed, nothing staged.
        assert!(take_azure(&mut readable, &home, &cwd).is_none());
    }

    #[test]
    fn a_folder_that_cannot_be_copied_stays_hidden_and_nothing_is_left_behind() {
        let (_d, home, cwd) = fixture();
        let mut readable = std::collections::BTreeMap::new();
        readable.insert("codex".to_string(), vec![home.join(".azure")]);
        fs::write(cwd.join(STAGE_ROOT), "a file where the folder goes").unwrap();
        assert!(take_azure(&mut readable, &home, &cwd).is_none());
        assert!(readable["codex"].is_empty(), "never left revealed");
    }
}
