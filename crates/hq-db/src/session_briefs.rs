//! The first message a helper was started with (`sql/209_session_briefs.sql`), so the same work can
//! be started again on another lane. See `hq_tools::harness_session::failover`.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// Longest brief kept, in bytes. A longer one is cut at a character boundary.
pub const MAX_BRIEF_BYTES: usize = 24 * 1024;

/// Keeps `prompt` as the brief of `session_id`. The first write wins: a brief is what the helper
/// was started with, and nothing later rewrites it.
pub fn record(c: &Connection, session_id: &str, prompt: &str) -> Result<()> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Ok(());
    }
    let mut end = prompt.len().min(MAX_BRIEF_BYTES);
    while !prompt.is_char_boundary(end) {
        end -= 1;
    }
    c.execute(
        "INSERT OR IGNORE INTO session_briefs (session_id, prompt) VALUES (?1, ?2)",
        params![session_id, &prompt[..end]],
    )?;
    Ok(())
}

pub fn get(c: &Connection, session_id: &str) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT prompt FROM session_briefs WHERE session_id = ?1",
        params![session_id],
        |r| r.get(0),
    )
    .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn the_first_brief_stays_and_a_long_one_is_cut_on_a_character() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            record(c, "hs-1", "  build the thing  ")?;
            record(c, "hs-1", "something else")?;
            assert_eq!(get(c, "hs-1")?.as_deref(), Some("build the thing"));
            assert_eq!(get(c, "hs-none")?, None);
            record(c, "hs-2", "   ")?;
            assert_eq!(get(c, "hs-2")?, None);
            record(c, "hs-3", &"é".repeat(MAX_BRIEF_BYTES))?;
            let kept = get(c, "hs-3")?.unwrap();
            assert!(kept.len() <= MAX_BRIEF_BYTES && kept.chars().all(|ch| ch == 'é'));
            Ok(())
        })
        .unwrap();
    }
}
