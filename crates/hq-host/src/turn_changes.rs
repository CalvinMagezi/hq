//! What a turn changed in an agent's folder, read from git and not from the agent.
//!
//! An ACP agent reports the files its edit tools touched, which is its own account: edits made by
//! a shell command are missing from it, and an edit that was undone or never took is in it. This
//! looks at the folder instead. A [`Gauge`] takes a picture of the working tree (every file git
//! does not ignore, as a tree object) before a turn and after it, and the difference between the
//! two pictures is what the turn changed. Pictures are made with a private copy of the index, so
//! the repository's own index, branch and files are never touched; the only thing written into
//! the repository is the objects for files that were new or changed, which git prunes on its own.
//!
//! Every git command goes through [`crate::host_git`], so nothing the repository names (a hook,
//! a filter, a diff driver, a signing program) runs. Counts and paths are kept; file content is not.

use crate::host_git;
pub use crate::turn_record::MAX_FILES;
use crate::turn_record::{ChangedFile, TurnChanges};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Most paths in each of the two comparison lists.
const MAX_NAMED: usize = 20;
/// Longest a single git call may take. A folder git cannot picture in this time is left unmeasured.
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
/// Most bytes read back from one git call.
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

/// The folder as it was at one moment.
#[derive(Debug, Clone)]
struct Picture {
    tree: String,
    head: Option<String>,
}

/// Measures turns in one folder. `None` from [`Gauge::new`] means the folder is not in a git work
/// tree, so there is nothing to measure.
pub struct Gauge {
    dir: PathBuf,
    /// Where `dir` sits under `root`, so paths can be given relative to `dir`.
    prefix: PathBuf,
    /// Kept between pictures so git only looks again at files that changed.
    index: tempfile::TempDir,
    before: Option<Picture>,
}

impl Gauge {
    pub fn new(dir: &Path) -> Option<Self> {
        let dir = std::fs::canonicalize(dir).ok()?;
        let root = git_text(
            &dir,
            &[],
            &["rev-parse", "--path-format=absolute", "--show-toplevel"],
        )?;
        let root = std::fs::canonicalize(root).ok()?;
        let prefix = dir.strip_prefix(&root).ok()?.to_path_buf();
        let index = tempfile::tempdir().ok()?;
        // Start from the repository's own index (a copy), so the first picture does not hash
        // every tracked file again.
        if let Some(real) = git_text(
            &dir,
            &[],
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        ) {
            let _ = std::fs::copy(real, index.path().join("index"));
        }
        Some(Self {
            dir,
            prefix,
            index,
            before: None,
        })
    }

    /// Takes the picture a turn is measured against. Called before the first turn.
    pub fn start(&mut self) {
        self.before = self.picture();
    }

    /// Takes a picture now and says what changed since the last one, then keeps it as the next
    /// turn's start. `claimed` are the absolute paths the agent's edit tools reported. `None` when
    /// git could not be read or there was no picture to compare with.
    pub fn finish(&mut self, claimed: &[String]) -> Option<TurnChanges> {
        let after = self.picture()?;
        let before = self.before.replace(after.clone())?;
        let mut changes = self.diff(&before, &after)?;
        changes.commits = commits_between(&self.dir, before.head.as_deref(), after.head.as_deref());
        let claims = self.claim_paths(claimed);
        let changed: BTreeSet<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
        changes.claimed_unchanged = claims
            .iter()
            .filter(|c| !changed.contains(c.as_str()) && changes.more == 0)
            .take(MAX_NAMED)
            .cloned()
            .collect();
        changes.unreported = changes
            .files
            .iter()
            .filter(|f| !claims.contains(&f.path))
            .take(MAX_NAMED)
            .map(|f| f.path.clone())
            .collect();
        Some(changes)
    }

    /// Runs git against the private index; the output may be empty.
    fn git(&self, args: &[&str]) -> Option<String> {
        let index = self.index.path().join("index");
        let index = index.to_string_lossy();
        run_git(&self.dir, &[("GIT_INDEX_FILE", index.as_ref())], args)
    }

    fn picture(&self) -> Option<Picture> {
        self.git(&["add", "-A"])?;
        let tree = self.git(&["write-tree"])?.trim().to_string();
        if tree.is_empty() {
            return None;
        }
        let head = git_text(&self.dir, &[], &["rev-parse", "--verify", "-q", "HEAD"]);
        Some(Picture { tree, head })
    }

