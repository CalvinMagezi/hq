//! What a restore point cannot hold, found before a command runs.
//!
//! A picture holds the files git does not ignore. So a command that is about to delete, move or
//! overwrite something a picture would not hold gets no restore point, and a command that needs
//! one does not run: an ignored file (a build folder, `.env`), a nested repository (its history
//! is not in this one), the repository's own `.git`, or more than the host will keep.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use hq_core::restore_point::{
    MAX_FILE_BYTES, MAX_PATH_BYTES, MAX_PATH_FILES, MAX_PATHS, MAX_UNTRACKED_BYTES,
    MAX_UNTRACKED_FILES,
};

use super::git;

/// Why no restore point can be taken, in words for the owner.
pub(super) type Why = String;

fn plain_relative(word: &str) -> bool {
    !word.is_empty()
        && !word.contains('\0')
        && Path::new(word)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The command's own path words: inside the folder, none the repository itself or its `.git`, none
/// that holds an ignored file, a nested repository or more than the host keeps.
pub(super) fn paths(top: &Path, dir: &Path, words: &[String]) -> Result<(), Why> {
    if words.len() > MAX_PATHS {
        return Err(format!("the command names more than {MAX_PATHS} paths"));
    }
    let git_dir = top.join(".git");
    let (mut files, mut bytes) = (0usize, 0u64);
    for w in words {
        if !plain_relative(w) {
            return Err(format!("'{w}' is not a path inside the folder"));
        }
        let abs = dir.join(w);
        if top.starts_with(&abs) || abs.starts_with(&git_dir) {
            return Err(format!(
                "'{w}' is the repository itself or its history, which no restore point holds"
            ));
        }
        walk(&abs, &mut files, &mut bytes)?;
    }
    if words.is_empty() {
        return Ok(());
    }
    // Ignored files under the paths: not in a picture, so not coming back.
    let mut args = vec!["--literal-pathspecs", "ls-files", "-o", "-i", "-z"];
    args.extend(["--exclude-standard", "--"]);
    args.extend(words.iter().map(String::as_str));
    match git::bytes(dir, &[], &args, git::LIST_LIMIT) {
        Some(out) if out.is_empty() => Ok(()),
        Some(out) => {
            let first =
                String::from_utf8_lossy(out.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
            Err(format!(
                "{first} is ignored by git, so no restore point could bring it back"
            ))
        }
        None => Err("git could not say whether those paths hold ignored files".into()),
    }
}

/// Counts what lies under `path` without following links; refuses a nested repository, a file with
/// another name somewhere else, one too big to hold and a tree bigger than the host keeps.
fn walk(path: &Path, files: &mut usize, bytes: &mut u64) -> Result<(), Why> {
    let Ok(md) = std::fs::symlink_metadata(path) else {
        return Ok(()); // not there yet (a copy's destination)
    };
    if md.file_type().is_symlink() {
        return Ok(());
    }
    if md.is_file() {
        *files += 1;
        *bytes += md.len();
        if md.len() > MAX_FILE_BYTES {
            return Err(format!(
                "{} is larger than a restore point holds",
                path.display()
            ));
        }
        if md.nlink() > 1 {
            return Err(format!(
                "{} is one file under several names, and writing it changes them all",
                path.display()
            ));
        }
    } else if md.is_dir() {
        let Ok(rd) = std::fs::read_dir(path) else {
            return Err(format!("{} cannot be read", path.display()));
        };
        for entry in rd.flatten() {
            if entry.file_name() == ".git" {
                return Err(format!(
                    "{} holds a repository of its own, whose history a restore point does not keep",
                    path.display()
                ));
            }
            walk(&entry.path(), files, bytes)?;
            if *files > MAX_PATH_FILES || *bytes > MAX_PATH_BYTES {
                return Err("those paths hold more than a restore point keeps".into());
            }
        }
    }
    Ok(())
}

/// New files git has not been told about, which a picture will copy into the repository: refuse
/// when there are too many or one is too big, so a point never fills the disk.
pub(super) fn untracked(dir: &Path) -> Result<(), Why> {
    let Some(list) = git::bytes(
        dir,
        &[],
        &["ls-files", "-o", "-m", "-z", "--exclude-standard"],
        git::LIST_LIMIT,
    ) else {
        return Err("git could not list the changed files".into());
    };
    let top = git::text(
        dir,
        &[],
        &["rev-parse", "--path-format=absolute", "--show-toplevel"],
    )
    .map(PathBuf::from)
    .ok_or("git could not name the repository's top folder")?;
    let (mut count, mut total) = (0usize, 0u64);
    for name in list.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        count += 1;
        let name = String::from_utf8_lossy(name).into_owned();
        let size = std::fs::symlink_metadata(top.join(&name)).map_or(0, |m| m.len());
        if size > MAX_FILE_BYTES {
            return Err(format!("{name} is larger than a restore point holds"));
        }
        total += size;
        if count > MAX_UNTRACKED_FILES || total > MAX_UNTRACKED_BYTES {
            return Err("there are more new and changed files than a restore point holds".into());
        }
    }
    Ok(())
}

/// Most paths a command is closed off from one by one.
const MAX_CLOSED: usize = 1_000;

/// What is in `dir` that a picture does not hold: git's own files, what git ignores, and
/// repositories of their own. A command that nobody approved may change the rest of the folder,
/// since all of it can be put back, and none of these.
pub(super) fn not_kept(top: &Path, dir: &Path) -> Result<Vec<PathBuf>, Why> {
    let list = |args: &[&str]| -> Result<Vec<PathBuf>, Why> {
        let out = git::bytes(dir, &[], args, git::LIST_LIMIT)
            .ok_or("git could not say what in this folder it does not keep")?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|n| !n.is_empty())
            .map(|n| PathBuf::from(OsStr::from_bytes(n)))
            .collect())
    };
    let is_dir_entry = |p: &PathBuf| p.as_os_str().as_bytes().ends_with(b"/");
    let ignored = list(&[
        "ls-files",
        "-o",
        "-i",
        "--directory",
        "--exclude-standard",
        "-z",
    ])?;
    // Without `--directory` git lists files, and a folder only where it holds its own repository.
    let nested = list(&["ls-files", "-o", "--exclude-standard", "-z"])?
        .into_iter()
        .filter(is_dir_entry);
    let submodules = list(&["ls-files", "-s", "-z"])?
        .into_iter()
        .filter_map(|line| {
            let line = line.as_os_str().as_bytes();
            let at = line.iter().position(|b| *b == b'\t')?;
            line.starts_with(b"160000 ")
                .then(|| PathBuf::from(OsStr::from_bytes(&line[at + 1..])))
        });
    let mut closed: Vec<PathBuf> = std::iter::once(top.join(".git"))
        .chain(
            ignored
                .into_iter()
                .chain(nested)
                .chain(submodules)
                // Without the slash at its end, which would follow a link.
                .map(|p| dir.join(p).components().collect()),
        )
        // What a link points to is closed anyway, unless it is in the folder and kept itself.
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()))
        .collect();
    closed.sort();
    closed.dedup();
    if closed.len() > MAX_CLOSED {
        return Err(format!(
            "git ignores more than {MAX_CLOSED} separate places in this folder"
        ));
    }
    Ok(closed)
}
