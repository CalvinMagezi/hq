//! The branch a folder is on and how far it is from its upstream, for the sidebar. Reads only what
//! git already knows locally: it never fetches, so a count is as fresh as the last fetch.

use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const GIT_TIMEOUT: Duration = Duration::from_secs(3);
/// A checkout of a large repository takes a while; killing git halfway leaves a broken worktree.
const WORKTREE_TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(10);
/// Most uncommitted paths reported for one desk, keeping the dialog fast in large repos.
pub const MAX_CHANGES: usize = 200;
/// Cap on bytes read from a single git invocation so a huge repo cannot exhaust memory.
const MAX_GIT_OUTPUT: u64 = 4 * 1024 * 1024;
/// Untracked files larger than this are listed without counting lines.
const MAX_UNTRACKED_BYTES: u64 = 1024 * 1024;
/// Matches git's own binary-file check window (first 8000 bytes scanned for a NUL byte).
const BINARY_CHECK_BYTES: usize = 8000;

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

/// One uncommitted file in a desk's folder, with line counts when available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    /// Lines added, or `None` for binary files and directories.
    pub added: Option<u64>,
    /// Lines removed, or `None` for binary files and directories.
    pub removed: Option<u64>,
    pub untracked: bool,
}

/// Uncommitted files in a desk's folder, capped at `MAX_CHANGES`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeskChanges {
    pub files: Vec<FileChange>,
    /// True when the folder had more than `MAX_CHANGES` uncommitted paths.
    pub truncated: bool,
    /// Total uncommitted paths before capping at `MAX_CHANGES`.
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusEntry {
    path: String,
    untracked: bool,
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

/// Git in `folder`, where a coding agent may have written the repository's own configuration, with
/// every program that configuration can name switched off (`hq_host::hardened_git`): the app runs
/// outside the agent's sandbox, so it must not run what the agent wrote. An error when the
/// configuration cannot be read; then nothing runs.
#[cfg(unix)]
fn git(folder: &Path) -> Result<Command, String> {
    hq_host::hardened_git(folder).ok_or_else(|| "git could not read this folder's settings".into())
}

#[cfg(not(unix))]
fn git(folder: &Path) -> Result<Command, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(folder);
    Ok(cmd)
}

/// Creates a new git worktree on a new branch `branch` from `folder`'s current HEAD at `path`.
/// Uses argv directly so branch names and paths never touch a shell.
pub fn add_worktree(folder: &Path, branch: &str, path: &Path) -> Result<(), String> {
    let mut child = git(folder)?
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

/// Uncommitted tracked and untracked files in `folder`, capped at `MAX_CHANGES`.
pub fn changes(folder: &Path) -> Result<Vec<FileChange>, String> {
    read_changes(folder).map(|c| c.files)
}

/// Uncommitted tracked and untracked files in `folder`, with truncation metadata.
pub fn read_changes(folder: &Path) -> Result<DeskChanges, String> {
    let status = run_bytes(folder, &["status", "--porcelain=v1", "-z"])?;
    let mut entries = parse_porcelain(&status);
    let total = entries.len();
    let truncated = total > MAX_CHANGES;
    entries.truncate(MAX_CHANGES);
    if entries.is_empty() {
        return Ok(DeskChanges {
            files: Vec::new(),
            truncated: false,
            total: 0,
        });
    }
    // Unborn branches have no HEAD commit yet, so fall back to staged diff counts.
    let diff = run_bytes(
        folder,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--numstat",
            "-z",
            "HEAD",
        ],
    )
    .or_else(|_| {
        run_bytes(
            folder,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--cached",
                "--numstat",
                "-z",
            ],
        )
    })
    .unwrap_or_default();
    let numstat = parse_numstat(&diff);
    let files = entries
        .into_iter()
        .map(|entry| build_change(folder, entry, &numstat))
        .collect();
    Ok(DeskChanges {
        files,
        truncated,
        total,
    })
}

