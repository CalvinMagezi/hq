//! How busy chat was: replies running at once and model calls per hour, so the owner can see what
//! running chats beside each other costs. Counts only.

use anyhow::Result;
use rusqlite::{Connection, params};

/// Hours of peaks kept.
const KEEP_HOURS: i64 = 14 * 24;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnLoad {
    /// Most replies running at once.
    pub at_once: i64,
    /// Model calls in the busiest hour. A coding agent's own calls are not HQ's and not counted.
    pub busiest_hour_calls: i64,
}

/// Notes that `running` replies are running at `now` (Unix seconds).
pub fn note(conn: &Connection, running: i64, now: i64) -> Result<()> {
    let hour = now / 3600;
    conn.execute(
        "INSERT INTO chat_turn_peaks (hour, peak) VALUES (?1, ?2)
         ON CONFLICT(hour) DO UPDATE SET peak = MAX(peak, excluded.peak)",
        params![hour, running],
    )?;
    conn.execute(
        "DELETE FROM chat_turn_peaks WHERE hour < ?1",
        [hour - KEEP_HOURS],
    )?;
    Ok(())
}

/// The load from `from` up to `to`, Unix seconds.
pub fn between(conn: &Connection, from: i64, to: i64) -> Result<TurnLoad> {
    let at_once = conn.query_row(
        "SELECT COALESCE(MAX(peak), 0) FROM chat_turn_peaks WHERE hour >= ?1 AND hour <= ?2",
        params![from / 3600, to / 3600],
        |r| r.get(0),
    )?;
    let busiest_hour_calls = conn.query_row(
        "SELECT COALESCE(MAX(n), 0) FROM (
            SELECT COUNT(*) AS n FROM task_outcomes
             WHERE recorded_at >= ?1 AND recorded_at < ?2 AND external_id IS NULL
             GROUP BY recorded_at / 3600)",
        params![from, to],
        |r| r.get(0),
    )?;
    Ok(TurnLoad {
        at_once,
        busiest_hour_calls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::task_outcomes::{self, TaskOutcome};

    #[test]
    fn the_peak_and_the_busiest_hour_are_read_from_the_window() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            note(c, 1, 7200)?;
            note(c, 3, 7300)?;
            note(c, 2, 7400)?;
            for at in [7200, 7201, 11_000] {
                let mut call = TaskOutcome::now("s", 0, "m", "p", "chat");
                call.recorded_at = at;
                task_outcomes::insert(c, &call)?;
            }
            assert_eq!(
                between(c, 7200, 14_400)?,
                TurnLoad {
                    at_once: 3,
                    busiest_hour_calls: 2
                }
            );
            assert_eq!(between(c, 100_000, 200_000)?, TurnLoad::default());
            Ok(())
        })
        .unwrap();
    }
}
