//! Tags HQ guessed for untagged notes (`sql/284_note_tag_guesses.sql`). They are kept apart
//! from the note's own `tags` so a guess never passes for what the writer said.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// Whether this version of the note has been looked at.
pub fn seen(conn: &Connection, rel: &str, hash: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM note_tag_guesses WHERE path = ?1 AND hash = ?2",
            params![rel, hash],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Keep the guess for this version of the note, replacing any earlier one.
pub fn put(conn: &Connection, rel: &str, hash: &str, tags: &[String]) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO note_tag_guesses (path, hash, tags, guessed_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            rel,
            hash,
            serde_json::to_string(tags)?,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    Ok(())
}

/// The guessed tags of a note; empty when there is no guess.
pub fn get(conn: &Connection, rel: &str) -> Result<Vec<String>> {
    let tags: Option<String> = conn
        .query_row(
            "SELECT tags FROM note_tag_guesses WHERE path = ?1",
            [rel],
            |r| r.get(0),
        )
        .optional()?;
    Ok(tags
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default())
}

pub(super) fn remove(conn: &Connection, rel: &str) -> Result<()> {
    conn.execute("DELETE FROM note_tag_guesses WHERE path = ?1", [rel])?;
    Ok(())
}
