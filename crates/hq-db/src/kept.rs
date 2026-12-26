//! What does not hold in the results HQ keeps true (`sql/278_kept_results.sql`): for each, since
//! when. Only the check that looks writes here, never whatever tries to repair. Stays on the device.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Off {
    pub subject: String,
    pub aspect: String,
    pub mark: String,
    /// Unix seconds from which it has not held.
    pub since: i64,
}

/// `aspect` of `subject` does not hold. It keeps the time it started at for as long as `mark` (what
/// is wrong) stays the same; a different `mark` is progress or another fault, and starts again at
/// `began`, or `now` when nothing says when it began. Returns that time.
pub fn note_off(
    db: &Database,
    result: &str,
    subject: &str,
    aspect: &str,
    mark: &str,
    began: Option<i64>,
    now: i64,
) -> Result<i64> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO kept_results (result, subject, aspect, mark, since) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(result, subject, aspect) DO UPDATE SET \
             since = CASE WHEN kept_results.mark = excluded.mark THEN kept_results.since \
                          ELSE excluded.since END, \
             mark = excluded.mark",
            params![result, subject, aspect, mark, began.unwrap_or(now).min(now)],
        )?;
        Ok(c.query_row(
            "SELECT since FROM kept_results WHERE result = ?1 AND subject = ?2 AND aspect = ?3",
            params![result, subject, aspect],
            |r| r.get(0),
        )?)
    })
}

/// `aspect` of `subject` holds.
pub fn note_holds(db: &Database, result: &str, subject: &str, aspect: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM kept_results WHERE result = ?1 AND subject = ?2 AND aspect = ?3",
            params![result, subject, aspect],
        )?;
        Ok(())
    })
}

/// Everything that does not hold in `result`.
pub fn list(db: &Database, result: &str) -> Result<Vec<Off>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT subject, aspect, mark, since FROM kept_results WHERE result = ?1 \
             ORDER BY subject, aspect",
        )?;
        let rows = stmt.query_map(params![result], |r| {
            Ok(Off {
                subject: r.get(0)?,
                aspect: r.get(1)?,
                mark: r.get(2)?,
                since: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Records that `result` was checked at `now`.
pub fn note_checked(db: &Database, result: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO kept_checks (result, checked_at) VALUES (?1, ?2) \
             ON CONFLICT(result) DO UPDATE SET checked_at = excluded.checked_at",
            params![result, now],
        )?;
        Ok(())
    })
}

/// When `result` was last checked, if ever.
pub fn checked_at(db: &Database, result: &str) -> Result<Option<i64>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT checked_at FROM kept_checks WHERE result = ?1",
            params![result],
            |r| r.get(0),
        )
        .optional()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_runs_while_the_same_thing_is_wrong_and_starts_again_when_it_changes() {
        let db = Database::open_memory().unwrap();
        let off =
            |mark, began, now| note_off(&db, "r", "mac", "current", mark, began, now).unwrap();
        assert_eq!(off("main.1", None, 100), 100);
        assert_eq!(off("main.1", None, 200), 100);
        assert_eq!(off("main.2", None, 300), 300);
        // A start that is known is used, but never one in the future.
        assert_eq!(off("main.3", Some(250), 400), 250);
        assert_eq!(off("main.4", Some(900), 500), 500);
        assert_eq!(list(&db, "r").unwrap().len(), 1);
        assert!(list(&db, "other").unwrap().is_empty());
        note_holds(&db, "r", "mac", "current").unwrap();
        assert!(list(&db, "r").unwrap().is_empty());
        assert_eq!(checked_at(&db, "r").unwrap(), None);
        note_checked(&db, "r", 7).unwrap();
        note_checked(&db, "r", 9).unwrap();
        assert_eq!(checked_at(&db, "r").unwrap(), Some(9));
    }
}
