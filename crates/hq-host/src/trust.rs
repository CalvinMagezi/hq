//! Folder trust for agents other than Claude Code, so a helper HQ starts in a worktree does not
//! stop at "Trust this folder?" where nobody can press Enter. HQ never answers a trust dialog
//! itself (a coding agent's default is "No, exit"); the host, which the owner runs, records the
//! trust the dialog would have recorded, the way `trust_claude_project` does for Claude Code.
//!
//! Narrow on purpose:
//! - only a linked git worktree, which is what HQ makes for a helper, never an arbitrary folder;
//! - only an agent whose trust file is documented (Codex, Copilot);
//! - an entry the owner already wrote, trusted or not, is left exactly as it is, so an explicit
//!   "untrusted" is never overridden;
//! - a file that does not parse is left alone and the dialog still shows.
//!
//! Cursor's `--trust` works only in headless mode and the remaining harnesses have no trust file
//! to write, so they are not touched.

use std::io::{Error, ErrorKind, Result, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const FILE_MODE: u32 = 0o600;

/// Records trust for `cwd` for the agent kind `agent`, when it applies. Errors are reported on
/// stderr and never stop the launch.
/// [`record`] when HOME is known: Codex and Copilot, in a worktree HQ made for a helper, are
/// trusted the same way Claude Code is.
pub(crate) fn record_for_home(
    agent: Option<&str>,
    home: Option<&Path>,
    env: &[(String, String)],
    cwd: &Path,
) {
    if let Some(home) = home {
        record(agent, home, env, cwd);
    }
}

pub(crate) fn record(agent: Option<&str>, home: &Path, env: &[(String, String)], cwd: &Path) {
    let Some((_, common)) = crate::linked_git::linked_git_dirs(cwd) else {
        return;
    };
    // The trust a Codex dialog saves is for the repository the worktree belongs to ("Trusting
    // will apply to the repository root"), so the worktree and that root are both recorded.
    let root = repository_root(&common);
    let folders: Vec<&Path> = std::iter::once(cwd).chain(root.as_deref()).collect();
    let result = match agent {
        Some("codex") => codex(&codex_home(env, home), &folders),
        Some("copilot") => copilot(&copilot_home(env, home), cwd),
        _ => return,
    };
    if let Err(e) = result {
        eprintln!("hq host: could not record trust for {}: {e}", cwd.display());
    }
}

/// The checkout a linked worktree belongs to: where the shared git directory says its working
/// tree is (`core.worktree`, which a submodule's git directory under `.git/modules` sets), else
/// the folder above a plain `<root>/.git`. A git directory kept elsewhere with neither is not
/// guessed at, so nothing but the worktree itself is trusted.
fn repository_root(common: &Path) -> Option<PathBuf> {
    let set = std::process::Command::new("git")
        .arg("config")
        .arg("--file")
        .arg(common.join("config"))
        .arg("core.worktree")
        .env_remove("GIT_DIR")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|v| !v.is_empty())
        .and_then(|v| common.join(v).canonicalize().ok());
    set.or_else(|| {
        (common.file_name().is_some_and(|n| n == ".git"))
            .then(|| common.parent().map(Path::to_path_buf))
            .flatten()
    })
    .filter(|p| p.join(".git").exists())
}

fn dir_from(env: &[(String, String)], name: &str, default: PathBuf) -> PathBuf {
    env.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var(name).ok())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(default)
}

fn codex_home(env: &[(String, String)], home: &Path) -> PathBuf {
    dir_from(env, "CODEX_HOME", home.join(".codex"))
}

fn copilot_home(env: &[(String, String)], home: &Path) -> PathBuf {
    dir_from(env, "COPILOT_HOME", home.join(".copilot"))
}

