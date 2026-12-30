//! What the coder changed in a checkout, as data a restart can replay. A checkpoint keeps the
//! content hashes of the tree as cloned (the [`Baseline`]) and, after each coder step, the whole
//! text files that differ from it ([`FilePatch`]). It needs no git history, so it works on the
//! tarball checkouts `github_clone` makes as well as on a real clone.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};

/// Files larger than this are neither hashed nor kept.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// All patch text kept in one checkpoint.
const MAX_PATCH_BYTES: usize = 8 * 1024 * 1024;
/// Folders that are never part of what the coder changed.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".venv", "dist"];

/// Relative path (always `/`) to the SHA-256 of the file as cloned.
pub type Baseline = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FilePatch {
    /// The file now holds exactly `content`.
    Write { path: String, content: String },
    /// The file is gone.
    Delete { path: String },
}

impl FilePatch {
    pub fn path(&self) -> &str {
        match self {
            FilePatch::Write { path, .. } | FilePatch::Delete { path } => path,
        }
    }
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, std::path::PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for e in read.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if t.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(&e.path(), base, out);
            }
        } else if t.is_file()
            && e.metadata()
                .map(|m| m.len() <= MAX_FILE_BYTES)
                .unwrap_or(false)
            && let Ok(rel) = e.path().strip_prefix(base)
        {
            out.push((rel.to_string_lossy().replace('\\', "/"), e.path()));
        }
    }
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Hashes every file of `dir` worth tracking.
pub fn baseline(dir: &Path) -> Baseline {
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files
        .into_iter()
        .filter_map(|(rel, abs)| fs::read(abs).ok().map(|b| (rel, hash(&b))))
        .collect()
}

/// The text files that differ from `base`, and the ones that vanished. A changed file that is not
/// UTF-8 text is left out: a patch is text, and the model edits text.
pub fn diff(dir: &Path, base: &Baseline) -> Vec<FilePatch> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    // `read_dir` order differs per platform; sort so checkpoint patches are deterministic.
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut patches = Vec::new();
    let mut size = 0;
    let mut seen = std::collections::BTreeSet::new();
    for (rel, abs) in files {
        seen.insert(rel.clone());
        let Ok(bytes) = fs::read(&abs) else { continue };
        if base.get(&rel).is_some_and(|h| *h == hash(&bytes)) {
            continue;
        }
        let Ok(content) = String::from_utf8(bytes) else {
            continue;
        };
        size += content.len();
        // Skip, do not stop: a file left unvisited would be recorded below as deleted.
        if size > MAX_PATCH_BYTES {
            size -= content.len();
            continue;
        }
        patches.push(FilePatch::Write { path: rel, content });
    }
    patches.extend(
        base.keys()
            .filter(|p| !seen.contains(*p))
            .map(|p| FilePatch::Delete { path: p.clone() }),
    );
    patches
}

/// A path from a checkpoint is untrusted until it is checked: relative, no `..`, no root.
fn safe(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !path.split('/').any(|p| SKIP_DIRS.contains(&p))
}

/// Replays patches another computer sent onto `dir`. Stricter than [`apply`]: nothing under
/// `.github`, and nothing that is, or passes through, a link. All of them are checked before any
/// is written.
pub fn apply_from_outside(dir: &Path, patches: &[FilePatch]) -> Result<()> {
    for p in patches {
        let path = p.path();
        if !safe(path)
            || path.split('/').any(|part| {
                part.eq_ignore_ascii_case(".github") || part.eq_ignore_ascii_case(".git")
            })
        {
            bail!("the other computer sent a change to a path it may not change: {path}");
        }
        let mut at = dir.to_path_buf();
        for part in Path::new(path).components() {
            at.push(part);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
                bail!("the other computer sent a change through a link: {path}");
            }
        }
    }
    apply(dir, patches)
}

/// Replays `patches` onto `dir`.
pub fn apply(dir: &Path, patches: &[FilePatch]) -> Result<()> {
    for p in patches {
        if !safe(p.path()) {
            bail!(
                "the checkpoint names a path outside the checkout: {}",
                p.path()
            );
        }
        let target = dir.join(p.path());
        match p {
            FilePatch::Write { content, .. } => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&target, content)?;
            }
            FilePatch::Delete { .. } => {
                if target.is_file() {
                    fs::remove_file(&target)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_adds_and_deletes_are_found_and_replay_onto_a_fresh_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        for d in [&a, &b] {
            fs::create_dir_all(d.join("src")).unwrap();
            fs::create_dir_all(d.join(".git")).unwrap();
            fs::write(d.join("src/lib.rs"), "fn a() {}\n").unwrap();
            fs::write(d.join("gone.txt"), "bye\n").unwrap();
            fs::write(d.join("same.txt"), "same\n").unwrap();
            fs::write(d.join(".git/HEAD"), "ref\n").unwrap();
        }
        let base = baseline(&a);
        assert!(base.contains_key("src/lib.rs") && !base.keys().any(|k| k.starts_with(".git")));

        fs::write(a.join("src/lib.rs"), "fn a() { 1 }\n").unwrap();
        fs::write(a.join("src/new.rs"), "fn n() {}\n").unwrap();
        fs::remove_file(a.join("gone.txt")).unwrap();
        fs::write(a.join(".git/HEAD"), "changed\n").unwrap();
        fs::write(a.join("blob.bin"), [0xff, 0xfe, 0x00]).unwrap();

        let patches = diff(&a, &base);
        let paths: Vec<_> = patches.iter().map(FilePatch::path).collect();
        assert_eq!(paths, vec!["src/lib.rs", "src/new.rs", "gone.txt"]);

        apply(&b, &patches).unwrap();
        assert_eq!(
            fs::read_to_string(b.join("src/lib.rs")).unwrap(),
            "fn a() { 1 }\n"
        );
        assert_eq!(
            fs::read_to_string(b.join("src/new.rs")).unwrap(),
            "fn n() {}\n"
        );
        assert!(!b.join("gone.txt").exists());
        assert!(diff(&a, &baseline(&a)).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_patch_from_another_computer_cannot_use_a_link_or_touch_workflows() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, outside) = (tmp.path().join("checkout"), tmp.path().join("outside"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        let write = |path: &str| FilePatch::Write {
            path: path.into(),
            content: "x".into(),
        };
        for bad in ["link/a", ".github/workflows/ci.yml", ".GitHub/x", "../x"] {
            let both = [write("fine.txt"), write(bad)];
            assert!(apply_from_outside(&dir, &both).is_err(), "{bad}");
            assert!(!dir.join("fine.txt").exists(), "nothing is written: {bad}");
        }
        assert!(!outside.join("a").exists());
        apply_from_outside(&dir, &[write("fine.txt")]).unwrap();
    }

    #[test]
    fn a_patch_cannot_leave_the_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["../x", "/etc/passwd", "a/../../x", "", ".git/config"] {
            let p = FilePatch::Write {
                path: bad.into(),
                content: "x".into(),
            };
            assert!(apply(tmp.path(), &[p]).is_err(), "{bad}");
        }
    }
}
