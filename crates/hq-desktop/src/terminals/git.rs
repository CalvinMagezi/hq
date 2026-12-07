//! The branch a folder is on and how far it is from its upstream, for the sidebar. Reads only what
//! git already knows locally: it never fetches, so a count is as fresh as the last fetch.

use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const GIT_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GitInfo {
    /// The branch name, or a short commit id on a detached head. `None` outside a repository.
    pub branch: Option<String>,
    /// Commits here that the upstream lacks.
    pub ahead: u32,
    /// Commits upstream that are not here yet.
    pub behind: u32,
}

/// What git says about `folder`. A folder that is not a repository, or a git that is missing or
/// slow, gives the empty answer rather than an error: the sidebar just shows no branch.
pub fn read(folder: &Path) -> GitInfo {
    let Some(head) = run(folder, &["rev-parse", "--abbrev-ref", "HEAD"]) else {
        return GitInfo::default();
    };
    let branch = match head.trim() {
        "" => return GitInfo::default(),
        "HEAD" => run(folder, &["rev-parse", "--short", "HEAD"]).map(|s| s.trim().to_string()),
        name => Some(name.to_string()),
    };
    let (behind, ahead) = run(
        folder,
        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
    )
    .and_then(|out| parse_counts(&out))
    .unwrap_or((0, 0));
    GitInfo {
        branch,
        ahead,
        behind,
    }
}

/// `git rev-list --left-right --count` prints `<left>\t<right>`.
fn parse_counts(out: &str) -> Option<(u32, u32)> {
    let mut parts = out.split_whitespace();
    let left = parts.next()?.parse().ok()?;
    let right = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((left, right))
}

fn run(folder: &Path, args: &[&str]) -> Option<String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return Some(out);
            }
            Ok(None) if started.elapsed() < GIT_TIMEOUT => std::thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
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
    fn counts_parse_only_two_numbers() {
        assert_eq!(parse_counts("29\t1\n"), Some((29, 1)));
        assert_eq!(parse_counts("0 0"), Some((0, 0)));
        assert_eq!(parse_counts("1"), None);
        assert_eq!(parse_counts("1 2 3"), None);
        assert_eq!(parse_counts("a b"), None);
    }

    #[test]
    fn a_plain_folder_has_no_branch() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), GitInfo::default());
    }

    #[test]
    fn a_repository_reports_its_branch_and_its_distance_from_upstream() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin.git");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(dir.path(), &["init", "--bare", "-b", "main", "origin.git"]);
        git(&work, &["init", "-b", "main"]);
        git(&work, &["commit", "--allow-empty", "-m", "one"]);
        let remote = origin.to_str().unwrap().to_string();
        git(&work, &["remote", "add", "origin", &remote]);
        git(&work, &["push", "-u", "origin", "main"]);
        git(&work, &["commit", "--allow-empty", "-m", "two"]);
        git(&work, &["commit", "--allow-empty", "-m", "three"]);
        let info = read(&work);
        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!((info.ahead, info.behind), (2, 0));
    }

    #[test]
    fn a_branch_with_no_upstream_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "topic"]);
        git(dir.path(), &["commit", "--allow-empty", "-m", "one"]);
        let info = read(dir.path());
        assert_eq!(info.branch.as_deref(), Some("topic"));
        assert_eq!((info.ahead, info.behind), (0, 0));
    }
}
