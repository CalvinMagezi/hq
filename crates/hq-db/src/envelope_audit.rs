//! The append-only log of what a job envelope covered, left to the owner or halted
//! (`sql/209_job_envelope.sql`, `docs/security/JOB_ENVELOPES.md`). Rows are added and read here;
//! the table's triggers refuse any change, and any delete of a row younger than 90 days.
//!
//! The log stays on the device (`docs/security/ADOPTION_DATA.md`): nothing here is sent to a model
//! provider or any other service, and the return brief built from it is plain counts and names.

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use crate::Database;

/// How long a row is kept. The table refuses to delete a younger one.
pub const KEEP_SECS: i64 = 90 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: i64,
    pub card_id: String,
    pub at: i64,
    pub session_id: Option<String>,
    pub kind: String,
    pub subject: String,
    pub verdict: String,
    pub why: String,
}

/// Adds one row for `card`. `kind` and `verdict` come from `hq_core::envelope`.
pub fn append(
    db: &Database,
    card: &str,
    session: Option<&str>,
    (kind, subject, verdict, why): (&str, &str, &str, &str),
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO envelope_audit (card_id, at, session_id, kind, subject, verdict, why)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![card, now, session, kind, clip(subject), verdict, clip(why)],
        )?;
        Ok(())
    })
}

/// How many rows `card` has at or after `since` (unix seconds) with this `kind` and `verdict`.
pub fn count_since(
    db: &Database,
    card: &str,
    (kind, verdict): (&str, &str),
    since: i64,
) -> Result<u32> {
    db.with_conn(|c| {
        let n: i64 = c.query_row(
            "SELECT COUNT(*) FROM envelope_audit
             WHERE card_id = ?1 AND kind = ?2 AND verdict = ?3 AND at >= ?4",
            params![card, kind, verdict, since],
            |r| r.get(0),
        )?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    })
}

/// A row never grows without bound: a long subject or reason is cut.
fn clip(s: &str) -> String {
    s.chars().take(300).collect()
}

/// The newest `limit` rows of `card`, oldest first.
pub fn list(db: &Database, card: &str, limit: usize) -> Result<Vec<Entry>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, card_id, at, session_id, kind, subject, verdict, why FROM (
                 SELECT * FROM envelope_audit WHERE card_id = ?1 ORDER BY id DESC LIMIT ?2
             ) ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![card, limit as i64], |r| {
            Ok(Entry {
                id: r.get(0)?,
                card_id: r.get(1)?,
                at: r.get(2)?,
                session_id: r.get(3)?,
                kind: r.get(4)?,
                subject: r.get(5)?,
                verdict: r.get(6)?,
                why: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// `(kind, verdict, count)` for `card`, for the return brief and for "what did the job do".
pub fn counts(db: &Database, card: &str) -> Result<Vec<(String, String, i64)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT kind, verdict, COUNT(*) FROM envelope_audit WHERE card_id = ?1
             GROUP BY kind, verdict ORDER BY kind, verdict",
        )?;
        let rows = stmt.query_map(params![card], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Removes rows older than [`KEEP_SECS`]. The one way a row ever leaves the table.
pub fn prune(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM envelope_audit
             WHERE at <= CAST(strftime('%s', 'now') AS INTEGER) - ?1",
            params![KEEP_SECS],
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }

    #[test]
    fn rows_are_added_listed_in_order_and_counted() {
        let db = Database::open_memory().unwrap();
        let t = now();
        append(
            &db,
            "c1",
            Some("h1"),
            ("spawn_helper", "laptop:/w", "covered", ""),
            t,
        )
        .unwrap();
        append(
            &db,
            "c1",
            Some("h1"),
            ("push_branch", "a/b@main", "outside", "no"),
            t + 1,
        )
        .unwrap();
        append(
            &db,
            "c1",
            None,
            ("spawn_helper", "laptop:/w", "covered", ""),
            t + 2,
        )
        .unwrap();
        append(&db, "c2", None, ("merge", "", "owner", "x"), t).unwrap();
        let rows = list(&db, "c1", 10).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].verdict, "outside");
        assert_eq!(list(&db, "c1", 2).unwrap().len(), 2);
        assert_eq!(list(&db, "c1", 2).unwrap()[0].kind, "push_branch");
        let counts = counts(&db, "c1").unwrap();
        assert!(counts.contains(&("spawn_helper".into(), "covered".into(), 2)));
        assert!(counts.contains(&("push_branch".into(), "outside".into(), 1)));
    }

    #[test]
    fn rows_of_one_kind_are_counted_from_a_time() {
        let db = Database::open_memory().unwrap();
        let t = now();
        for (k, at) in [
            ("merge", t - 100_000),
            ("merge", t - 10),
            ("merge", t - 5),
            ("open_pr", t),
        ] {
            append(&db, "standing", None, (k, "a/b#1", "covered", ""), at).unwrap();
        }
        append(
            &db,
            "standing",
            None,
            ("merge", "a/b#3", "outside", "refused"),
            t,
        )
        .unwrap();
        append(&db, "other", None, ("merge", "a/b#2", "covered", ""), t).unwrap();
        let merged = ("merge", "covered");
        assert_eq!(count_since(&db, "standing", merged, t - 86_400).unwrap(), 2);
        assert_eq!(
            count_since(&db, "standing", merged, t - 200_000).unwrap(),
            3
        );
        assert_eq!(count_since(&db, "none", merged, 0).unwrap(), 0);
    }

    #[test]
    fn a_row_cannot_be_changed_or_removed_while_it_is_young() {
        let db = Database::open_memory().unwrap();
        append(&db, "c1", None, ("merge", "", "owner", ""), now()).unwrap();
        let upd =
            db.with_conn(|c| Ok(c.execute("UPDATE envelope_audit SET verdict = 'covered'", [])?));
        assert!(upd.is_err(), "update must be refused");
        let del = db.with_conn(|c| Ok(c.execute("DELETE FROM envelope_audit", [])?));
        assert!(del.is_err(), "a young row must stay");
        assert_eq!(prune(&db).unwrap(), 0);
        assert_eq!(list(&db, "c1", 10).unwrap()[0].verdict, "owner");
    }

    #[test]
    fn a_row_past_its_keep_time_can_be_pruned_and_a_long_text_is_cut() {
        let db = Database::open_memory().unwrap();
        let old = now() - KEEP_SECS - 10;
        let long = "x".repeat(1000);
        append(
            &db,
            "c1",
            None,
            ("push_branch", &long, "outside", &long),
            old,
        )
        .unwrap();
        append(&db, "c1", None, ("merge", "", "owner", ""), now()).unwrap();
        let first = &list(&db, "c1", 10).unwrap()[0];
        assert_eq!((first.subject.len(), first.why.len()), (300, 300));
        assert_eq!(prune(&db).unwrap(), 1);
        assert_eq!(list(&db, "c1", 10).unwrap().len(), 1);
    }
}
