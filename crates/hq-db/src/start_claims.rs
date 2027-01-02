//! Rows (`sql/304_start_claims.sql`) that say a helper start is under way, so two
//! starts of the same thing, in one process or in two sharing the database, do not both go ahead.
//! What the rows mean is `hq_tools::harness_session::start_claim`'s business.
//!
//! Every caller reads and writes inside one write transaction ([`in_tx`]), and none holds it
//! across a call to a computer.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub path: String,
    pub holder: String,
    /// Milliseconds since the epoch. Zero is a start whose outcome nobody knows.
    pub expires_at: i64,
}

fn read(r: &Row<'_>) -> rusqlite::Result<Claim> {
    Ok(Claim {
        path: r.get(0)?,
        holder: r.get(1)?,
        expires_at: r.get(2)?,
    })
}

/// Runs `f` with the write lock held from the start, so what it reads is still so when it writes.
/// Not `tasks::in_write_tx`: a claim changes no task and must not tell task watchers it did.
pub fn in_tx<T>(c: &Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let tx = Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
    let out = f(&tx)?;
    tx.commit()?;
    Ok(out)
}

pub fn get(c: &Connection, path: &str) -> Result<Option<Claim>> {
    Ok(c.query_row(
        "SELECT path, holder, expires_at FROM start_claims WHERE path = ?1",
        [path],
        read,
    )
    .optional()?)
}

/// Every row whose path starts with `prefix`.
pub fn under(c: &Connection, prefix: &str) -> Result<Vec<Claim>> {
    let mut stmt = c.prepare(
        "SELECT path, holder, expires_at FROM start_claims WHERE substr(path, 1, length(?1)) = ?1",
    )?;
    let rows = stmt.query_map([prefix], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Writes the row, replacing whatever was at `path`.
pub fn put(c: &Connection, path: &str, holder: &str, expires_at: i64) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO start_claims (path, holder, expires_at) VALUES (?1, ?2, ?3)",
        params![path, holder, expires_at],
    )?;
    Ok(())
}

/// Moves the expiry of a row `holder` still has. False when someone else has it now.
pub fn set_expiry(c: &Connection, path: &str, holder: &str, expires_at: i64) -> Result<bool> {
    let n = c.execute(
        "UPDATE start_claims SET expires_at = ?3 WHERE path = ?1 AND holder = ?2",
        params![path, holder, expires_at],
    )?;
    Ok(n > 0)
}

/// Removes the row, if `holder` still has it.
pub fn remove(c: &Connection, path: &str, holder: &str) -> Result<()> {
    c.execute(
        "DELETE FROM start_claims WHERE path = ?1 AND holder = ?2",
        params![path, holder],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_holder_moves_or_removes_its_row() {
        let db = crate::Database::open_memory().unwrap();
        db.with_conn(|c| {
            put(c, "start:task:a", "one", 10)?;
            put(c, "start:writer:b", "two", 10)?;
            assert!(!set_expiry(c, "start:task:a", "two", 99)?);
            remove(c, "start:task:a", "two")?;
            assert_eq!(get(c, "start:task:a")?.map(|r| r.expires_at), Some(10));
            assert!(set_expiry(c, "start:task:a", "one", 0)?);
            assert_eq!(under(c, "start:task:")?.len(), 1);
            remove(c, "start:task:a", "one")?;
            assert_eq!(get(c, "start:task:a")?, None);
            Ok(())
        })
        .unwrap();
    }
}
