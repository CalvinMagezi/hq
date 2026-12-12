//! The push tripwire (`sql/204_owner_push_tripwire.sql`): once a chat has run a cloud read or a
//! command covered by a cloud command allow, `git push` to an `hq/` branch asks in that chat as any
//! other push does. The mark lapses eight hours after the last cloud use: the owner has one long
//! chat, so a lasting mark would end unasked pushes for good. The caller
//! decides what trips it (`hq_agent::governance`); this module stores and reads it.

use anyhow::Result;
use chrono::Utc;
use rusqlite::params;

use crate::Database;

/// As long as a cloud command allow lasts.
const LASTS_SECS: i64 = 8 * 60 * 60;

/// Marks chat `scope`, or renews its mark. The first source is kept.
pub fn trip(db: &Database, scope: &str, source: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO owner_push_tripwire (scope, source, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(scope) DO UPDATE SET created_at = excluded.created_at",
            params![scope, source, Utc::now().timestamp()],
        )?;
        Ok(())
    })
}

/// Whether chat `scope` has been marked.
pub fn is_tripped(db: &Database, scope: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM owner_push_tripwire
             WHERE scope = ?1 AND created_at > ?2)",
            params![scope, Utc::now().timestamp() - LASTS_SECS],
            |r| r.get(0),
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_belongs_to_its_chat_and_lapses() {
        let db = Database::open_memory().unwrap();
        assert!(!is_tripped(&db, "web:a").unwrap());
        trip(&db, "web:a", "cloud_read").unwrap();
        trip(&db, "web:a", "cloud_allow").unwrap();
        assert!(is_tripped(&db, "web:a").unwrap());
        assert!(!is_tripped(&db, "web:b").unwrap());
        db.with_conn(|c| {
            c.execute(
                "UPDATE owner_push_tripwire SET created_at = created_at - ?1",
                params![LASTS_SECS],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(!is_tripped(&db, "web:a").unwrap());
        trip(&db, "web:a", "cloud_read").unwrap();
        assert!(is_tripped(&db, "web:a").unwrap());
    }
}
