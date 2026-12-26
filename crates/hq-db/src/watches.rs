//! Watches (`sql/272_watchers.sql`): the `watcher` chat tool writes a row, the daemon looks at what
//! HQ can see and the phone reports what only it can, and each firing is an event said once.
//! Never leaves the device.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

pub const WAITING_PHONE: &str = "waiting_phone";
pub const WATCHING: &str = "watching";
pub const DONE: &str = "done";
pub const CANCELLED: &str = "cancelled";
pub const EXPIRED: &str = "expired";

pub const EVENT_FIRED: &str = "fired";
pub const EVENT_DEADLINE: &str = "deadline";
pub const EVENT_EXPIRED: &str = "expired";
pub const EVENT_UNREADABLE: &str = "unreadable";

pub const THEN_PENDING: &str = "pending";
pub const THEN_CLAIMED: &str = "claimed";
pub const THEN_DONE: &str = "done";
pub const THEN_DROPPED: &str = "dropped";

/// Characters of a watch id shown to the owner; [`find`] resolves it back.
pub const SHORT_REF_LEN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// JSON of `hq_core::watch::Spec`.
    pub spec: String,
    pub then_prompt: Option<String>,
    pub repeats: bool,
    pub every_secs: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub deadline_at: Option<i64>,
    pub next_check_at: i64,
    pub status: String,
    pub ended_at: Option<i64>,
    pub state: String,
    pub fired_count: i64,
    pub last_fired_at: Option<i64>,
    pub failing_since: Option<i64>,
    pub failure_told: bool,
    pub last_error: Option<String>,
    pub armed_at: Option<i64>,
    /// The chat that asked for the watch.
    pub owner_thread: Option<String>,
}

impl Watch {
    pub fn short_ref(&self) -> &str {
        self.id.get(..SHORT_REF_LEN).unwrap_or(&self.id)
    }

    pub fn is_open(&self) -> bool {
        matches!(self.status.as_str(), WATCHING | WAITING_PHONE)
    }
}

const COLUMNS: &str = "id, kind, title, spec, then_prompt, repeats, every_secs, created_at, \
     expires_at, deadline_at, next_check_at, status, ended_at, state, fired_count, last_fired_at, \
     failing_since, failure_told, last_error, armed_at, owner_thread";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Watch> {
    Ok(Watch {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        spec: r.get(3)?,
        then_prompt: r.get(4)?,
        repeats: r.get::<_, i64>(5)? != 0,
        every_secs: r.get(6)?,
        created_at: r.get(7)?,
        expires_at: r.get(8)?,
        deadline_at: r.get(9)?,
        next_check_at: r.get(10)?,
        status: r.get(11)?,
        ended_at: r.get(12)?,
        state: r.get(13)?,
        fired_count: r.get(14)?,
        last_fired_at: r.get(15)?,
        failing_since: r.get(16)?,
        failure_told: r.get::<_, i64>(17)? != 0,
        last_error: r.get(18)?,
        armed_at: r.get(19)?,
        owner_thread: r.get(20)?,
    })
}

/// What a new watch needs.
pub struct NewWatch<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub spec: &'a str,
    pub then_prompt: Option<&'a str>,
    pub repeats: bool,
    pub every_secs: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub deadline_at: Option<i64>,
    pub first_check_at: i64,
    pub status: &'a str,
    pub state: &'a str,
    pub owner_thread: Option<&'a str>,
}

/// Starts a watch. `None` when `max_open` are already open, so a looping model cannot pile them up.
pub fn create(db: &Database, new: &NewWatch<'_>, max_open: usize) -> Result<Option<Watch>> {
    let added = db.with_conn(|c| {
        let n = c.execute(
            "INSERT INTO watches (id, kind, title, spec, then_prompt, repeats, every_secs, \
             created_at, expires_at, deadline_at, next_check_at, status, state, owner_thread) \
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14 \
             WHERE (SELECT COUNT(*) FROM watches \
                    WHERE status IN ('watching', 'waiting_phone')) < ?15",
            params![
                new.id,
                new.kind,
                new.title,
                new.spec,
                new.then_prompt,
                new.repeats,
                new.every_secs,
                new.created_at,
                new.expires_at,
                new.deadline_at,
                new.first_check_at,
                new.status,
                new.state,
                new.owner_thread,
                i64::try_from(max_open).unwrap_or(i64::MAX),
            ],
        )?;
        Ok(n == 1)
    })?;
    if added { get(db, new.id) } else { Ok(None) }
}

