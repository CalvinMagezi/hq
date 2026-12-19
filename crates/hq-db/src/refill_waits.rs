//! Work that waits for a lane (`sql/225_refill_waits.sql`).
//!
//! The pipeline refills a freed slot from the card's initiative. When no agent can take the work
//! right now (all spent, resting or full), the start fails and, before this, nothing tried again
//! until another slot freed. A wait remembers it: a periodic pass reads [`due`] and retries, at
//! growing gaps, until the work starts, the queue is empty, the card ends or [`GIVE_UP_SECS`]
//! pass. Counts and times only.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

/// A wait older than this is dropped, with one line to the chat.
pub const GIVE_UP_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub card_id: String,
    pub initiative: String,
    pub thread: String,
    pub since: i64,
    pub next_at: i64,
    pub tries: i64,
}

/// Seconds until the next try after `tries` tries: 2, 5, 10, 20 minutes, then every 30.
pub fn gap_secs(tries: i64) -> i64 {
    match tries {
        i64::MIN..=0 => 120,
        1 => 300,
        2 => 600,
        3 => 1200,
        _ => 1800,
    }
}

/// Remembers that the initiative's work waits for a lane. True the first time, so the chat is told
/// once; a later call (from another refill that also failed) keeps `since` and the schedule.
pub fn note(db: &Database, card: &str, initiative: &str, thread: &str, now: i64) -> Result<bool> {
    note_by(db, card, initiative, thread, now, None)
}

/// The next try for a wait that knows when a lane opens again: the earlier of the usual gap and
/// the opening (plus a few seconds), never sooner than a minute from now so a reading that is
/// already past cannot make the pass spin.
pub fn next_try(now: i64, gap: i64, opening: Option<i64>) -> i64 {
    let by_gap = now + gap;
    match opening {
        Some(at) => (at + OPENING_SLACK_SECS)
            .min(by_gap)
            .max(now + MIN_GAP_SECS),
        None => by_gap,
    }
}

const OPENING_SLACK_SECS: i64 = 30;
const MIN_GAP_SECS: i64 = 60;

/// [`note`], with the time a lane is known to open again when there is one (`next_try`).
pub fn note_by(
    db: &Database,
    card: &str,
    initiative: &str,
    thread: &str,
    now: i64,
    opening: Option<i64>,
) -> Result<bool> {
    db.with_conn(|c| {
        let added = c.execute(
            "INSERT OR IGNORE INTO refill_waits (card_id, initiative, thread, since, next_at, tries)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            params![card, initiative, thread, now, next_try(now, gap_secs(0), opening)],
        )?;
        Ok(added > 0)
    })
}

/// The waits whose next try is due.
pub fn due(db: &Database, now: i64) -> Result<Vec<Wait>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT card_id, initiative, thread, since, next_at, tries FROM refill_waits
             WHERE next_at <= ?1 ORDER BY since",
        )?;
        let rows = stmt.query_map(params![now], |r| {
            Ok(Wait {
                card_id: r.get(0)?,
                initiative: r.get(1)?,
                thread: r.get(2)?,
                since: r.get(3)?,
                next_at: r.get(4)?,
                tries: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// A try found the lanes still unusable: schedule the next one further out.
pub fn tried_again_later(db: &Database, w: &Wait, now: i64) -> Result<()> {
    tried_again_by(db, w, now, None)
}

/// [`tried_again_later`], waking at the time a lane opens again when that comes before the gap.
pub fn tried_again_by(db: &Database, w: &Wait, now: i64, opening: Option<i64>) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE refill_waits SET tries = tries + 1, next_at = ?3
             WHERE card_id = ?1 AND initiative = ?2",
            params![
                w.card_id,
                w.initiative,
                next_try(now, gap_secs(w.tries + 1), opening)
            ],
        )?;
        Ok(())
    })
}

pub fn clear(db: &Database, card: &str, initiative: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM refill_waits WHERE card_id = ?1 AND initiative = ?2",
            params![card, initiative],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_noted_once_comes_due_and_backs_off() {
        let db = Database::open_memory().unwrap();
        assert!(note(&db, "c1", "in-1", "t1", 1_000).unwrap());
        assert!(!note(&db, "c1", "in-1", "t1", 1_050).unwrap(), "told once");
        assert!(due(&db, 1_100).unwrap().is_empty());
        let w = due(&db, 1_121).unwrap().remove(0);
        assert_eq!((w.since, w.tries), (1_000, 0));
        tried_again_later(&db, &w, 1_121).unwrap();
        assert!(due(&db, 1_121 + 299).unwrap().is_empty());
        let w = due(&db, 1_121 + 300).unwrap().remove(0);
        assert_eq!(w.tries, 1);
        clear(&db, "c1", "in-1").unwrap();
        assert!(due(&db, i64::MAX).unwrap().is_empty());
    }

    #[test]
    fn the_gap_grows_and_stops_at_half_an_hour() {
        let gaps: Vec<i64> = (0..6).map(gap_secs).collect();
        assert_eq!(gaps, [120, 300, 600, 1200, 1800, 1800]);
    }
    #[test]
    fn a_known_opening_sets_the_next_try_but_never_spins_and_never_waits_past_the_gap() {
        let now = 1_000_000;
        // No opening known: the usual gap.
        assert_eq!(next_try(now, 1800, None), now + 1800);
        // A lane opens in 10 minutes: try just after it, not at the 30 minute gap.
        assert_eq!(next_try(now, 1800, Some(now + 600)), now + 630);
        // A lane opens in three hours: the gap still bounds the wait, so a rest that ends sooner
        // for another reason is found.
        assert_eq!(next_try(now, 1800, Some(now + 10_800)), now + 1800);
        // A reading already past, or seconds away: never sooner than a minute from now.
        assert_eq!(next_try(now, 1800, Some(now - 500)), now + 60);
        assert_eq!(next_try(now, 1800, Some(now + 5)), now + 60);
    }
}