fn build_change(
    folder: &Path,
    entry: StatusEntry,
    numstat: &BTreeMap<String, (Option<u64>, Option<u64>)>,
) -> FileChange {
    let (added, removed) = if entry.untracked {
        count_untracked_lines(&folder.join(&entry.path))
    } else {
        numstat.get(&entry.path).copied().unwrap_or((None, None))
    };
    FileChange {
        path: entry.path,
        added,
        removed,
        untracked: entry.untracked,
    }
}

/// Parses `git status --porcelain=v1 -z` into paths and untracked flags.
fn parse_porcelain(bytes: &[u8]) -> Vec<StatusEntry> {
    let mut out = Vec::new();
    let mut parts = bytes.split(|&b| b == 0);
    while let Some(entry) = parts.next() {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let (x, y) = (entry[0], entry[1]);
        if x == b'!' && y == b'!' {
            continue;
        }
        // Renames and copies emit the original path as the next NUL-delimited record.
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            let _ = parts.next();
        }
        out.push(StatusEntry {
            path: String::from_utf8_lossy(&entry[3..]).into_owned(),
            untracked: x == b'?' && y == b'?',
        });
    }
    out
}

/// Parses `git diff --numstat -z` into `(added, removed)` line counts per path.
fn parse_numstat(bytes: &[u8]) -> BTreeMap<String, (Option<u64>, Option<u64>)> {
    let mut out = BTreeMap::new();
    let mut parts = bytes.split(|&b| b == 0);
    while let Some(entry) = parts.next() {
        if entry.is_empty() {
            continue;
        }
        let Some((added, removed, rest)) = split_numstat_fields(entry) else {
            continue;
        };
        let path_bytes = if rest.is_empty() {
            // In `-z` mode a rename has an empty path field followed by old and new paths.
            let _old = parts.next();
            match parts.next() {
                Some(new) if !new.is_empty() => new,
                _ => continue,
            }
        } else {
            rest
        };
        let path = String::from_utf8_lossy(path_bytes).into_owned();
        out.insert(path, (parse_count(added), parse_count(removed)));
    }
    out
}

fn split_numstat_fields(entry: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let first = entry.iter().position(|&b| b == b'\t')?;
    let after_first = &entry[first + 1..];
    let second = after_first.iter().position(|&b| b == b'\t')?;
    Some((
        &entry[..first],
        &after_first[..second],
        &after_first[second + 1..],
    ))
}

fn parse_count(field: &[u8]) -> Option<u64> {
    if field == b"-" {
        return None;
    }
    std::str::from_utf8(field).ok()?.parse().ok()
}

fn count_untracked_lines(path: &Path) -> (Option<u64>, Option<u64>) {
    // symlink_metadata avoids following links or blocking on special files.
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (None, None);
    };
    if !meta.is_file() || meta.len() > MAX_UNTRACKED_BYTES {
        return (None, None);
    }
    let Ok(bytes) = std::fs::read(path) else {
        return (None, None);
    };
    let sample = &bytes[..bytes.len().min(BINARY_CHECK_BYTES)];
    if sample.contains(&0) {
        return (None, None);
    }
    (Some(count_lines(&bytes)), Some(0))
}

fn count_lines(bytes: &[u8]) -> u64 {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count() as u64;
    newlines + u64::from(!bytes.ends_with(b"\n"))
}

fn run(folder: &Path, args: &[&str]) -> Option<String> {
    let bytes = run_bytes(folder, args).ok()?;
    String::from_utf8(bytes).ok()
}

fn run_bytes(folder: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = git(folder)?
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run git: {e}"))?;
    // Drain stdout on a worker thread so output larger than the pipe buffer cannot deadlock try_wait.
    let stdout = child.stdout.take().ok_or("git had no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(MAX_GIT_OUTPUT).read_to_end(&mut buf);
        buf
    });
    let status = wait_bounded(&mut child)?;
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        return Err("git exited with an error".to_string());
    }
    Ok(out)
}

