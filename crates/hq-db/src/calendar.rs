//! The owner's calendar as this device last saw it (`sql/252_calendar_events.sql`).

use std::collections::HashSet;

use anyhow::Result;
use rusqlite::{Connection, Row, params};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub account: String,
    pub event_id: String,
    /// The recurring series, or empty.
    pub series_id: String,
    pub title: String,
    pub starts_at: i64,
    pub ends_at: i64,
    pub all_day: bool,
    pub attendees: Vec<String>,
    pub link: String,
}

const COLS: &str =
    "account, event_id, series_id, title, starts_at, ends_at, all_day, attendees, link";

fn event(r: &Row) -> rusqlite::Result<Event> {
    let attendees: String = r.get(7)?;
    Ok(Event {
        account: r.get(0)?,
        event_id: r.get(1)?,
        series_id: r.get(2)?,
        title: r.get(3)?,
        starts_at: r.get(4)?,
        ends_at: r.get(5)?,
        all_day: r.get(6)?,
        attendees: serde_json::from_str(&attendees).unwrap_or_default(),
        link: r.get(8)?,
    })
}

/// Writes what one read of `account` returned for the window `[from, to)`. Events are matched by
/// id, so a moved one moves. With `complete`, an event of this account that lies in the window and
/// was not returned is gone (cancelled or moved out), and is removed.
pub fn replace_window(
    conn: &Connection,
    account: &str,
    from: i64,
    to: i64,
    events: &[Event],
    complete: bool,
    now: i64,
) -> Result<usize> {
    for e in events {
        conn.execute(
            "INSERT INTO calendar_events \
             (account, event_id, series_id, title, starts_at, ends_at, all_day, attendees, link, seen_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT (account, event_id) DO UPDATE SET series_id = excluded.series_id, \
             title = excluded.title, starts_at = excluded.starts_at, ends_at = excluded.ends_at, \
             all_day = excluded.all_day, attendees = excluded.attendees, link = excluded.link, \
             seen_at = excluded.seen_at",
            params![
                account,
                e.event_id,
                e.series_id,
                e.title,
                e.starts_at,
                e.ends_at,
                e.all_day,
                serde_json::to_string(&e.attendees)?,
                e.link,
                now
            ],
        )?;
    }
    if !complete {
        return Ok(0);
    }
    let kept: HashSet<&str> = events.iter().map(|e| e.event_id.as_str()).collect();
    let mut removed = 0;
    for old in between(conn, from, to)? {
        if old.account == account && !kept.contains(old.event_id.as_str()) {
            removed += conn.execute(
                "DELETE FROM calendar_events WHERE account = ?1 AND event_id = ?2",
                params![account, old.event_id],
            )?;
        }
    }
    Ok(removed)
}

/// Events that overlap `[from, to)`, earliest first.
pub fn between(conn: &Connection, from: i64, to: i64) -> Result<Vec<Event>> {
    let sql = format!(
        "SELECT {COLS} FROM calendar_events WHERE starts_at < ?2 AND ends_at > ?1 \
         ORDER BY starts_at, account, event_id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![from, to], event)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Drops events that ended before `before`, and every event of an account no longer listed.
pub fn prune(conn: &Connection, before: i64, accounts: &[&str]) -> Result<usize> {
    let mut removed = conn.execute(
        "DELETE FROM calendar_events WHERE ends_at < ?1",
        params![before],
    )?;
    let mut stmt = conn.prepare("SELECT DISTINCT account FROM calendar_events")?;
    let held: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for account in held.iter().filter(|a| !accounts.contains(&a.as_str())) {
        removed += conn.execute(
            "DELETE FROM calendar_events WHERE account = ?1",
            params![account],
        )?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, starts_at: i64) -> Event {
        Event {
            account: "work".into(),
            event_id: id.into(),
            series_id: String::new(),
            title: format!("Meeting {id}"),
            starts_at,
            ends_at: starts_at + 60,
            all_day: false,
            attendees: vec!["Ada".into()],
            link: String::new(),
        }
    }

    #[test]
    fn a_moved_event_moves_and_a_vanished_one_goes() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let c = &conn;
        let check = || -> Result<()> {
            replace_window(c, "work", 0, 1000, &[ev("a", 100), ev("b", 200)], true, 1)?;
            replace_window(c, "work", 0, 1000, &[ev("a", 500)], true, 2)?;
            let now: Vec<(String, i64)> = between(c, 0, 1000)?
                .into_iter()
                .map(|e| (e.event_id, e.starts_at))
                .collect();
            assert_eq!(now, vec![("a".to_string(), 500)]);
            // A partial read removes nothing.
            replace_window(c, "work", 0, 1000, &[], false, 3)?;
            assert_eq!(between(c, 0, 1000)?.len(), 1);
            assert_eq!(prune(c, 0, &[])?, 1, "an unlisted account is forgotten");
            Ok(())
        };
        check().unwrap();
    }
}
