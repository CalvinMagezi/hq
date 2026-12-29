//! Helpers that Stop everything still has to stop (`sql/295_owed_stops.sql`): their computer did
//! not answer at the press. Only `hq_tools::harness_session::owed_stops` writes here.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

/// Records that `session_id` has to be stopped. Asking again keeps the first time.
pub fn owe(db: &Database, session_id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR IGNORE INTO helper_stops_owed (session_id, asked_at) VALUES (?1, ?2)",
            params![session_id, now],
        )?;
        Ok(())
    })
}

/// Every session still owed a stop, oldest first.
pub fn owed(db: &Database) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT session_id FROM helper_stops_owed ORDER BY asked_at, session_id")?;
        let rows = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    })
}

pub fn settled(db: &Database, session_id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM helper_stops_owed WHERE session_id = ?1",
            params![session_id],
        )?;
        Ok(())
    })
}