fn wait_bounded(child: &mut std::process::Child) -> Result<std::process::ExitStatus, String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < GIT_TIMEOUT => std::thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("git timed out".to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app reads folders that agents write in, so nothing a repository's settings name may run
    /// when it looks at the changes or starts a new desk.
    #[cfg(unix)]
    #[test]
    fn nothing_the_repository_names_runs_when_the_app_looks_at_it() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        setup(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        std::fs::write(work.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
        setup(&work, &["add", "."]);
        setup(&work, &["commit", "-q", "-m", "one"]);

        let ran = dir.path().join("ran");
        let script = dir.path().join("script.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho x >> '{}'\ncat 2>/dev/null\n",
                ran.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let named = script.to_string_lossy().into_owned();
        for key in [
            "core.fsmonitor",
            "filter.x.clean",
            "filter.x.smudge",
            "diff.x.command",
            "diff.x.textconv",
        ] {
            setup(&work, &["config", key, &named]);
        }
        std::fs::copy(&script, work.join(".git/hooks/post-checkout")).unwrap();
        std::fs::write(work.join("a.txt"), "one\ntwo\n").unwrap();

        let seen = read_changes(&work).unwrap();
        assert_eq!(seen.total, 1);
        assert_eq!(seen.files[0].added, Some(1));
        assert_eq!(read(&work).branch.as_deref(), Some("main"));
        add_worktree(&work, "desk", &dir.path().join("desk")).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("desk/a.txt")).unwrap(),
            "one\n"
        );
        assert!(!ran.exists(), "a program the repository named was run");
    }

    fn setup(dir: &Path, args: &[&str]) {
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
        setup(dir.path(), &["init", "--bare", "-b", "main", "origin.git"]);
        setup(&work, &["init", "-b", "main"]);
        setup(&work, &["commit", "--allow-empty", "-m", "one"]);
        let remote = origin.to_str().unwrap().to_string();
        setup(&work, &["remote", "add", "origin", &remote]);
        setup(&work, &["push", "-u", "origin", "main"]);
        setup(&work, &["commit", "--allow-empty", "-m", "two"]);
        setup(&work, &["commit", "--allow-empty", "-m", "three"]);
        let info = read(&work);
        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!((info.ahead, info.behind), (2, 0));
        assert_eq!(info.upstream.as_deref(), Some("origin/main"));
        assert!(!info.gone);
    }

    #[test]
    fn a_repository_with_no_commit_yet_still_has_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), &["init", "-b", "fresh"]);
        let info = read(dir.path());
        assert_eq!(info.branch.as_deref(), Some("fresh"));
        assert_eq!((info.ahead, info.behind), (0, 0));
        assert_eq!(info.upstream, None);
    }

    #[test]
    fn a_detached_head_shows_its_short_commit() {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), &["init", "-b", "main"]);
        setup(dir.path(), &["commit", "--allow-empty", "-m", "one"]);
        setup(dir.path(), &["checkout", "--detach"]);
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
        setup(dir.path(), &["init", "--bare", "-b", "main", "origin.git"]);
        setup(&work, &["init", "-b", "main"]);
        setup(&work, &["commit", "--allow-empty", "-m", "one"]);
        let remote = origin.to_str().unwrap().to_string();
        setup(&work, &["remote", "add", "origin", &remote]);
        setup(&work, &["push", "-u", "origin", "main"]);
        setup(&work, &["checkout", "-b", "topic"]);
        setup(&work, &["push", "-u", "origin", "topic"]);
        setup(
            &origin.parent().unwrap().join("origin.git"),
            &["branch", "-D", "topic"],
        );
        setup(&work, &["fetch", "--prune"]);
        let info = read(&work);
        assert_eq!(info.branch.as_deref(), Some("topic"));
        assert_eq!(info.upstream.as_deref(), Some("origin/topic"));
        assert!(info.gone);
        assert_eq!((info.ahead, info.behind), (0, 0));
    }

    #[test]
    fn a_branch_with_no_upstream_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), &["init", "-b", "topic"]);
        setup(dir.path(), &["commit", "--allow-empty", "-m", "one"]);
        let info = read(dir.path());
        assert_eq!(info.branch.as_deref(), Some("topic"));
        assert_eq!((info.ahead, info.behind), (0, 0));
    }

    #[test]
    fn porcelain_parser_handles_modified_untracked_and_renames() {
        let raw =
            b" M src/auth.rs\0?? tests/login.rs\0R  new name.rs\0old name.rs\0!! ignored.log\0";
        let got = parse_porcelain(raw);
        assert_eq!(
            got,
            vec![
                StatusEntry {
                    path: "src/auth.rs".into(),
                    untracked: false,
                },
                StatusEntry {
                    path: "tests/login.rs".into(),
                    untracked: true,
                },
                StatusEntry {
                    path: "new name.rs".into(),
                    untracked: false,
                },
            ]
        );
    }

    #[test]
    fn numstat_parser_handles_text_binary_and_renames() {
        let raw = b"18\t4\tsrc/auth.rs\x00-\t-\tassets/logo.png\x002\t1\t\x00old.rs\x00new.rs\x00";
        let got = parse_numstat(raw);
        assert_eq!(got.get("src/auth.rs"), Some(&(Some(18), Some(4))));
        assert_eq!(got.get("assets/logo.png"), Some(&(None, None)));
        assert_eq!(got.get("new.rs"), Some(&(Some(2), Some(1))));
        assert!(!got.contains_key("old.rs"));
    }

    #[test]
    fn changes_lists_tracked_untracked_and_binary_files_in_a_real_repo() {
        let dir = tempfile::tempdir().unwrap();
        setup(dir.path(), &["init", "-b", "main"]);
        std::fs::write(dir.path().join("tracked.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.path().join("bin.dat"), b"\x00\x01\x02").unwrap();
        setup(dir.path(), &["add", "tracked.txt", "bin.dat"]);
        setup(dir.path(), &["commit", "-m", "initial"]);

        // Clean repo has no uncommitted changes.
        assert!(changes(dir.path()).unwrap().is_empty());

        // Modify tracked text, modify tracked binary, add untracked text and untracked binary.
        std::fs::write(
            dir.path().join("tracked.txt"),
            "one\nchanged\nthree\nfour\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("bin.dat"), b"\x00\x09\x08\x07").unwrap();
        std::fs::write(dir.path().join("new.txt"), "alpha\nbeta").unwrap();
        std::fs::write(dir.path().join("new.bin"), b"\x00\xff").unwrap();

        let report = read_changes(dir.path()).unwrap();
        assert!(!report.truncated);
        assert_eq!(report.total, 4);
        let by_path: BTreeMap<_, _> = report
            .files
            .into_iter()
            .map(|f| (f.path.clone(), f))
            .collect();
        assert_eq!(
            by_path.get("tracked.txt"),
            Some(&FileChange {
                path: "tracked.txt".into(),
                added: Some(2),
                removed: Some(1),
                untracked: false,
            })
        );
        assert_eq!(
            by_path.get("bin.dat"),
            Some(&FileChange {
                path: "bin.dat".into(),
                added: None,
                removed: None,
                untracked: false,
            })
        );
        assert_eq!(
            by_path.get("new.txt"),
            Some(&FileChange {
                path: "new.txt".into(),
                added: Some(2),
                removed: Some(0),
                untracked: true,
            })
        );
        assert_eq!(
            by_path.get("new.bin"),
            Some(&FileChange {
                path: "new.bin".into(),
                added: None,
                removed: None,
                untracked: true,
            })
        );
    }

    #[test]
    fn changes_errors_outside_a_git_repository() {
        let dir = tempfile::tempdir().unwrap();
        assert!(changes(dir.path()).is_err());
    }
}
