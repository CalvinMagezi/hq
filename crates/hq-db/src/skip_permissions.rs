//! The owner's Skip permissions switch (`sql/268_skip_permissions.sql`,
//! `docs/security/SKIP_PERMISSIONS.md`). One row per stretch it was on. Only the owner's route in
//! `hq-web` turns it on (`crates/hq-tools/tests/skip_permissions_stays_with_the_owner.rs`).

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// Log rows kept; older ones go when a new one is written.
const KEEP_LOG: i64 = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub started_at: i64,
    /// `None`: on until the owner turns it off.
    pub ends_at: Option<i64>,
}

/// Why a stretch ended, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndWhy {
    Off,
    TimeUp,
    StopEverything,
}

impl EndWhy {
    pub fn as_str(self) -> &'static str {
        match self {
            EndWhy::Off => "off",
            EndWhy::TimeUp => "time_up",
            EndWhy::StopEverything => "stop_everything",
        }
    }
}

/// What the switch did with one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ran,
    Held,
    Refused,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ran => "ran",
            Verdict::Held => "held",
            Verdict::Refused => "refused",
        }
    }
}

/// Turns the switch on, or changes when an open stretch ends: the same stretch goes on.
pub fn turn_on(db: &Database, ends_at: Option<i64>, now: i64) -> Result<Row> {
    close_expired(db, now)?;
    if let Some(row) = active(db, now)? {
        db.with_conn(|c| {
            c.execute(
                "UPDATE skip_permissions SET ends_at = ?2 WHERE id = ?1 AND ended_at IS NULL",
                params![row.id, ends_at],
            )?;
            Ok(())
        })?;
        return Ok(Row { ends_at, ..row });
    }
    let row = Row {
        id: format!("skip-{}", uuid::Uuid::new_v4().simple()),
        started_at: now,
        ends_at,
    };
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO skip_permissions (id, started_at, ends_at) VALUES (?1, ?2, ?3)",
            params![row.id, row.started_at, row.ends_at],
        )?;
        Ok(())
    })?;
    Ok(row)
}

/// Closes a stretch whose time is up, at the moment it ended.
fn close_expired(db: &Database, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE skip_permissions SET ended_at = ends_at, ended_why = ?2
             WHERE ended_at IS NULL AND ends_at IS NOT NULL AND ends_at <= ?1",
            params![now, EndWhy::TimeUp.as_str()],
        )?;
        Ok(())
    })
}

/// The stretch in force at `now`. One whose time is up counts for nothing, closed or not. Reads
/// only: every tool call asks.
pub fn active(db: &Database, now: i64) -> Result<Option<Row>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT id, started_at, ends_at FROM skip_permissions
             WHERE ended_at IS NULL AND (ends_at IS NULL OR ends_at > ?1)
             ORDER BY started_at DESC LIMIT 1",
            [now],
            |r| {
                Ok(Row {
                    id: r.get(0)?,
                    started_at: r.get(1)?,
                    ends_at: r.get(2)?,
                })
            },
        )
        .optional()?)
    })
}

/// When the latest stretch began and when it ended or ends; `None` as the end: on until turned off.
pub fn last(db: &Database) -> Result<Option<(i64, Option<i64>)>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT started_at, COALESCE(ended_at, ends_at) FROM skip_permissions
             ORDER BY started_at DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
}

/// Whether the switch is on. A store that cannot be read says no: HQ then asks as usual.
pub fn is_on(db: &Database, now: i64) -> bool {
    active(db, now)
        .inspect_err(|e| tracing::warn!(%e, "skip permissions: reading the switch failed"))
        .ok()
        .flatten()
        .is_some()
}

/// Turns it off. True when it was on.
pub fn turn_off(db: &Database, why: EndWhy, now: i64) -> Result<bool> {
    close_expired(db, now)?;
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE skip_permissions SET ended_at = ?1, ended_why = ?2 WHERE ended_at IS NULL",
            params![now, why.as_str()],
        )?;
        Ok(n > 0)
    })
}

/// Records what the switch did with one call: the tool and, for a held or refused one, the kind of
/// step. Never the arguments.
pub fn log(db: &Database, tool: &str, verdict: Verdict, step: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO skip_permissions_log (at, tool, verdict, step) VALUES (?1, ?2, ?3, ?4)",
            params![now, tool, verdict.as_str(), step],
        )?;
        c.execute(
            "DELETE FROM skip_permissions_log WHERE seq <=
             (SELECT MAX(seq) FROM skip_permissions_log) - ?1",
            params![KEEP_LOG],
        )?;
        Ok(())
    })
}

/// How many calls ran, were held and were refused since `since`.
pub fn counts(db: &Database, since: i64) -> Result<(i64, i64, i64)> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COALESCE(SUM(verdict = 'ran'), 0), COALESCE(SUM(verdict = 'held'), 0),
                    COALESCE(SUM(verdict = 'refused'), 0)
             FROM skip_permissions_log WHERE at >= ?1",
            params![since],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn it_stays_on_until_the_owner_turns_it_off() {
        let db = db();
        assert!(!is_on(&db, 100));
        turn_on(&db, None, 100).unwrap();
        assert!(is_on(&db, 100 + 400 * 24 * 3600));
        assert!(turn_off(&db, EndWhy::Off, 200).unwrap());
        assert!(!is_on(&db, 201));
        assert!(!turn_off(&db, EndWhy::Off, 202).unwrap());
    }

    #[test]
    fn a_timer_ends_it_at_its_own_moment() {
        let db = db();
        turn_on(&db, Some(500), 100).unwrap();
        assert!(is_on(&db, 499));
        assert!(!is_on(&db, 500));
        // The next one is a stretch of its own.
        let next = turn_on(&db, None, 600).unwrap();
        assert_eq!(next.started_at, 600);
        assert_eq!(last(&db).unwrap(), Some((600, None)));
        turn_off(&db, EndWhy::Off, 700).unwrap();
        assert_eq!(last(&db).unwrap(), Some((600, Some(700))));
    }

    #[test]
    fn changing_the_timer_keeps_the_same_stretch() {
        let db = db();
        let first = turn_on(&db, Some(500), 100).unwrap();
        let open = turn_on(&db, None, 200).unwrap();
        assert_eq!(
            (first.id, first.started_at),
            (open.id.clone(), open.started_at)
        );
        assert_eq!(active(&db, 9_999).unwrap(), Some(open));
    }

    #[test]
    fn the_log_counts_what_ran_and_what_was_held() {
        let db = db();
        log(&db, "host_run", Verdict::Ran, "", 10).unwrap();
        log(&db, "host_run", Verdict::Ran, "", 20).unwrap();
        log(&db, "google_workspace", Verdict::Held, "message", 20).unwrap();
        assert_eq!(counts(&db, 0).unwrap(), (2, 1, 0));
        assert_eq!(counts(&db, 15).unwrap(), (1, 1, 0));
    }
}
