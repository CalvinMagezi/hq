//! Opening a new desk on a floor: validating the branch name, choosing a worktree folder beside
//! the repository, creating the worktree from HEAD, and building the agent's argv without a shell.

use super::git;
use crate::helpers::{self, Found, Group, SPECS};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Folder beside a repository where its desk worktrees live (`<repo>/../.hq-desks/<repo>/<branch>`).
pub const DESKS_DIR: &str = ".hq-desks";

const FORBIDDEN_BRANCH_CHARS: &[char] = &['~', '^', ':', '?', '*', '[', '\\'];

/// A coding agent installed on this computer, offered in the New desk dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledAgent {
    pub id: String,
    pub name: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DeskError {
    #[error("branch name is not valid: {0}")]
    InvalidBranch(&'static str),
    #[error("describe the job before starting the helper")]
    EmptyJob,
    #[error("unknown coding agent: {0}")]
    UnknownAgent(String),
    #[error("{0} is not installed on this computer")]
    AgentNotFound(String),
    #[error("{0} is in a folder anyone can write to, so HQ will not run it")]
    AgentUnsafe(String),
    #[error("could not place a worktree beside this folder")]
    NoParentFolder,
    #[error("a helper already works at {0}")]
    PathExists(PathBuf),
    #[error("could not create the helpers folder: {0}")]
    CreateDir(String),
    #[error("{0}")]
    Git(String),
}

/// Every coding helper from `helpers::SPECS` that is safely installed in `dirs`.
pub fn installed_agents(dirs: &[PathBuf]) -> Vec<InstalledAgent> {
    SPECS
        .iter()
        .filter(|s| s.group == Group::Coding && !s.program.is_empty())
        .filter(|s| matches!(helpers::locate(s.program, dirs), Found::At(_)))
        .map(|s| InstalledAgent {
            id: s.id.to_string(),
            name: s.name.to_string(),
        })
        .collect()
}

/// Checks that `branch` is a safe git branch name (no option injection, path traversal, or
/// forbidden ref characters).
pub fn validate_branch(branch: &str) -> Result<(), DeskError> {
    if branch.is_empty() {
        return Err(DeskError::InvalidBranch("enter a branch name"));
    }
    if branch.starts_with('-') {
        return Err(DeskError::InvalidBranch("cannot start with a dash"));
    }
    if branch.contains("..") {
        return Err(DeskError::InvalidBranch("cannot contain '..'"));
    }
    if branch.ends_with(".lock") {
        return Err(DeskError::InvalidBranch("cannot end with '.lock'"));
    }
    if branch.starts_with('/')
        || branch.ends_with('/')
        || branch.contains("//")
        || branch.starts_with('.')
        || branch.ends_with('.')
        || branch == "@"
        || branch.contains("@{")
    {
        return Err(DeskError::InvalidBranch(
            "use letters, numbers, dashes or slashes",
        ));
    }
    for ch in branch.chars() {
        if ch.is_whitespace() || ch.is_control() || FORBIDDEN_BRANCH_CHARS.contains(&ch) {
            return Err(DeskError::InvalidBranch(
                "cannot contain spaces or special git characters",
            ));
        }
    }
    Ok(())
}

/// Where a desk's worktree lives: `<repo>/../.hq-desks/<repo-name>/<branch-with-slashes-as-dashes>`.
pub fn worktree_path(repo: &Path, branch: &str) -> Result<PathBuf, DeskError> {
    validate_branch(branch)?;
    let parent = repo.parent().ok_or(DeskError::NoParentFolder)?;
    let name = repo.file_name().ok_or(DeskError::NoParentFolder)?;
    let safe_branch = branch.replace('/', "-");
    Ok(parent.join(DESKS_DIR).join(name).join(safe_branch))
}

/// Builds `[program_path, job]` for a found coding helper. Never uses a shell.
pub fn agent_argv(agent_id: &str, dirs: &[PathBuf], job: &str) -> Result<Vec<String>, DeskError> {
    let job_trimmed = job.trim();
    if job_trimmed.is_empty() {
        return Err(DeskError::EmptyJob);
    }
    let spec = helpers::find_spec(agent_id)
        .filter(|s| s.group == Group::Coding && !s.program.is_empty())
        .ok_or_else(|| DeskError::UnknownAgent(agent_id.to_string()))?;
    match helpers::locate(spec.program, dirs) {
        Found::At(path) => Ok(vec![
            path.to_string_lossy().into_owned(),
            job_trimmed.to_string(),
        ]),
        Found::Missing => Err(DeskError::AgentNotFound(spec.name.to_string())),
        Found::Unsafe(_) => Err(DeskError::AgentUnsafe(spec.name.to_string())),
    }
}

/// Creates a new git worktree on `branch` at the computed path beside `repo`. Refuses when the
/// destination already exists.
pub fn create_worktree(repo: &Path, branch: &str) -> Result<PathBuf, DeskError> {
    let dest = worktree_path(repo, branch)?;
    // Use symlink_metadata so a broken symlink at `dest` is also refused.
    if dest.symlink_metadata().is_ok() {
        return Err(DeskError::PathExists(dest));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| DeskError::CreateDir(crate::plain::io_words(&e)))?;
    }
    git::add_worktree(repo, branch, &dest).map_err(DeskError::Git)?;
    Ok(dest)
}

