//! A picture of the working tree: every file git does not ignore, as a tree object, made with a
//! private copy of the index so the repository's own index, branch and files are untouched.
//!
//! It holds what is on the disk, byte for byte. Git may have been told to overlook a file
//! (`skip-worktree`, `assume-unchanged`: how people keep a local version of a shared file), or to
//! convert one (line endings, a filter such as Git LFS), and would then record something else
//! than the file a command is about to change. Neither holds in here.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use hq_core::restore_point::{MAX_FILE_BYTES, MAX_UNTRACKED_BYTES};

use super::{Repo, error, git, refuse};
use crate::proto::ErrorBody;

/// Settings under which git leaves out or converts what is on the disk.
const AS_IT_IS: [&str; 6] = [
    "-c",
    "core.sparseCheckout=false",
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.attributesFile=/dev/null",
];

/// One picture: the tree, where the branch stood, and what it was called.
pub(super) struct Picture {
    pub tree: String,
    pub head: Option<String>,
    pub branch: Option<String>,
}

/// The picture before a command. Refused where it would hold more than the host keeps.
pub(super) fn first(repo: &Repo) -> Result<Picture, ErrorBody> {
    take(repo, None)
}

/// The picture after it. Files in the first (`tree`) are in this one if they are still there, even
/// when the command told git to ignore them.
pub(super) fn second(repo: &Repo, tree: &str) -> Result<Picture, ErrorBody> {
    take(repo, Some(tree))
}

fn failed() -> ErrorBody {
    error(
        "restore_failed",
        "git could not take a picture of the folder",
    )
}

fn take(repo: &Repo, before: Option<&str>) -> Result<Picture, ErrorBody> {
    let scratch = tempfile::tempdir().map_err(|_| failed())?;
    let index = scratch.path().join("index");
    // Start from the repository's own index (a copy) so only changed files are read again.
    if let Some(real) = git::text(
        &repo.dir,
        &[],
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    ) {
        let _ = std::fs::copy(real, &index);
    }
    let index = index.to_string_lossy().into_owned();
    // The attributes of an empty tree, so no `.gitattributes` in the folder counts.
    let empty = git::text(&repo.dir, &[], &["hash-object", "-t", "tree", "/dev/null"]);
    let mut env = vec![("GIT_INDEX_FILE", index.as_str())];
    env.extend(empty.as_deref().map(|e| ("GIT_ATTR_SOURCE", e)));
    let top = repo.top.as_path();
    if let Some(tree) = before {
        // With `-m`, what the index knows of an unchanged file is kept, so it is not read again.
        let kept = git::ok(top, &env, &["read-tree", "-m", tree])
            || git::ok(top, &env, &["read-tree", tree]);
        kept.then_some(()).ok_or_else(failed)?;
    }
    let again = not_as_on_disk(top, &env).ok_or_else(failed)?;
    if before.is_none() {
        fits(top, &again)?;
    }
    if !again.is_empty() {
        let there = again.iter().filter(|p| on_disk(top, p).is_some());
        let forgotten = git::feed(
            top,
            &env,
            &["update-index", "-z", "--force-remove", "--stdin"],
            listed(&again),
        );
        let read = forgotten
            && git::feed(
                top,
                &env,
                &with_settings(&["update-index", "--add", "-z", "--stdin"]),
                listed(there),
            );
        read.then_some(()).ok_or_else(failed)?;
    }
    if !git::ok(top, &env, &with_settings(&["add", "-A"])) {
        // Git stops at a repository in the folder with no commit yet. No picture holds any of
        // those, and a command nobody approved is closed off from them (`guard::not_kept`).
        add_but_nested(top, &env).then_some(()).ok_or_else(failed)?;
    }
    Ok(Picture {
        tree: git::text(&repo.dir, &env, &["write-tree"]).ok_or_else(failed)?,
        head: git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", "HEAD"]),
        branch: git::text(&repo.dir, &[], &["symbolic-ref", "-q", "HEAD"]),
    })
}

fn with_settings<'a>(args: &[&'a str]) -> Vec<&'a str> {
    AS_IT_IS.iter().chain(args).copied().collect()
}

type Name = Vec<u8>;

fn listed<'a>(names: impl IntoIterator<Item = &'a Name>) -> Vec<u8> {
    names
        .into_iter()
        .flat_map(|n| n.iter().copied().chain([0]))
        .collect()
}

/// The size of the file or link `name` below `top`, when there is one, not through a link.
fn on_disk(top: &Path, name: &[u8]) -> Option<u64> {
    let rel = Path::new(OsStr::from_bytes(name));
    if super::undo::through_a_link(top, rel) {
        return None;
    }
    let md = std::fs::symlink_metadata(top.join(rel)).ok()?;
    (md.is_file() || md.file_type().is_symlink()).then_some(md.len())
}

/// The files whose entry in the index says nothing about the file on the disk: git was told to
/// overlook them, or what it keeps of them is another size (converted, or simply changed).
fn not_as_on_disk(top: &Path, env: &[(&str, &str)]) -> Option<BTreeSet<Name>> {
    let mut found = BTreeSet::new();
    let tagged = git::bytes(top, env, &["ls-files", "-v", "-z"], git::LIST_LIMIT)?;
    for line in tagged.split(|b| *b == 0) {
        if let [tag, b' ', name @ ..] = line
            && (*tag == b'S' || tag.is_ascii_lowercase())
        {
            found.insert(name.to_vec());
        }
    }
    // A git too old to say the sizes converts as it always did.
    let sized = git::bytes(
        top,
        env,
        &["ls-files", "-z", "--format=%(objectsize) %(path)"],
        git::LIST_LIMIT,
    )
    .unwrap_or_default();
    for line in sized.split(|b| *b == 0) {
        let Some(at) = line.iter().position(|b| *b == b' ') else {
            continue;
        };
        let (size, name) = (&line[..at], &line[at + 1..]);
        let size: Option<u64> = std::str::from_utf8(size).ok().and_then(|s| s.parse().ok());
        if let Some(size) = size
            && on_disk(top, name).is_some_and(|now| now != size)
        {
            found.insert(name.to_vec());
        }
    }
    Some(found)
}

/// Refuses when the files to be read again are more than a restore point keeps.
fn fits(top: &Path, names: &BTreeSet<Name>) -> Result<(), ErrorBody> {
    let mut total = 0u64;
    for name in names {
        let size = on_disk(top, name).unwrap_or(0);
        total += size;
        if size > MAX_FILE_BYTES {
            return Err(refuse(format!(
                "{} is larger than a restore point holds",
                String::from_utf8_lossy(name)
            )));
        }
        if total > MAX_UNTRACKED_BYTES {
            return Err(refuse(
                "there are more new and changed files than a restore point holds",
            ));
        }
    }
    Ok(())
}

fn add_but_nested(top: &Path, env: &[(&str, &str)]) -> bool {
    let list = ["ls-files", "-o", "--exclude-standard", "-z"];
    let Some(new) = git::bytes(top, env, &list, git::LIST_LIMIT) else {
        return false;
    };
    let mut specs = b".\0".to_vec();
    for nested in new.split(|b| *b == 0) {
        if let [name @ .., b'/'] = nested {
            specs.extend(b":(exclude,top,literal)");
            specs.extend(name);
            specs.push(0);
        }
    }
    let add = ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"];
    git::feed(top, env, &with_settings(&add), specs)
}
