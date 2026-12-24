//! Putting back what a command changed, and only that.
//!
//! The two pictures of a point give the files the command changed, each with the file as it was
//! before and as the command left it. A file goes back only while it still is what the command left
//! (same content, or still missing). Anything changed since is left and named. Nothing is written
//! through a link, into `.git`, or outside the repository's top folder.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use hq_core::restore_point::{Left, MAX_FILE_BYTES, MAX_UNDO_FILES, SCHEMA, Undone, valid_id};

use super::{DONE_PREFIX, REF_PREFIX, Repo, git, point};
use crate::proto::ErrorBody;

const NO_FILE: &str = "000000";

/// One file the command changed.
struct Change {
    path: String,
    old_mode: String,
    new_mode: String,
    old: String,
    new: String,
}

fn changes(repo: &Repo, before: &str, after: &str) -> Result<Vec<Change>, ErrorBody> {
    let out = git::bytes(
        &repo.dir,
        &[],
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--raw",
            before,
            after,
        ],
        git::LIST_LIMIT,
    )
    .ok_or_else(|| super::error("restore_failed", "git could not compare the pictures"))?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let mut parts = text.split('\0').filter(|p| !p.is_empty());
    let mut found = Vec::new();
    while let (Some(head), Some(path)) = (parts.next(), parts.next()) {
        let mut f = head.trim_start_matches(':').split_whitespace();
        let (Some(old_mode), Some(new_mode), Some(old), Some(new)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        found.push(Change {
            path: path.to_string(),
            old_mode: old_mode.to_string(),
            new_mode: new_mode.to_string(),
            old: old.to_string(),
            new: new.to_string(),
        });
    }
    Ok(found)
}

/// A path git named, safe to join to the top folder.
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path).components().all(|c| match c {
            Component::Normal(n) => !n.to_string_lossy().eq_ignore_ascii_case(".git"),
            _ => false,
        })
}

/// A folder on the way to `path` is a link now (a command could have made one), so a write would
/// leave the repository.
pub(super) fn through_a_link(top: &Path, path: &Path) -> bool {
    let mut at = top.to_path_buf();
    let Some(parent) = path.parent() else {
        return false;
    };
    for c in parent.components() {
        at.push(c);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => return true,
            Ok(m) if !m.is_dir() => return true,
            _ => {}
        }
    }
    false
}

fn blob(repo: &Repo, sha: &str) -> Option<Vec<u8>> {
    let size: u64 = git::text(&repo.dir, &[], &["cat-file", "-s", sha])?
        .parse()
        .ok()?;
    if size > MAX_FILE_BYTES {
        return None;
    }
    git::bytes(&repo.dir, &[], &["cat-file", "blob", sha], size)
}

/// Whether the file is what the command left.
fn is_as_left(repo: &Repo, c: &Change, abs: &Path) -> bool {
    let md = std::fs::symlink_metadata(abs);
    if c.new_mode == NO_FILE {
        return matches!(&md, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    }
    let Ok(md) = md else { return false };
    if c.new_mode == "120000" {
        return md.file_type().is_symlink()
            && std::fs::read_link(abs).ok().is_some_and(|t| {
                blob(repo, &c.new).is_some_and(|b| b == t.as_os_str().as_encoded_bytes())
            });
    }
    if !md.is_file() {
        return false;
    }
    let Some(path) = abs.to_str() else {
        return false;
    };
    // A picture holds the bytes on the disk (`picture`). One an older host took, or a git that
    // cannot leave a repository's conversions out, holds the converted ones.
    [
        &["hash-object", "--no-filters", "--", path][..],
        &["hash-object", "--", path][..],
    ]
    .into_iter()
    .any(|args| git::text(&repo.dir, &[], args).is_some_and(|h| h == c.new))
}

fn put_back(repo: &Repo, c: &Change, abs: &Path) -> Result<(), String> {
    let Some(dir) = abs.parent() else {
        return Err("it has no folder".into());
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("its folder could not be made: {e}"))?;
    let body = blob(repo, &c.old).ok_or("the old file could not be read back")?;
    if c.old_mode == "120000" {
        use std::os::unix::ffi::OsStrExt;
        if std::fs::symlink_metadata(abs).is_ok() {
            std::fs::remove_file(abs).map_err(|e| e.to_string())?;
        }
        return std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(&body), abs)
            .map_err(|e| e.to_string());
    }
    let mut tmp = tempfile::Builder::new()
        .prefix(".hq-undo-")
        .tempfile_in(dir)
        .map_err(|e| format!("it could not be written: {e}"))?;
    tmp.write_all(&body).map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        // Git keeps no more of a file's mode than whether it runs. The rest is taken from the file
        // that is there, so one closed to other people stays closed.
        let runs = c.old_mode == "100755";
        let mode = match std::fs::symlink_metadata(abs) {
            Ok(md) if md.is_file() => {
                let now = md.permissions().mode() & 0o777;
                let read = (now & 0o444) >> 2;
                if runs { now | read } else { now & !0o111 }
            }
            _ if runs => 0o755,
            _ => 0o644,
        };
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
    }
    tmp.persist(abs).map_err(|e| e.error.to_string())?;
    Ok(())
}

