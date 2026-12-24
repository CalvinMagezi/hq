//! A note renamed or moved outside HQ (another editor, a shell, a sync tool). HQ's own move tools
//! say what moved; the watcher and the scan only see one path go and another appear. When a new
//! path holds exactly the text of one indexed path whose file is gone, it is the same note, and
//! what was recorded against the old path follows it: the tasks that link it, the topics it is
//! on, and who wrote it.
//!
//! It must run before the old path's rows are removed, so a scan reads new files first and the
//! watcher reconciles paths that exist before paths that do not.

use std::path::Path;

use anyhow::Result;
use rusqlite::Connection;

/// Shorter notes are stubs and templates, which are often alike without being the same note.
const MIN_TEXT_BYTES: usize = 40;

/// Follow a move to `rel`, a path the index has not seen, whose text is `raw` with hash `hash`.
/// Returns the old path when there was one.
pub fn follow(
    conn: &Connection,
    vault_path: &Path,
    rel: &str,
    raw: &str,
    hash: &str,
) -> Result<Option<String>> {
    if raw.trim().len() < MIN_TEXT_BYTES {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT path FROM sync_state WHERE content_hash = ?1 AND path <> ?2 LIMIT 8",
    )?;
    let twins = stmt
        .query_map([hash, rel], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let gone: Vec<&String> = twins
        .iter()
        .filter(|old| {
            matches!(
                std::fs::symlink_metadata(vault_path.join(old)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            )
        })
        .collect();
    // Two notes with one text both gone: no telling which this is.
    let [old] = gone.as_slice() else {
        return Ok(None);
    };
    crate::write_tx::atomically(conn, "follow_move", || {
        crate::topics::notes::note_moved(conn, old, rel)?;
        crate::provenance::move_path(conn, old, rel)
    })?;
    tracing::info!(from = %old, to = %rel, "a note moved outside HQ: its links followed");
    Ok(Some((*old).clone()))
}

#[cfg(test)]
#[path = "moves_tests.rs"]
mod tests;
