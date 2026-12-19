//! Housekeeping for the local repository cache of `hq-edge`: the size of a folder and the removal
//! of the checkouts of finished sessions ([`prune_finished_workdirs`]).
//!
//! The mirror itself (`RepoCache`: one shallow bare mirror per repository, kept between runs with
//! pure-Rust git so a repeat run fetches only what changed, capped by `edge_cache.max_mb`, least
//! recently used first) is built and tested, but nothing calls it yet (see
//! `docs/techdebt/edge-cache-not-wired-to-clone.md`), and its git library, `gix`, is about 57
//! crates of code in every build, the Android app included. So it sits behind the `edge-cache`
//! feature of `hq-tools`, off by default. Turn the feature on when `Live::clone_repo` is wired to
//! it.
//!
//! Everything here blocks (disk): callers run it on a blocking thread.

use anyhow::Result;
use std::fs;
use std::path::Path;

#[cfg(feature = "edge-cache")]
pub use super::mirror::{Ensured, RepoCache};

/// Total size of the files under `dir`, not following links.
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(read) = fs::read_dir(dir) else {
        return 0;
    };
    read.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Removes the checkout of every session in `edge_work_root` (`edge-work/<session id>`) whose
/// session is over (`ready_for_review`, `blocked` or `handed_over`) or unknown to the database, so
/// finished work does not pile up. A session still working keeps its folder. Returns how many
/// folders were removed.
pub fn prune_finished_workdirs(
    db: &hq_db::Database,
    edge_work_root: &Path,
    keep: &[&str],
) -> Result<usize> {
    let mut removed = 0;
    let Ok(read) = fs::read_dir(edge_work_root) else {
        return Ok(0);
    };
    for entry in read.flatten() {
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if keep.contains(&id.as_str()) || !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let key = id.clone();
        let row = db.with_conn(move |c| hq_db::edge_sessions::get(c, &key))?;
        let over = match row {
            Some(r) => super::phase::Phase::parse(&r.phase).is_none_or(|p| p.is_terminal()),
            // A folder no session claims has nothing waiting on it.
            None => true,
        };
        if over && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}
