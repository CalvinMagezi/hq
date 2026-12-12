//! The push tripwire (`sql/204_owner_push_tripwire.sql`): once a chat has run a cloud read or a
//! command covered by a cloud command allow, `git push` to an `hq/` branch asks in that chat as any
//! other push does. The mark never lapses; it lives as long as the chat's taint does. The caller
//! decides what trips it (`hq_agent::governance`); this module stores and reads it.

use anyhow::Result;
use chrono::Utc;
use rusqlite::params;

use crate::Database;

/// Marks chat `scope`. The first source is kept.
pub fn trip(db: &Database, scope: &str, source: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR IGNORE INTO owner_push_tripwire (scope, source, created_at)
             VALUES (?1, ?2, ?3)",
            params![scope, source, Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

/// Whether chat `scope` has been marked.
pub fn is_tripped(db: &Database, scope: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM owner_push_tripwire WHERE scope = ?1)",
            params![scope],
            |r| r.get(0),
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_belongs_to_its_chat_and_stays() {
        let db = Database::open_memory().unwrap();
        assert!(!is_tripped(&db, "web:a").unwrap());
        trip(&db, "web:a", "cloud_read").unwrap();
        trip(&db, "web:a", "cloud_allow").unwrap();
        assert!(is_tripped(&db, "web:a").unwrap());
        assert!(!is_tripped(&db, "web:b").unwrap());
    }
}