/// Replaces `path` with `text`, keeping its mode (0600 for a new file).
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let mode = std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(FILE_MODE);
    let tmp = path.with_extension(format!("hq-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// `[projects."<path>"]` with `trust_level = "trusted"`, appended to `config.toml`.
fn codex(dir: &Path, folders: &[&Path]) -> Result<()> {
    // A Codex that was never run has no home yet; creating one would be inventing its state.
    if !dir.is_dir() {
        return Ok(());
    }
    let path = dir.join("config.toml");
    let mut text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let parsed = |t: &str| {
        toml::from_str::<toml::Table>(t)
            .map_err(|e| Error::new(ErrorKind::InvalidData, format!("config.toml: {e}")))
    };
    let known = parsed(&text)?;
    let mut added = Vec::new();
    for folder in folders {
        let key = folder.to_string_lossy().into_owned();
        let entry = known
            .get("projects")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get(&key));
        if entry.is_some() {
            // Whatever the owner wrote there stands.
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!(
            "\n[projects.{}]\ntrust_level = \"trusted\"\n",
            serde_json::Value::String(key.clone())
        ));
        added.push(key);
    }
    if added.is_empty() {
        return Ok(());
    }
    // Appending a table can clash with `projects = { ... }` written inline: check before writing.
    let after = parsed(&text)?;
    let ok = added.iter().all(|key| {
        after
            .get("projects")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get(key))
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get("trust_level"))
            .and_then(toml::Value::as_str)
            == Some("trusted")
    });
    if !ok {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "config.toml has a shape the trust entry cannot be added to",
        ));
    }
    write_atomic(&path, &text)
}