/// First non-empty line of the job text, used as the new tab's initial label.
pub fn tab_title(job: &str) -> Option<String> {
    job.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    #[cfg(unix)]
    fn make_executable(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&p, perms).unwrap();
        p
    }

    fn git_run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn valid_branches_pass_and_unsafe_ones_are_rejected() {
        for ok in [
            "hq/fix-login",
            "feat/add_desk",
            "main",
            "release/1.4",
            "a/b/c",
        ] {
            assert_eq!(validate_branch(ok), Ok(()), "expected valid: {ok}");
        }
        let bad = [
            "",
            "-flag",
            "hq/../escape",
            "a..b",
            "with space",
            "with\ttab",
            "with\nnewline",
            "ctrl\x07bell",
            "tilde~1",
            "caret^2",
            "colon:ref",
            "quest?mark",
            "glob*star",
            "bracket[0]",
            "back\\slash",
            "branch.lock",
            "/leading-slash",
            "trailing-slash/",
            "double//slash",
            ".leading-dot",
            "trailing-dot.",
            "@",
            "a@{0}",
        ];
        for b in bad {
            assert!(
                matches!(validate_branch(b), Err(DeskError::InvalidBranch(_))),
                "expected invalid: {b:?}"
            );
        }
    }

    #[test]
    fn worktree_path_places_desks_beside_the_repo_with_dashes() {
        let repo = Path::new("/tmp/workspace/sample-repo");
        let got = worktree_path(repo, "hq/login-empty-next").unwrap();
        assert_eq!(
            got,
            PathBuf::from("/tmp/workspace/.hq-desks/sample-repo/hq-login-empty-next")
        );
    }

    #[test]
    fn argv_is_built_for_every_coding_helper_with_job_as_single_arg() {
        let bin = crate::chooser::private_test_dir();
        let dirs = vec![bin.path().to_path_buf()];
        let coding_specs: Vec<_> = SPECS
            .iter()
            .filter(|s| s.group == Group::Coding && !s.program.is_empty())
            .collect();
        for spec in &coding_specs {
            let exe = make_executable(bin.path(), spec.program);
            let job = "Fix login; $(rm -rf /)";
            let argv = agent_argv(spec.id, &dirs, job).unwrap();
            assert_eq!(
                argv,
                vec![exe.to_string_lossy().into_owned(), job.to_string()]
            );
        }
        let found = installed_agents(&dirs);
        assert_eq!(found.len(), coding_specs.len());
    }

    #[test]
    fn argv_rejects_empty_job_and_missing_or_unknown_agent() {
        let bin = crate::chooser::private_test_dir();
        let dirs = vec![bin.path().to_path_buf()];
        make_executable(bin.path(), "claude");
        assert_eq!(
            agent_argv("claude-code", &dirs, "   "),
            Err(DeskError::EmptyJob)
        );
        assert_eq!(
            agent_argv("codex", &dirs, "fix tests"),
            Err(DeskError::AgentNotFound("Codex".into()))
        );
        assert_eq!(
            agent_argv("no-such-agent", &dirs, "fix tests"),
            Err(DeskError::UnknownAgent("no-such-agent".into()))
        );
    }

    #[test]
    fn create_worktree_creates_a_real_worktree_and_refuses_existing_path() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("sample-repo");
        std::fs::create_dir_all(&repo).unwrap();
        git_run(&repo, &["init", "-b", "main"]);
        git_run(&repo, &["commit", "--allow-empty", "-m", "init"]);

        let dest = create_worktree(&repo, "hq/login-fix").unwrap();
        assert_eq!(
            dest,
            root.path()
                .join(DESKS_DIR)
                .join("sample-repo")
                .join("hq-login-fix")
        );
        assert!(dest.is_dir());
        assert_eq!(git::read(&dest).branch.as_deref(), Some("hq/login-fix"));

        // Second attempt at the same branch refuses because the path exists.
        assert_eq!(
            create_worktree(&repo, "hq/login-fix"),
            Err(DeskError::PathExists(dest))
        );
    }
}