pub fn get(db: &Database, id: &str) -> Result<Option<Watch>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} FROM watches WHERE id = ?1"),
            params![id],
            row,
        )
        .optional()?)
    })
}

fn query(db: &Database, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Watch>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(sql)?;
        let rows = stmt
            .query_map(args, row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// Watches still open, oldest first.
pub fn open(db: &Database) -> Result<Vec<Watch>> {
    query(
        db,
        &format!(
            "SELECT {COLUMNS} FROM watches WHERE status IN ('watching', 'waiting_phone') \
             ORDER BY created_at, rowid"
        ),
        [],
    )
}

/// Open watches, then those that ended at or after `ended_since`, newest first.
pub fn list(db: &Database, ended_since: i64) -> Result<Vec<Watch>> {
    query(
        db,
        &format!(
            "SELECT {COLUMNS} FROM watches WHERE status IN ('watching', 'waiting_phone') \
             OR ended_at >= ?1 ORDER BY (ended_at IS NOT NULL), created_at DESC, rowid DESC \
             LIMIT 100"
        ),
        params![ended_since],
    )
}

/// The open watch `wanted` names: its id, or the start of it.
pub fn find(db: &Database, wanted: &str) -> Result<Option<Watch>> {
    let wanted = wanted.trim();
    if wanted.len() < 4 {
        return Ok(None);
    }
    let mut hits = open(db)?.into_iter().filter(|w| w.id.starts_with(wanted));
    let first = hits.next();
    Ok(if hits.next().is_some() { None } else { first })
}

/// Keeps what a good look saw and clears any run of failures.
pub fn record_look(db: &Database, id: &str, state: &str, next_check_at: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watches SET state = ?2, next_check_at = ?3, failing_since = NULL, \
             failure_told = 0, last_error = NULL WHERE id = ?1",
            params![id, state, next_check_at],
        )?;
        Ok(())
    })
}

/// Records a failed look and returns when the run of failures began.
pub fn record_failure(
    db: &Database,
    id: &str,
    error: &str,
    next_check_at: i64,
    now: i64,
) -> Result<i64> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watches SET failing_since = COALESCE(failing_since, ?2), last_error = ?3, \
             next_check_at = ?4 WHERE id = ?1",
            params![
                id,
                now,
                error.chars().take(200).collect::<String>(),
                next_check_at
            ],
        )?;
        Ok(c.query_row(
            "SELECT failing_since FROM watches WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<i64>>(0),
        )?
        .unwrap_or(now))
    })
}

pub fn mark_failure_told(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watches SET failure_told = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
}

pub fn mark_fired(db: &Database, id: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watches SET fired_count = fired_count + 1, last_fired_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    })
}

pub fn clear_deadline(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watches SET deadline_at = NULL WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
}

/// Ends an open watch. False when it had already ended.
pub fn end(db: &Database, id: &str, status: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE watches SET status = ?2, ended_at = ?3 \
             WHERE id = ?1 AND status IN ('watching', 'waiting_phone')",
            params![id, status, now],
        )?;
        Ok(n == 1)
    })
}

/// Cancels one watch and drops any turn it still asked for. False when it had already ended.
pub fn cancel(db: &Database, id: &str, now: i64) -> Result<bool> {
    let ended = end(db, id, CANCELLED, now)?;
    db.with_conn(|c| {
        c.execute(
            "UPDATE watch_events SET then_state = ?2 WHERE watch_id = ?1 AND then_state = ?3",
            params![id, THEN_DROPPED, THEN_PENDING],
        )?;
        Ok(())
    })?;
    Ok(ended)
}

/// Cancels every open watch and drops every turn still waiting. Used by "Stop everything".
pub fn cancel_all(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE watches SET status = 'cancelled', ended_at = ?1 \
             WHERE status IN ('watching', 'waiting_phone')",
            params![now],
        )?;
        c.execute(
            "UPDATE watch_events SET then_state = ?1 WHERE then_state IN (?2, ?3)",
            params![THEN_DROPPED, THEN_PENDING, THEN_CLAIMED],
        )?;
        Ok(n)
    })
}

/// The phone turned a message watch on. False when it was not waiting.
pub fn arm(db: &Database, id: &str, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE watches SET status = 'watching', armed_at = ?2 \
             WHERE id = ?1 AND status = 'waiting_phone'",
            params![id, now],
        )?;
        Ok(n == 1)
    })
}