/// Removes a file the command made, and the folders it leaves empty up to the top folder.
fn remove(top: &Path, abs: &Path) -> Result<(), String> {
    std::fs::remove_file(abs).map_err(|e| e.to_string())?;
    let mut at: Option<&Path> = abs.parent();
    while let Some(dir) = at {
        if dir == top || !dir.starts_with(top) || std::fs::remove_dir(dir).is_err() {
            break;
        }
        at = dir.parent();
    }
    Ok(())
}

/// `host.restore_undo`.
pub(super) fn undo(cwd: &str, id: &str) -> Result<Undone, ErrorBody> {
    if !valid_id(id) {
        return Err(super::error(
            "invalid_params",
            "that is not a restore point id",
        ));
    }
    let repo = Repo::open(cwd)?;
    let p = point(&repo, id)?;
    let list = changes(&repo, &p.before, &p.after)?;
    if list.len() > MAX_UNDO_FILES {
        return Err(super::refuse(format!(
            "the command changed {} files, more than an undo puts back one by one. Use git",
            list.len()
        )));
    }
    let mut report = Undone {
        schema: SCHEMA,
        id: id.to_string(),
        restored: 0,
        removed: 0,
        left: Vec::new(),
        head_restored: false,
        head_note: None,
    };
    // What the command made goes first, so a link or a file it put where a folder stood is gone
    // before the old folder's files come back into it.
    let (made, was): (Vec<&Change>, Vec<&Change>) =
        list.iter().partition(|c| c.old_mode == NO_FILE);
    for c in made.into_iter().chain(was) {
        let mut leave = |why: &str| {
            report.left.push(Left {
                path: c.path.clone(),
                why: why.to_string(),
            })
        };
        if !safe_relative(&c.path) {
            leave("its name is not one an undo writes");
            continue;
        }
        if c.old_mode == "160000" || c.new_mode == "160000" {
            leave("it is a repository of its own");
            continue;
        }
        let abs: PathBuf = repo.top.join(&c.path);
        if through_a_link(&repo.top, Path::new(&c.path)) {
            leave("a folder on the way to it is a link or a file now");
            continue;
        }
        if !is_as_left(&repo, c, &abs) {
            leave("it changed after the command, so it was left as it is");
            continue;
        }
        if c.old_mode == NO_FILE {
            match remove(&repo.top, &abs) {
                Ok(()) => report.removed += 1,
                Err(e) => leave(&format!("it could not be removed: {e}")),
            }
        } else {
            match put_back(&repo, c, &abs) {
                Ok(()) => report.restored += 1,
                Err(e) => leave(&e),
            }
        }
    }
    head(&repo, &p, &mut report);
    // Used: kept a while beside the open ones so a second undo can say why it does nothing.
    let done = format!("{DONE_PREFIX}{id}");
    let open = format!("{REF_PREFIX}{id}");
    if git::ok(&repo.dir, &[], &["update-ref", &done, &p.commit]) {
        let _ = git::ok(&repo.dir, &[], &["update-ref", "-d", &open]);
    }
    Ok(report)
}

/// Moves the branch back to where it stood, but only when it still is where the command left it.
fn head(repo: &Repo, p: &super::Point, report: &mut Undone) {
    let (Some(h0), Some(h1)) = (&p.meta.head0, &p.meta.head1) else {
        return;
    };
    if h0 == h1 {
        return;
    }
    let now_head = git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", "HEAD"]);
    let now_branch = git::text(&repo.dir, &[], &["symbolic-ref", "-q", "HEAD"]);
    if p.meta.branch0 != p.meta.branch1
        || p.meta.branch1 != now_branch
        || now_head.as_ref() != Some(h1)
    {
        report.head_note =
            Some("the branch has moved on since the command, so it was left where it is".into());
        return;
    }
    if git::ok(&repo.dir, &[], &["reset", "--mixed", "-q", h0]) {
        report.head_restored = true;
    } else {
        report.head_note = Some("git could not move the branch back".into());
    }
}
