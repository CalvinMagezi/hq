//! The branch a folder is on and how far it is from its upstream, for the sidebar. Reads only what
//! git already knows locally: it never fetches, so a count is as fresh as the last fetch.

use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const GIT_TIMEOUT: Duration = Duration::from_secs(3);
/// A checkout of a large repository takes a while; killing git halfway leaves a broken worktree.
const WORKTREE_TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GitInfo {
    /// The branch name, or a short commit id on a detached head. `None` outside a repository.
    pub branch: Option<String>,
    /// Commits here that the upstream lacks.
    pub ahead: u32,
    /// Commits upstream that are not here yet.
    pub behind: u32,
    /// The branch this one follows (`origin/main`), when it follows one.
    pub upstream: Option<String>,
    /// The upstream was deleted (a merged pull request's branch, usually): the counts mean nothing.
    pub gone: bool,
}

/// What git says about `folder`. A folder that is not a repository, or a git that is missing or
/// slow, gives the empty answer rather than an error: the sidebar just shows no branch. A repository
/// with no commit yet has a branch too (`git init` names it before the first commit).
pub fn read(folder: &Path) -> GitInfo {
    // `symbolic-ref` answers on an unborn branch, where `rev-parse --abbrev-ref HEAD` fails.
    let Some(head) = run(folder, &["symbolic-ref", "-q", "HEAD"]) else {
        // A detached head: the short commit id stands in for the name. Not a repository: nothing.
        return match run(folder, &["rev-parse", "--short", "HEAD"]) {
            Some(id) if !id.trim().is_empty() => GitInfo {
                branch: Some(id.trim().to_string()),
                ..GitInfo::default()
            },
            _ => GitInfo::default(),
        };
    };
    let head = head.trim();
    let Some(name) = head.strip_prefix("refs/heads/") else {
        return GitInfo::default();
    };
    let mut info = GitInfo {
        branch: Some(name.to_string()),
        ..GitInfo::default()
    };
    // One call for the upstream's name and how far apart the two are. It is empty for a branch with
    // no upstream and for a branch that has no commit yet.
    let format = "--format=%(upstream:short)%09%(upstream:track,nobracket)";
    if let Some(line) = run(folder, &["for-each-ref", format, head])
        && let Some((upstream, ahead, behind, gone)) = parse_track(line.trim_end_matches('\n'))
    {
        info.upstream = Some(upstream);
        info.ahead = ahead;
        info.behind = behind;
        info.gone = gone;
    }
    info
}

/// Creates a new git worktree on a new branch `branch` from `folder`'s current HEAD at `path`.
/// Uses argv directly so branch names and paths never touch a shell.
pub fn add_worktree(folder: &Path, branch: &str, path: &Path) -> Result<(), String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["worktree", "add", "-b", branch])
        .arg(path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run git: {e}"))?;
    wait_worktree(&mut child)
}

fn wait_worktree(child: &mut std::process::Child) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(read_stderr(child)),
            Ok(None) if started.elapsed() < WORKTREE_TIMEOUT => std::thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("git took too long to create the worktree".to_string());
            }
        }
    }
}

fn read_stderr(child: &mut std::process::Child) -> String {
    let mut err = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut err);
    }
    let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let cleaned = first.trim().trim_start_matches("fatal: ").trim();
    if cleaned.is_empty() {
        "git could not create the worktree".to_string()
    } else {
        cleaned.to_string()
    }
}

/// `origin/main<TAB>ahead 2, behind 3` (either part may be missing, and `gone` replaces both).
fn parse_track(line: &str) -> Option<(String, u32, u32, bool)> {
    let (upstream, track) = line.split_once('\t')?;
    if upstream.is_empty() {
        return None;
    }
    let (mut ahead, mut behind, mut gone) = (0, 0, false);
    for part in track.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if part == "gone" {
            gone = true;
        } else if let Some(n) = part.strip_prefix("ahead ") {
            ahead = n.trim().parse().ok()?;
        } else if let Some(n) = part.strip_prefix("behind ") {
            behind = n.trim().parse().ok()?;
        }
    }
    Some((upstream.to_string(), ahead, behind, gone))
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
    fn the_track_words_become_counts() {
        let some = |u: &str, a, b, g| Some((u.to_string(), a, b, g));
        assert_eq!(
            parse_track("origin/main\tahead 2, behind 29"),
            some("origin/main", 2, 29, false)
        );
        assert_eq!(
            parse_track("origin/main\tbehind 3"),
            some("origin/main", 0, 3, false)
        );
        assert_eq!(
            parse_track("origin/main\tahead 1"),
            some("origin/main", 1, 0, false)
        );
        assert_eq!(
            parse_track("origin/main\t"),
            some("origin/main", 0, 0, false)
        );
        assert_eq!(
            parse_track("origin/topic\tgone"),
            some("origin/topic", 0, 0, true)
        );
        // No upstream, nothing printed, or something unexpected.
        assert_eq!(parse_track("\t"), None);
        assert_eq!(parse_track(""), None);
        assert_eq!(parse_track("origin/main\tahead x"), None);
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
        assert_eq!(info.upstream.as_deref(), Some("origin/main"));
        assert!(!info.gone);
    }

    #[test]
    fn a_repository_with_no_commit_yet_still_has_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "fresh"]);
        let info = read(dir.path());
        assert_eq!(info.branch.as_deref(), Some("fresh"));
        assert_eq!((info.ahead, info.behind), (0, 0));
        assert_eq!(info.upstream, None);
    }

    #[test]
    fn a_detached_head_shows_its_short_commit() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        git(dir.path(), &["commit", "--allow-empty", "-m", "one"]);
        git(dir.path(), &["checkout", "--detach"]);
        let info = read(dir.path());
        let id = info.branch.unwrap();
        assert!(
            id.len() >= 7 && id.chars().all(|c| c.is_ascii_hexdigit()),
            "{id}"
        );
    }

    #[test]
    fn a_branch_whose_upstream_was_deleted_says_so() {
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
        git(&work, &["checkout", "-b", "topic"]);
        git(&work, &["push", "-u", "origin", "topic"]);
        git(
            &origin.parent().unwrap().join("origin.git"),
            &["branch", "-D", "topic"],
        );
        git(&work, &["fetch", "--prune"]);
        let info = read(&work);
        assert_eq!(info.branch.as_deref(), Some("topic"));
        assert_eq!(info.upstream.as_deref(), Some("origin/topic"));
        assert!(info.gone);
        assert_eq!((info.ahead, info.behind), (0, 0));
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
