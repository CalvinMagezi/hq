//! When the owner was last seen (`sql/228_owner_presence.sql`).
//!
//! The in-memory "looking" beacons say whether a screen shows the chat right now. Nothing kept
//! when the owner was last here, so HQ could not tell that he had left. This is that record: one
//! row per device, written when the owner sends a message, answers a card, brings the app to the
//! front or a screen shows the chat, and at most once a minute per device. The newest row is
//! `last_seen`. A time and a kind only; the table is device only and never leaves the machine.

use anyhow::Result;
use rusqlite::{Connection, params};

/// A device's row is rewritten at most this often.
pub const MIN_GAP_SECS: i64 = 60;
const MAX_DEVICE_CHARS: usize = 64;

/// The owner wrote a chat message.
pub const KIND_MESSAGE: &str = "message";
/// The owner answered a card or a notification.
pub const KIND_ANSWER: &str = "answer";
/// A screen shows the chat (the app is in front).
pub const KIND_LOOKING: &str = "looking";

/// Notes that the owner was seen on `device` at `now`. Writes only when the device's row is older
/// than [`MIN_GAP_SECS`] (or new), and says whether it wrote.
pub fn touch(conn: &Connection, device: &str, kind: &str, now: i64) -> Result<bool> {
    let device: String = device.chars().take(MAX_DEVICE_CHARS).collect();
    if device.is_empty() {
        return Ok(false);
    }
    let changed = conn.execute(
        "INSERT INTO owner_presence (device, last_seen_at, kind) VALUES (?1, ?2, ?3)
         ON CONFLICT(device) DO UPDATE SET last_seen_at = excluded.last_seen_at, kind = excluded.kind
         WHERE excluded.last_seen_at - owner_presence.last_seen_at >= ?4",
        params![device, now, kind, MIN_GAP_SECS],
    )?;
    Ok(changed > 0)
}

/// The newest time the owner was seen on any device, in unix seconds.
pub fn last_seen(conn: &Connection) -> Result<Option<i64>> {
    Ok(
        conn.query_row("SELECT MAX(last_seen_at) FROM owner_presence", [], |r| {
            r.get::<_, Option<i64>>(0)
        })?,
    )
}

/// Whether the owner has shown no sign for `away_secs` (never seen counts as away).
pub fn is_away(conn: &Connection, now: i64, away_secs: i64) -> Result<bool> {
    Ok(last_seen(conn)?.is_none_or(|at| now - at >= away_secs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn a_device_row_is_written_at_most_once_a_minute() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(last_seen(c)?, None);
            assert!(is_away(c, 1_000, 1_200)?);
            assert!(touch(c, "phone", KIND_LOOKING, 1_000)?);
            // Inside the minute: nothing is written, the time stays.
            assert!(!touch(c, "phone", KIND_MESSAGE, 1_030)?);
            assert_eq!(last_seen(c)?, Some(1_000));
            assert!(touch(c, "phone", KIND_MESSAGE, 1_060)?);
            assert_eq!(last_seen(c)?, Some(1_060));
            // Another device has its own row; the newest counts.
            assert!(touch(c, "laptop", KIND_ANSWER, 1_070)?);
            assert_eq!(last_seen(c)?, Some(1_070));
            assert!(!is_away(c, 1_100, 1_200)?);
            assert!(is_away(c, 2_300, 1_200)?);
            assert!(!touch(c, "", KIND_ANSWER, 5_000)?);
            Ok(())
        })
        .unwrap();
    }
}
