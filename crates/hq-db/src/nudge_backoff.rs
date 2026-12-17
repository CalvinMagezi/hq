//! A source the owner keeps leaving unread stops for a while.
//!
//! HQ's tips and its daily brief are worth raising only while they get read. When the owner has
//! left the last [`IGNORED_TO_BACK_OFF`] items of one such source unread (never opened, never
//! tapped, or cleared without a look), the next one is held back until the newest of those is
//! [`BACK_OFF_DAYS`] old. After that one item gets through as a probe: if it is read, the source is
//! back to normal, if not, it waits another stretch.
//!
//! Bounded on purpose. Only the sources in [`hq_core::types::BACK_OFF_SOURCES`] can back off, never
//! anything broken or asked of the owner; items younger than [`YOUNG_HOURS`] are not judged, since
//! the owner has had no time to open them; and nothing is deleted or learned beyond the three
//! rows themselves. It reads the inbox's own `read_at` and `engagement`, so it adds no table, and
//! like the rest of the adoption data it never leaves the device
//! (`docs/security/ADOPTION_DATA.md`).

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use hq_core::types::BACK_OFF_SOURCES;
use rusqlite::{Connection, params};

/// Unread items in a row that stop a source.
pub const IGNORED_TO_BACK_OFF: usize = 3;
/// An item newer than this has not had a fair chance to be read.
pub const YOUNG_HOURS: i64 = 48;
/// How long after the newest ignored item the source stays quiet.
pub const BACK_OFF_DAYS: i64 = 14;

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339()
}

fn parse(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// Whether the owner has ignored `source` enough, as of `now`, that its next item is held back.
/// Always false for a source outside [`BACK_OFF_SOURCES`].
pub fn backed_off(conn: &Connection, source: &str, now: DateTime<Utc>) -> Result<bool> {
    if !BACK_OFF_SOURCES.contains(&source) {
        return Ok(false);
    }
    let cutoff = ts(now - Duration::hours(YOUNG_HOURS));
    let rows: Vec<(String, bool)> = conn
        .prepare(
            "SELECT created_at,
                    (read_at IS NULL AND state != 'engaged'
                     AND COALESCE(engagement, 'dismissed') = 'dismissed')
             FROM value_items
             WHERE source_task = ?1 AND created_at <= ?2
             ORDER BY created_at DESC LIMIT ?3",
        )?
        .query_map(params![source, cutoff, IGNORED_TO_BACK_OFF as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if rows.len() < IGNORED_TO_BACK_OFF || rows.iter().any(|(_, ignored)| !ignored) {
        return Ok(false);
    }
    let Some(newest) = rows.first().and_then(|(at, _)| parse(at)) else {
        return Ok(false);
    };
    Ok(now < newest + Duration::days(BACK_OFF_DAYS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ADOPTION_DIGEST_SOURCE, BACKUP_DIGEST_SOURCE, DAILY_BRIEF_SOURCE};

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::migrations::run(&c).unwrap();
        c
    }

    fn put(c: &Connection, source: &str, age_days: i64, read: bool, now: DateTime<Utc>) {
        let at = ts(now - Duration::days(age_days));
        c.execute(
            "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at, read_at)
             VALUES (?1, ?2, 'fyi', 't', 'b', 'delivered', ?3, ?4)",
            params![
                uuid::Uuid::new_v4().to_string(),
                source,
                at,
                read.then(|| at.clone())
            ],
        )
        .unwrap();
    }

    #[test]
    fn three_unread_in_a_row_hold_the_next_one() {
        let c = conn();
        let now = Utc::now();
        for age in [21, 14, 7] {
            put(&c, ADOPTION_DIGEST_SOURCE, age, false, now);
        }
        assert!(backed_off(&c, ADOPTION_DIGEST_SOURCE, now).unwrap());
    }

    #[test]
    fn one_read_item_among_the_last_three_clears_it() {
        let c = conn();
        let now = Utc::now();
        put(&c, ADOPTION_DIGEST_SOURCE, 21, false, now);
        put(&c, ADOPTION_DIGEST_SOURCE, 14, true, now);
        put(&c, ADOPTION_DIGEST_SOURCE, 7, false, now);
        assert!(!backed_off(&c, ADOPTION_DIGEST_SOURCE, now).unwrap());
    }

    #[test]
    fn fewer_than_three_are_never_enough() {
        let c = conn();
        let now = Utc::now();
        put(&c, ADOPTION_DIGEST_SOURCE, 14, false, now);
        put(&c, ADOPTION_DIGEST_SOURCE, 7, false, now);
        assert!(!backed_off(&c, ADOPTION_DIGEST_SOURCE, now).unwrap());
    }

    #[test]
    fn a_young_item_is_not_judged_and_a_probe_comes_after_the_back_off() {
        let c = conn();
        let now = Utc::now();
        // Three ignored daily briefs, then one raised an hour ago: the new one has had no time.
        for age in [5, 4, 3] {
            put(&c, DAILY_BRIEF_SOURCE, age, false, now);
        }
        c.execute(
            "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at)
             VALUES ('young', ?1, 'fyi', 't', 'b', 'delivered', ?2)",
            params![DAILY_BRIEF_SOURCE, ts(now - Duration::hours(1))],
        )
        .unwrap();
        assert!(backed_off(&c, DAILY_BRIEF_SOURCE, now).unwrap());
        // Two weeks after the newest judged item it lets one through.
        let later = now + Duration::days(BACK_OFF_DAYS);
        assert!(!backed_off(&c, DAILY_BRIEF_SOURCE, later).unwrap());
    }

    #[test]
    fn something_broken_is_never_backed_off() {
        let c = conn();
        let now = Utc::now();
        for age in [21, 14, 7] {
            put(&c, BACKUP_DIGEST_SOURCE, age, false, now);
        }
        assert!(!backed_off(&c, BACKUP_DIGEST_SOURCE, now).unwrap());
    }

    #[test]
    fn a_tapped_item_counts_as_read() {
        let c = conn();
        let now = Utc::now();
        for age in [21, 14, 7] {
            put(&c, ADOPTION_DIGEST_SOURCE, age, false, now);
        }
        c.execute(
            "UPDATE value_items SET state = 'engaged', engagement = 'engaged'
             WHERE id = (SELECT id FROM value_items ORDER BY created_at DESC LIMIT 1)",
            [],
        )
        .unwrap();
        assert!(!backed_off(&c, ADOPTION_DIGEST_SOURCE, now).unwrap());
    }
}