/// `trustedFolders` in Copilot's `config.json`.
fn copilot(dir: &Path, folder: &Path) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let path = dir.join("config.json");
    let mut doc: serde_json::Value = match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t)
            .map_err(|e| Error::new(ErrorKind::InvalidData, format!("config.json: {e}")))?,
        Err(e) if e.kind() == ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(e),
    };
    let key = folder.to_string_lossy().into_owned();
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| Error::other("config.json is not an object"))?;
    let list = obj
        .entry("trustedFolders")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or_else(|| Error::other("trustedFolders is not a list"))?;
    if list.iter().any(|v| v.as_str() == Some(key.as_str())) {
        return Ok(());
    }
    list.push(serde_json::Value::String(key));
    let text = serde_json::to_string_pretty(&doc).map_err(Error::other)?;
    write_atomic(&path, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with one linked worktree, as `git worktree add` leaves it.
    struct Repo {
        _dir: tempfile::TempDir,
        root: PathBuf,
        worktree: PathBuf,
        home: PathBuf,
    }

    fn repo() -> Repo {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (root, worktree, home) = (base.join("app"), base.join("wt/helper"), base.join("home"));
        let admin = root.join(".git/worktrees/helper");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", admin.display()),
        )
        .unwrap();
        Repo {
            _dir: dir,
            root,
            worktree,
            home,
        }
    }

    fn codex_config(r: &Repo) -> PathBuf {
        r.home.join(".codex/config.toml")
    }

    fn trust_of(r: &Repo, folder: &Path) -> Option<String> {
        let t: toml::Table =
            toml::from_str(&std::fs::read_to_string(codex_config(r)).ok()?).ok()?;
        t.get("projects")?
            .get(folder.to_string_lossy().as_ref())?
            .get("trust_level")?
            .as_str()
            .map(str::to_string)
    }

    #[test]
    fn codex_trusts_the_worktree_and_its_repository_and_keeps_the_rest_of_the_file() {
        let r = repo();
        std::fs::create_dir_all(r.home.join(".codex")).unwrap();
        std::fs::write(
            codex_config(&r),
            "# my settings\nmodel = \"x\"\n\n[projects.\"/elsewhere\"]\ntrust_level = \"untrusted\"\n",
        )
        .unwrap();
        std::fs::set_permissions(codex_config(&r), std::fs::Permissions::from_mode(0o600)).unwrap();
        record(Some("codex"), &r.home, &[], &r.worktree);
        assert_eq!(trust_of(&r, &r.worktree).as_deref(), Some("trusted"));
        assert_eq!(trust_of(&r, &r.root).as_deref(), Some("trusted"));
        let text = std::fs::read_to_string(codex_config(&r)).unwrap();
        assert!(text.starts_with("# my settings\nmodel = \"x\""), "{text}");
        assert_eq!(
            trust_of(&r, Path::new("/elsewhere")).as_deref(),
            Some("untrusted")
        );
        let mode = std::fs::metadata(codex_config(&r))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "the file keeps its mode");
    }

    #[test]
    fn an_entry_the_owner_wrote_is_never_changed_and_a_second_launch_adds_nothing() {
        let r = repo();
        std::fs::create_dir_all(r.home.join(".codex")).unwrap();
        let wt = r.worktree.display();
        std::fs::write(
            codex_config(&r),
            format!("[projects.\"{wt}\"]\ntrust_level = \"untrusted\"\n"),
        )
        .unwrap();
        record(Some("codex"), &r.home, &[], &r.worktree);
        assert_eq!(trust_of(&r, &r.worktree).as_deref(), Some("untrusted"));
        let once = std::fs::read_to_string(codex_config(&r)).unwrap();
        record(Some("codex"), &r.home, &[], &r.worktree);
        assert_eq!(std::fs::read_to_string(codex_config(&r)).unwrap(), once);
    }

    #[test]
    fn a_file_that_does_not_parse_or_cannot_take_the_entry_is_left_alone() {
        let r = repo();
        std::fs::create_dir_all(r.home.join(".codex")).unwrap();
        for bad in [
            "model = [unclosed",
            "projects = { \"/x\" = { trust_level = \"trusted\" } }\n",
        ] {
            std::fs::write(codex_config(&r), bad).unwrap();
            record(Some("codex"), &r.home, &[], &r.worktree);
            assert_eq!(std::fs::read_to_string(codex_config(&r)).unwrap(), bad);
        }
    }

    #[test]
    fn a_folder_that_is_not_a_linked_worktree_and_an_agent_without_a_trust_file_are_skipped() {
        let r = repo();
        std::fs::create_dir_all(r.home.join(".codex")).unwrap();
        record(Some("codex"), &r.home, &[], &r.root);
        assert!(
            !codex_config(&r).exists(),
            "a main checkout is the owner's to trust"
        );
        for agent in [Some("cursor"), Some("claude"), None] {
            record(agent, &r.home, &[], &r.worktree);
        }
        assert!(!codex_config(&r).exists());
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn a_submodule_trusts_its_checkout_and_not_the_folder_inside_the_parents_git_directory() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (lib, sup, wt, home) = (
            base.join("lib"),
            base.join("super"),
            base.join("wt/helper"),
            base.join("home"),
        );
        for d in [&lib, &sup, &home.join(".codex")] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(&lib, &["init", "-q"]);
        git(&lib, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&sup, &["init", "-q"]);
        git(
            &sup,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                lib.to_str().unwrap(),
                "app",
            ],
        );
        let checkout = sup.join("app");
        git(
            &checkout,
            &["worktree", "add", "-q", "-b", "h", wt.to_str().unwrap()],
        );
        record(Some("codex"), &home, &[], &wt);
        let text = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        let t: toml::Table = toml::from_str(&text).unwrap();
        let projects = t["projects"].as_table().unwrap();
        assert!(projects.contains_key(checkout.to_str().unwrap()), "{text}");
        assert!(projects.contains_key(wt.to_str().unwrap()), "{text}");
        assert_eq!(projects.len(), 2, "nothing else is trusted: {text}");
    }

    #[test]
    fn a_codex_that_was_never_run_is_not_given_a_home() {
        let r = repo();
        record(Some("codex"), &r.home, &[], &r.worktree);
        assert!(!r.home.join(".codex").exists());
    }

    #[test]
    fn codex_home_from_the_launch_environment_wins() {
        let r = repo();
        let custom = r.home.join("alt");
        std::fs::create_dir_all(&custom).unwrap();
        let env = vec![(
            "CODEX_HOME".to_string(),
            custom.to_string_lossy().into_owned(),
        )];
        record(Some("codex"), &r.home, &env, &r.worktree);
        assert!(custom.join("config.toml").exists());
        assert!(!r.home.join(".codex").exists());
    }

    #[test]
    fn copilot_gets_the_worktree_in_trusted_folders_once() {
        let r = repo();
        let dir = r.home.join(".copilot");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            r#"{"model":"m","trustedFolders":["/a"]}"#,
        )
        .unwrap();
        record(Some("copilot"), &r.home, &[], &r.worktree);
        record(Some("copilot"), &r.home, &[], &r.worktree);
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap())
                .unwrap();
        assert_eq!(doc["model"], "m");
        assert_eq!(
            doc["trustedFolders"],
            serde_json::json!(["/a", r.worktree.to_string_lossy()])
        );
    }

    #[test]
    fn a_copilot_file_with_comments_is_left_alone() {
        let r = repo();
        let dir = r.home.join(".copilot");
        std::fs::create_dir_all(&dir).unwrap();
        let text = "// managed by copilot\n{\"model\":\"m\"}\n";
        std::fs::write(dir.join("config.json"), text).unwrap();
        record(Some("copilot"), &r.home, &[], &r.worktree);
        assert_eq!(
            std::fs::read_to_string(dir.join("config.json")).unwrap(),
            text
        );
    }
}