    fn diff(&self, before: &Picture, after: &Picture) -> Option<TurnChanges> {
        if before.tree == after.tree {
            return Some(TurnChanges::default());
        }
        let list = |mode: &str| {
            run_git(
                &self.dir,
                &[],
                &[
                    "diff-tree",
                    "-r",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    mode,
                    before.tree.as_str(),
                    after.tree.as_str(),
                ],
            )
        };
        let status = list("--name-status")?;
        let numbers = list("--numstat")?;
        let counts = parse_numstat(&numbers);
        let mut files: Vec<ChangedFile> = parse_name_status(&status)
            .into_iter()
            .map(|(status, path)| {
                let (added, removed) = counts.get(&path).copied().unwrap_or((None, None));
                ChangedFile {
                    path: self.relative(&path),
                    status,
                    added,
                    removed,
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let added = files.iter().filter_map(|f| f.added).sum();
        let removed = files.iter().filter_map(|f| f.removed).sum();
        let more = files.len().saturating_sub(MAX_FILES);
        files.truncate(MAX_FILES);
        Some(TurnChanges {
            files,
            more,
            added,
            removed,
            ..TurnChanges::default()
        })
    }

    /// A path from the repository's top folder, as seen from the agent's folder.
    fn relative(&self, from_root: &str) -> String {
        let path = Path::new(from_root);
        match path.strip_prefix(&self.prefix) {
            Ok(inside) => inside.to_string_lossy().into_owned(),
            Err(_) => {
                let up = self.prefix.components().count();
                format!("{}{from_root}", "../".repeat(up))
            }
        }
    }

    /// The reported edits that fall inside the agent's folder, relative to it. A path may be
    /// spelled through a symlink (`/var` for `/private/var`) or no longer exist, so each is tried
    /// as given and through its folder.
    fn claim_paths(&self, claimed: &[String]) -> BTreeSet<String> {
        claimed
            .iter()
            .filter_map(|c| {
                let path = Path::new(c);
                let inside = path
                    .strip_prefix(&self.dir)
                    .ok()
                    .map(Path::to_path_buf)
                    .or_else(|| {
                        let real = std::fs::canonicalize(path).ok().or_else(|| {
                            let parent = std::fs::canonicalize(path.parent()?).ok()?;
                            Some(parent.join(path.file_name()?))
                        })?;
                        real.strip_prefix(&self.dir).ok().map(Path::to_path_buf)
                    })?;
                Some(inside.to_string_lossy().into_owned())
            })
            .collect()
    }
}

fn commits_between(dir: &Path, before: Option<&str>, after: Option<&str>) -> u32 {
    match (before, after) {
        (Some(b), Some(a)) if b != a => {
            git_text(dir, &[], &["rev-list", "--count", &format!("{b}..{a}")])
                .and_then(|n| n.parse().ok())
                .unwrap_or(0)
        }
        (None, Some(_)) => 1,
        _ => 0,
    }
}

/// `(status, path from the repository top)` for each entry of `diff-tree --name-status -z`.
fn parse_name_status(out: &str) -> Vec<(char, String)> {
    let mut parts = out.split('\0').filter(|p| !p.is_empty());
    let mut found = Vec::new();
    while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
        if let Some(letter) = status.chars().next() {
            found.push((letter, path.to_string()));
        }
    }
    found
}

/// Lines added and removed per path from `diff-tree --numstat -z`; `None` for a binary file.
fn parse_numstat(out: &str) -> std::collections::HashMap<String, (Option<u64>, Option<u64>)> {
    out.split('\0')
        .filter_map(|record| {
            let mut cells = record.splitn(3, '\t');
            let (a, r, path) = (cells.next()?, cells.next()?, cells.next()?);
            Some((path.to_string(), (a.parse().ok(), r.parse().ok())))
        })
        .collect()
}

/// A git command's output as one trimmed line of text; `None` on any failure.
fn git_text(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Option<String> {
    let out = run_git(dir, env, args)?;
    let line = out.trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// Output of a hardened git command; `None` when it fails, is too slow or git cannot be made safe.
fn run_git(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Option<String> {
    let mut cmd: Command = host_git::command(dir)?;
    cmd.args(args)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.take(MAX_OUTPUT).read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().ok()?;
                return status
                    .success()
                    .then(|| String::from_utf8_lossy(&bytes).into_owned());
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
