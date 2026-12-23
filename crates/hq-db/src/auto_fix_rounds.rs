//! Durable per-PR / per-task automated fix round counter (`sql/220_auto_fix_rounds.sql`).
//!
//! Backed by SQLite so the bounded automated fix round cap (e.g. max 2 rounds, refusing round 3)
//! survives `ToolGuardian` rebuilds across turns and process restarts.

use anyhow::Result;
use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::Database;

/// Current claimed round count for `round_key` (0 if never claimed).
pub fn count(db: &Database, round_key: &str) -> Result<u32> {
    db.with_conn(|c| {
        let rounds: Option<i64> = c
            .query_row(
                "SELECT rounds FROM auto_fix_rounds WHERE round_key = ?1",
                params![round_key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(rounds.unwrap_or(0).max(0) as u32)
    })
}

/// Atomically claim the next automated fix round for `round_key` if below `max_rounds`.
///
/// Returns `Ok(Ok(round_number))` (1-based) when claimed, or `Ok(Err(attempted_round))`
/// when `max_rounds` has already been reached.
pub fn try_claim_round(
    db: &Database,
    round_key: &str,
    max_rounds: u32,
    now: i64,
) -> Result<std::result::Result<u32, u32>> {
    db.with_conn(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;
        let current: u32 = tx
            .query_row(
                "SELECT rounds FROM auto_fix_rounds WHERE round_key = ?1",
                params![round_key],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            .max(0) as u32;
        if current >= max_rounds {
            tx.commit()?;
            return Ok(Err(current + 1));
        }
        let next = current + 1;
        tx.execute(
            "INSERT INTO auto_fix_rounds (round_key, rounds, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(round_key) DO UPDATE
               SET rounds = excluded.rounds, updated_at = excluded.updated_at",
            params![round_key, i64::from(next), now],
        )?;
        tx.commit()?;
        Ok(Ok(next))
    })
}

/// Gives back the round claimed last for `round_key`, when the fix it was for never started.
pub fn give_back_round(db: &Database, round_key: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE auto_fix_rounds SET rounds = rounds - 1, updated_at = ?2
             WHERE round_key = ?1 AND rounds > 0",
            params![round_key, now],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_up_to_cap_and_persists_across_reads() {
        let db = Database::open_memory().unwrap();
        assert_eq!(count(&db, "pr:acme/app#42").unwrap(), 0);
        assert_eq!(
            try_claim_round(&db, "pr:acme/app#42", 2, 100).unwrap(),
            Ok(1)
        );
        assert_eq!(
            try_claim_round(&db, "pr:acme/app#42", 2, 101).unwrap(),
            Ok(2)
        );
        assert_eq!(
            try_claim_round(&db, "pr:acme/app#42", 2, 102).unwrap(),
            Err(3)
        );
        assert_eq!(count(&db, "pr:acme/app#42").unwrap(), 2);
        give_back_round(&db, "pr:acme/app#42", 103).unwrap();
        assert_eq!(count(&db, "pr:acme/app#42").unwrap(), 1);
        give_back_round(&db, "never-claimed", 103).unwrap();
        assert_eq!(count(&db, "never-claimed").unwrap(), 0);
        // Independent key has its own counter.
        assert_eq!(try_claim_round(&db, "task:HQ-1", 2, 103).unwrap(), Ok(1));
    }
}