/// Records what a watch has to say. False when the same thing (`dedup`) was already recorded, so a
/// second pass or a restart says nothing twice.
pub fn add_event(
    db: &Database,
    watch_id: &str,
    at: i64,
    kind: &str,
    dedup: &str,
    line: &str,
    then: bool,
) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "INSERT OR IGNORE INTO watch_events (watch_id, at, kind, dedup, line, then_state) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                watch_id,
                at,
                kind,
                dedup,
                line,
                then.then_some(THEN_PENDING)
            ],
        )?;
        Ok(n == 1)
    })
}

/// A turn a watch asked for, waiting to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Then {
    pub event_id: i64,
    pub watch_id: String,
    pub kind: String,
    pub at: i64,
}

/// The oldest waiting turn, marked claimed so no second runner takes it.
pub fn claim_then(db: &Database) -> Result<Option<Then>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "UPDATE watch_events SET then_state = ?1 WHERE id = \
             (SELECT id FROM watch_events WHERE then_state = ?2 ORDER BY id LIMIT 1) \
             RETURNING id, watch_id, kind, at",
            params![THEN_CLAIMED, THEN_PENDING],
            |r| {
                Ok(Then {
                    event_id: r.get(0)?,
                    watch_id: r.get(1)?,
                    kind: r.get(2)?,
                    at: r.get(3)?,
                })
            },
        )
        .optional()?)
    })
}

/// Sets a claimed turn to `state` (back to pending, done, or dropped).
pub fn settle_then(db: &Database, event_id: i64, state: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watch_events SET then_state = ?2 WHERE id = ?1 AND then_state = ?3",
            params![event_id, state, THEN_CLAIMED],
        )?;
        Ok(())
    })
}

/// Turns claimed by a process that stopped before starting them go back to waiting.
pub fn requeue_claimed(db: &Database) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE watch_events SET then_state = ?1 WHERE then_state = ?2",
            params![THEN_PENDING, THEN_CLAIMED],
        )?;
        Ok(())
    })
}

/// Forgets watches that ended before `before`, with their events.
pub fn prune(db: &Database, before: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM watch_events WHERE watch_id IN \
             (SELECT id FROM watches WHERE ended_at IS NOT NULL AND ended_at < ?1)",
            params![before],
        )?;
        c.execute(
            "DELETE FROM watches WHERE ended_at IS NOT NULL AND ended_at < ?1",
            params![before],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new<'a>(id: &'a str) -> NewWatch<'a> {
        NewWatch {
            id,
            kind: "site",
            title: "Site",
            spec: r#"{"kind":"site","url":"https://example.com"}"#,
            then_prompt: None,
            repeats: false,
            every_secs: 600,
            created_at: 100,
            expires_at: 1000,
            deadline_at: None,
            first_check_at: 100,
            status: WATCHING,
            state: "{}",
            owner_thread: None,
        }
    }

    #[test]
    fn the_cap_an_event_said_once_and_cancel_all() {
        let db = Database::open_memory().unwrap();
        assert!(create(&db, &new("aaaaaaaa-1"), 2).unwrap().is_some());
        assert!(create(&db, &new("bbbbbbbb-1"), 2).unwrap().is_some());
        assert!(create(&db, &new("cccccccc-1"), 2).unwrap().is_none());
        assert_eq!(find(&db, "aaaa").unwrap().unwrap().id, "aaaaaaaa-1");

        assert!(add_event(&db, "aaaaaaaa-1", 5, EVENT_FIRED, "a-1", "x", true).unwrap());
        assert!(!add_event(&db, "aaaaaaaa-1", 6, EVENT_FIRED, "a-1", "x", true).unwrap());
        let then = claim_then(&db).unwrap().unwrap();
        assert!(claim_then(&db).unwrap().is_none());
        settle_then(&db, then.event_id, THEN_PENDING).unwrap();

        assert_eq!(cancel_all(&db, 200).unwrap(), 2);
        assert!(claim_then(&db).unwrap().is_none());
        assert!(open(&db).unwrap().is_empty());
        assert!(!end(&db, "aaaaaaaa-1", DONE, 201).unwrap());
        prune(&db, 201).unwrap();
        assert!(get(&db, "aaaaaaaa-1").unwrap().is_none());
    }
}
