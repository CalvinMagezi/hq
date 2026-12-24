//! What removing a helper's worktree would lose without git ever saying so: the files git
//! ignores. Most of them are made again by a build or an install, so those never keep a checkout.
//! A finished file in an ignored `exports/` or `data/` is somebody's work, and does.
//!
//! What HQ put there itself (`crate::worktree_copy`) is told apart by time: [`mark_ready`] leaves
//! an empty file in the worktree's own git folder once the copies are in, and only what changed
//! after it counts.

use crate::worktree::{WorktreeError, git};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// The empty file in the worktree's git folder that says when it was handed over.
const READY_FILE: &str = "hq-ready";
/// Most names given back; the rest are found by looking in the folder.
const MAX_NAMES: usize = 10;
/// Most files one check looks at. Past it the answer is "something may be there".
const MAX_LOOKED_AT: usize = 200_000;

/// Folders a build, an install, a test run or HQ itself makes again.
const REMADE_DIRS: &[&str] = &[
    ".cache",
    ".gradle",
    ".hq-tmp",
    ".mypy_cache",
    ".next",
    ".nuxt",
    ".nyc_output",
    ".parcel-cache",
    ".pytest_cache",
    ".ruff_cache",
    ".svelte-kit",
    ".tox",
    ".turbo",
    ".venv",
    "DerivedData",
    "Pods",
    "__pycache__",
    "build",
    "coverage",
    "dist",
    "node_modules",
    "playwright-report",
    "target",
    "test-results",
    "venv",
];

/// Files a tool leaves by itself.
const REMADE_FILES: &[&str] = &[
    ".DS_Store",
    ".coverage",
    ".eslintcache",
    ".stylelintcache",
    "next-env.d.ts",
    // Claude Code's own note of what was allowed in this folder.
    "settings.local.json",
];
const REMADE_ENDINGS: &[&str] = &[".pyc", ".pyo", ".tsbuildinfo"];

fn git_folder(path: &Path) -> Option<PathBuf> {
    git(path, &["rev-parse", "--absolute-git-dir"])
        .ok()
        .map(PathBuf::from)
}

/// Notes that the worktree at `path` is ready for its helper. Best effort: without the note, the
/// time the worktree was made is used.
pub(crate) fn mark_ready(path: &Path) {
    if let Some(dir) = git_folder(path) {
        let _ = fs::write(dir.join(READY_FILE), "");
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::symlink_metadata(path).ok()?.modified().ok()
}

/// When the file last changed in this place. An unpacked archive or a `cp -p` gives a new file an
/// old date, so where the system keeps the time of the change itself, that is read too.
#[cfg(unix)]
fn changed_at(meta: &fs::Metadata) -> Option<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    let secs = u64::try_from(meta.ctime()).ok()?;
    let nanos = u32::try_from(meta.ctime_nsec()).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::new(secs, nanos))
}

#[cfg(not(unix))]
fn changed_at(meta: &fs::Metadata) -> Option<SystemTime> {
    meta.created().ok()
}

/// What counts as the helper's: changed after `since`. `exact` is false for a worktree made before
/// HQ left its note, where HQ's own copies are newer than the worktree and only their old
/// modification date tells them apart.
struct Handover {
    since: SystemTime,
    exact: bool,
}

impl Handover {
    fn of(path: &Path) -> Option<Self> {
        let noted = git_folder(path).and_then(|d| modified(&d.join(READY_FILE)));
        match noted {
            Some(since) => Some(Self { since, exact: true }),
            None => modified(&path.join(".git")).map(|since| Self {
                since,
                exact: false,
            }),
        }
    }

    fn is_later(&self, meta: &fs::Metadata) -> bool {
        let written = meta.modified().is_ok_and(|t| t > self.since);
        written || (self.exact && changed_at(meta).is_some_and(|t| t > self.since))
    }
}

fn remade_dir(name: &str, path: &Path) -> bool {
    REMADE_DIRS.contains(&name) || path.join("CACHEDIR.TAG").is_file()
}

fn remade_file(name: &str) -> bool {
    REMADE_FILES.contains(&name) || REMADE_ENDINGS.iter().any(|e| name.ends_with(e))
}

/// Whether `path` is, or holds, a file the helper wrote that nothing makes again.
fn holds_work(path: &Path, handover: &Handover, looked_at: &mut usize) -> bool {
    let mut waiting = vec![path.to_path_buf()];
    while let Some(p) = waiting.pop() {
        *looked_at += 1;
        if *looked_at > MAX_LOOKED_AT {
            return true;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = name.as_deref().unwrap_or_default();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            if remade_dir(name, &p) {
                continue;
            }
            match fs::read_dir(&p) {
                Ok(entries) => waiting.extend(entries.flatten().map(|e| e.path())),
                // A folder that cannot be read cannot be called empty.
                Err(_) => return true,
            }
        } else if meta.is_file() && !remade_file(name) && handover.is_later(&meta) {
            return true;
        }
    }
    false
}

/// The ignored files and folders in the worktree at `path` that hold something its helper wrote
/// and no build makes again, as git names them (a folder ends in `/`), at most ten. Empty for a
/// detached checkout: that is a reviewer's, and what its test runs leave is nobody's work.
pub(crate) fn left_behind(path: &Path) -> Result<Vec<String>, WorktreeError> {
    if git(path, &["symbolic-ref", "--quiet", "HEAD"]).is_err() {
        return Ok(Vec::new());
    }
    let listed = git(
        path,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=normal",
            "--ignored=traditional",
        ],
    )?;
    let Some(handover) = Handover::of(path) else {
        return Ok(Vec::new());
    };
    let mut looked_at = 0;
    let mut names = Vec::new();
    for rel in listed.split('\0').filter_map(|e| e.strip_prefix("!! ")) {
        let inside_remade = Path::new(rel).parent().is_some_and(|p| {
            p.components()
                .any(|c| matches!(c, Component::Normal(n) if REMADE_DIRS.iter().any(|d| n == *d)))
        });
        if !inside_remade && holds_work(&path.join(rel), &handover, &mut looked_at) {
            names.push(rel.to_string());
            if names.len() == MAX_NAMES {
                break;
            }
        }
    }
    Ok(names)
}
