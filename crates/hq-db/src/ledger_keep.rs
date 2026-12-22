//! How long the agent ledger keeps rows, and the one way it lets go of them.
//!
//! A read (a task or note opened, a search) stays 90 days. Anything else stays 365 days. Before a
//! row goes it is copied into its month's file under `_data/ledger/` (`hq_tools::trace_export`),
//! so age takes rows out of the database and not out of the record. The database trigger enforces
//! both floors (`sql/254_ledger_prune.sql`); the cut-offs here only choose what to try.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, params};

use crate::ledger::{self, Row};

/// Days a read row stays in the database.
pub const READ_DAYS: i64 = 90;
/// Days every other row stays in the database.
pub const WRITE_DAYS: i64 = 365;

/// The month a ledger time falls in, as `YYYY-MM`.
pub fn month_of(at: &str) -> &str {
    at.get(..7).unwrap_or(at)
}

/// Months that have ended and still hold rows, oldest first. The month in progress is never
/// listed: its file would be written before the month is whole.
pub fn closed_months(conn: &Connection, now: DateTime<Utc>) -> Result<Vec<String>> {
    let current = ledger::format_time(now)[..7].to_string();
    let months = conn
        .prepare(
            "SELECT DISTINCT substr(at, 1, 7) AS month FROM hq_ledger
              WHERE substr(at, 1, 7) < ?1 ORDER BY month",
        )?
        .query_map(params![current], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(months)
}

/// Up to `limit` rows of one month with an id above `after`, oldest first.
pub fn month_rows_after(
    conn: &Connection,
    month: &str,
    after: i64,
    limit: usize,
) -> Result<Vec<Row>> {
    let rows = conn
        .prepare(
            "SELECT id, at, kind, actor, agent_session, client, trace_id, span_id, parent_span_id,
                    batch_id, tool, subject_kind, subject_id, ok, detail
               FROM hq_ledger WHERE substr(at, 1, 7) = ?1 AND id > ?2
              ORDER BY id ASC LIMIT ?3",
        )?
        .query_map(params![month, after, limit as i64], ledger::row_of)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Delete the rows of one month that are past their retention, up to and including `upto` (the
/// last id already written to the month's file). Returns how many went. The gate is opened and
/// closed inside one transaction, so a failure leaves the ledger append-only.
pub fn prune_exported(
    conn: &Connection,
    month: &str,
    upto: i64,
    now: DateTime<Utc>,
) -> Result<usize> {
    let read_cut = ledger::format_time(now - Duration::days(READ_DAYS));
    let write_cut = ledger::format_time(now - Duration::days(WRITE_DAYS));
    let tx = crate::write_tx::immediate(conn)?;
    tx.execute("UPDATE hq_ledger_prune_gate SET open = 1 WHERE id = 1", [])?;
    let gone = tx.execute(
        "DELETE FROM hq_ledger
          WHERE substr(at, 1, 7) = ?1 AND id <= ?2
            AND ((kind IN ('open', 'search') AND at < ?3) OR at < ?4)",
        params![month, upto, read_cut, write_cut],
    )?;
    tx.execute("UPDATE hq_ledger_prune_gate SET open = 0 WHERE id = 1", [])?;
    tx.commit()?;
    Ok(gone)
}

#[cfg(test)]
mod tests;
