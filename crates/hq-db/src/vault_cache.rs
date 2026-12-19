//! Read-through / write-through cache for vault notes in SQLite.
//!
//! Functions here are intentionally standalone (take `&Connection`) so callers
//! that already have a DB handle can use them without coupling vault I/O to hq-db.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};

/// Write a note into vault_cache after a filesystem write succeeds.
///
/// Stores the mtime (seconds since Unix epoch), a content hash, title, JSON frontmatter and a
/// 512-byte preview. The note's full text and a token count used to be stored here too, and
/// nothing read either, so every note was in `vault.db` twice: they are no longer written
/// (`token_count` is kept in the signature for callers and ignored). The mtime is the time of
/// the write; use `write_note_cached_at` to record the file's own modification time instead.
pub fn write_note_cached(
    conn: &Connection,
    rel_path: &str,
    content: &str,
    title: &str,
    metadata_json: Option<&str>,
    token_count: Option<i64>,
) -> Result<()> {
    write_note_cached_at(
        conn,
        rel_path,
        content,
        title,
        metadata_json,
        token_count,
        None,
    )
}

/// Like `write_note_cached`, with an explicit mtime (seconds since Unix epoch). `None` means now.
///
/// A sync that re-reads an old note passes the file's mtime, so ordering by recency does not
/// jump just because the note was indexed again.
pub fn write_note_cached_at(
    conn: &Connection,
    rel_path: &str,
    content: &str,
    title: &str,
    metadata_json: Option<&str>,
    _token_count: Option<i64>,
    mtime: Option<i64>,
) -> Result<()> {
    // Truncate the preview on a UTF-8 char boundary — slicing by raw byte index
    // panics when byte 512 lands inside a multi-byte character.
    fn preview_512(s: &str) -> &str {
        &s[..s.floor_char_boundary(512)]
    }
    let mtime = mtime.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    });
    let hash = crate::search::content_hash(content);

    // `content` and `token_count` are written as NULL on purpose, and an update clears what an
    // older build stored (migration 233 clears the rest in one go).
    conn.execute(
        "INSERT INTO vault_cache (path, mtime, hash, title, metadata, content_preview, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))
         ON CONFLICT(path) DO UPDATE SET
           mtime = excluded.mtime,
           hash = excluded.hash,
           title = excluded.title,
           metadata = excluded.metadata,
           content_preview = excluded.content_preview,
           content = NULL,
           token_count = NULL,
           updated_at = datetime('now')",
        rusqlite::params![
            rel_path,
            mtime,
            hash,
            title,
            metadata_json,
            preview_512(content),
        ],
    )?;
    Ok(())
}

/// Last cache-write time (epoch seconds) for a note, or `None` if it was
/// never written through the cache.
pub fn get_mtime(conn: &Connection, path: &str) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT mtime FROM vault_cache WHERE path = ?1",
        [path],
        |row| row.get(0),
    )
    .optional()
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("../sql/010_vault_cache.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../sql/018_vault_cache_token_count.sql"))
            .unwrap();
        conn.execute_batch(include_str!("../sql/019_vault_cache_content.sql"))
            .unwrap();
        conn
    }

    #[test]
    fn get_mtime_none_for_unknown_path() {
        let conn = setup_test_db();
        assert_eq!(get_mtime(&conn, "Notebooks/missing.md").unwrap(), None);
    }

    #[test]
    fn get_mtime_some_after_write() {
        let conn = setup_test_db();
        write_note_cached(&conn, "Notebooks/foo.md", "content", "Foo", None, None).unwrap();
        assert!(get_mtime(&conn, "Notebooks/foo.md").unwrap().is_some());
    }

    /// Mutation: the insert goes back to storing the note's text. Every note would then sit in
    /// `vault.db` a second time, and a rewrite would not clear what an older build stored.
    #[test]
    fn a_write_stores_no_note_text_and_clears_what_was_stored() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO vault_cache (path, mtime, hash, title, content, token_count) \
             VALUES ('Notebooks/foo.md', 1, 'h', 'Foo', 'old full text', 3)",
            [],
        )
        .unwrap();
        write_note_cached(&conn, "Notebooks/foo.md", "new text", "Foo", None, Some(2)).unwrap();
        write_note_cached(&conn, "Notebooks/bar.md", "bar text", "Bar", None, Some(2)).unwrap();
        let stored: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM vault_cache WHERE content IS NOT NULL OR token_count IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, 0);
        let preview: String = conn
            .query_row(
                "SELECT content_preview FROM vault_cache WHERE path = 'Notebooks/bar.md'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(preview, "bar text", "the preview stays");
    }
}
