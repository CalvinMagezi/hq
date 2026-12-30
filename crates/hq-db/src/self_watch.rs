//! What HQ sees of itself (`sql/281_self_watch.sql`): faults in its own apps, how long its pages
//! took, which builds have run, how full the disks are and what the owner has been told. The rows
//! name places and count; they never hold what a note, a message or a page said. Read by
//! `hq_tools::kept::release` and `::room`. Stays on the device.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use crate::Database;

/// A fault is remembered this long after it was last seen.
const FAULT_DAYS: i64 = 30;
/// Route times are kept long enough to hold a week's baseline and a day beside it.
const ROUTE_HOURS: i64 = 15 * 24;
const DISK_DAYS: i64 = 30;
/// Most different faults kept, so a page stuck in a loop cannot fill the table.
const MAX_FAULTS: i64 = 500;

/// One fault in one build, or (from [`faults`]) across all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub fingerprint: String,
    pub kind: String,
    pub place: String,
    pub what: String,
    pub first_build: String,
    pub last_build: String,
    pub first_at: i64,
    pub last_at: i64,
    pub count: i64,
}

/// Counts `count` more of a fault in `build`, the last one at `at`.
pub fn note_fault(
    db: &Database,
    fingerprint: &str,
    build: &str,
    kind: &str,
    place: &str,
    what: &str,
    at: i64,
) -> Result<()> {
    db.with_conn(|c| {
        let known: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM self_faults WHERE fingerprint = ?1 AND build = ?2)",
            params![fingerprint, build],
            |r| r.get(0),
        )?;
        let rows: i64 = c.query_row("SELECT COUNT(*) FROM self_faults", [], |r| r.get(0))?;
        if !known && rows >= MAX_FAULTS {
            return Ok(());
        }
        c.execute(
            "INSERT INTO self_faults (fingerprint, build, kind, place, what, first_at, last_at, count) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 1) \
             ON CONFLICT(fingerprint, build) DO UPDATE SET \
             count = self_faults.count + 1, place = excluded.place, \
             first_at = MIN(self_faults.first_at, excluded.first_at), \
             last_at = MAX(self_faults.last_at, excluded.last_at)",
            params![fingerprint, build, kind, place, what, at],
        )?;
        Ok(())
    })
}

/// Every fault seen since `since`, one row each with its first and last build.
pub fn faults(db: &Database, since: i64) -> Result<Vec<Fault>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT f.fingerprint, f.kind, \
               (SELECT place FROM self_faults p WHERE p.fingerprint = f.fingerprint \
                ORDER BY p.last_at DESC LIMIT 1), \
               f.what, \
               (SELECT build FROM self_faults p WHERE p.fingerprint = f.fingerprint \
                ORDER BY p.first_at, p.rowid LIMIT 1), \
               (SELECT build FROM self_faults p WHERE p.fingerprint = f.fingerprint \
                ORDER BY p.last_at DESC, p.rowid DESC LIMIT 1), \
               MIN(f.first_at), MAX(f.last_at), SUM(f.count) \
             FROM self_faults f GROUP BY f.fingerprint HAVING MAX(f.last_at) >= ?1 \
             ORDER BY MIN(f.first_at), f.fingerprint",
        )?;
        let rows = stmt.query_map(params![since], |r| {
            Ok(Fault {
                fingerprint: r.get(0)?,
                kind: r.get(1)?,
                place: r.get(2)?,
                what: r.get(3)?,
                first_build: r.get(4)?,
                last_build: r.get(5)?,
                first_at: r.get(6)?,
                last_at: r.get(7)?,
                count: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// What one route did in one span of time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteTotals {
    /// Reads that were timed.
    pub calls: i64,
    pub total_ms: i64,
    /// Every call, and how many of them HQ failed (a 5xx).
    pub requests: i64,
    pub failed: i64,
}

/// Adds `add` to `route` in the hour that holds `at`.
pub fn add_route_times(db: &Database, at: i64, route: &str, add: &RouteTotals) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO self_route_times (hour, route, calls, total_ms, requests, failed) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(hour, route) DO UPDATE SET \
             calls = calls + excluded.calls, total_ms = total_ms + excluded.total_ms, \
             requests = requests + excluded.requests, failed = failed + excluded.failed",
            params![
                at / 3600,
                route,
                add.calls,
                add.total_ms,
                add.requests,
                add.failed
            ],
        )?;
        Ok(())
    })
}

/// Each route's totals for the hours in `[from, to)`.
pub fn route_times(db: &Database, from: i64, to: i64) -> Result<Vec<(String, RouteTotals)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT route, SUM(calls), SUM(total_ms), SUM(requests), SUM(failed) \
             FROM self_route_times WHERE hour >= ?1 AND hour < ?2 GROUP BY route ORDER BY route",
        )?;
        let rows = stmt.query_map(params![from / 3600, to / 3600], |r| {
            Ok((
                r.get(0)?,
                RouteTotals {
                    calls: r.get(1)?,
                    total_ms: r.get(2)?,
                    requests: r.get(3)?,
                    failed: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Calls and failures of each tool between `from` and `to`, from the usage log.
pub fn tool_calls(db: &Database, from: i64, to: i64) -> Result<Vec<(String, i64, i64)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT tool_name, COUNT(*), SUM(CASE WHEN success = 0 AND {TOOL_AT_FAULT} \
               THEN 1 ELSE 0 END) \
             FROM tool_usage WHERE timestamp >= ?1 AND timestamp < ?2 GROUP BY tool_name \
             ORDER BY tool_name"
        ))?;
        let rows = stmt.query_map(params![from, to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// A failed call that was the tool's own doing: not one it refused, and not one asked wrongly.
const TOOL_AT_FAULT: &str = "COALESCE(error_class, '') \
     NOT IN ('denied', 'refused', 'cancelled', 'invalid_arguments', 'not_found')";

/// The messages of the calls [`tool_calls`] counts as failed, newest first, at most 200.
pub fn tool_errors(db: &Database, tool: &str, from: i64, to: i64) -> Result<Vec<String>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT error_msg FROM tool_usage \
             WHERE tool_name = ?1 AND timestamp >= ?2 AND timestamp < ?3 AND success = 0 \
               AND error_msg IS NOT NULL AND {TOOL_AT_FAULT} \
             ORDER BY timestamp DESC LIMIT 200"
        ))?;
        let rows = stmt.query_map(params![tool, from, to], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// `build` is running at `now`.
pub fn note_build(db: &Database, build: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO self_builds (build, first_at, last_at) VALUES (?1, ?2, ?2) \
             ON CONFLICT(build) DO UPDATE SET \
             first_at = MIN(self_builds.first_at, excluded.first_at), \
             last_at = MAX(self_builds.last_at, excluded.last_at)",
            params![build, now],
        )?;
        Ok(())
    })
}

/// Whether a build first run after `after` has been running since before `before`.
pub fn newer_build_since(db: &Database, after: i64, before: i64) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM self_builds WHERE first_at > ?1 AND first_at <= ?2)",
            params![after, before],
            |r| r.get(0),
        )?)
    })
}

/// The least free space on `subject` in the day that holds `at`.
pub fn note_disk(db: &Database, subject: &str, at: i64, free_bytes: u64) -> Result<()> {
    let free = i64::try_from(free_bytes).unwrap_or(i64::MAX);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO self_disk (subject, day, free_bytes) VALUES (?1, ?2, ?3) \
             ON CONFLICT(subject, day) DO UPDATE SET \
             free_bytes = MIN(self_disk.free_bytes, excluded.free_bytes)",
            params![subject, at / 86_400, free],
        )?;
        Ok(())
    })
}

/// `(day, least free bytes)` for `subject` since `from`, oldest first.
pub fn disk_days(db: &Database, subject: &str, from: i64) -> Result<Vec<(i64, i64)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT day, free_bytes FROM self_disk WHERE subject = ?1 AND day >= ?2 ORDER BY day",
        )?;
        let rows = stmt.query_map(params![subject, from / 86_400], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Records that the owner was told about `key`.
pub fn note_told(db: &Database, key: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO self_told (key, at) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET at = excluded.at",
            params![key, now],
        )?;
        Ok(())
    })
}

/// When the owner was told about `key`.
pub fn told_at(db: &Database, key: &str) -> Result<Option<i64>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT at FROM self_told WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?)
    })
}

/// The latest time the owner was told anything whose key starts with `prefix`.
pub fn last_told(db: &Database, prefix: &str) -> Result<Option<i64>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT MAX(at) FROM self_told WHERE substr(key, 1, length(?1)) = ?1",
            params![prefix],
            |r| r.get(0),
        )?)
    })
}

/// What `key` was about has come right, so a later return may be said again.
pub fn forget_told(db: &Database, key: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute("DELETE FROM self_told WHERE key = ?1", params![key])?;
        Ok(())
    })
}

/// Whether an item with `dedup_key` from `source` is in the inbox, dismissed ones included.
pub fn item_raised(db: &Database, source: &str, dedup_key: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM value_items WHERE source_task = ?1 AND dedup_key = ?2 \
             AND state IN ('pending','routed','delivered','dismissed'))",
            params![source, dedup_key],
            |r| r.get(0),
        )?)
    })
}

/// Takes the open items of `source` whose key starts with `prefix` out of Needs you: what they
/// said has come right.
pub fn expire_items(db: &Database, source: &str, prefix: &str, now: i64) -> Result<usize> {
    let at = chrono::DateTime::from_timestamp(now, 0)
        .unwrap_or_default()
        .to_rfc3339();
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE value_items SET state = 'expired', expired_reason = 'came_right', \
             expired_at = ?3 WHERE source_task = ?1 AND substr(dedup_key, 1, length(?2)) = ?2 \
             AND state IN ('pending','routed','delivered','dismissed')",
            params![source, prefix, at],
        )?)
    })
}

/// Drops what is too old to matter.
pub fn prune(db: &Database, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM self_faults WHERE last_at < ?1",
            params![now - FAULT_DAYS * 86_400],
        )?;
        c.execute(
            "DELETE FROM self_route_times WHERE hour < ?1",
            params![now / 3600 - ROUTE_HOURS],
        )?;
        c.execute(
            "DELETE FROM self_disk WHERE day < ?1",
            params![now / 86_400 - DISK_DAYS],
        )?;
        c.execute(
            "DELETE FROM self_builds WHERE last_at < ?1",
            params![now - FAULT_DAYS * 86_400],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_memory().unwrap()
    }

    #[test]
    fn a_fault_counts_across_builds_and_keeps_the_first_and_last() {
        let db = db();
        note_fault(&db, "f", "main.1", "crash", "a.rs:1", "panic", 100).unwrap();
        note_fault(&db, "f", "main.1", "crash", "a.rs:1", "panic", 150).unwrap();
        note_fault(&db, "f", "main.2", "crash", "a.rs:2", "panic", 300).unwrap();
        let all = faults(&db, 0).unwrap();
        assert_eq!(all.len(), 1);
        let f = &all[0];
        assert_eq!((f.count, f.first_at, f.last_at), (3, 100, 300));
        assert_eq!(
            (f.first_build.as_str(), f.last_build.as_str()),
            ("main.1", "main.2")
        );
        assert_eq!(f.place, "a.rs:2", "the latest place");
        assert!(faults(&db, 301).unwrap().is_empty());
    }

    #[test]
    fn route_times_add_up_by_hour_and_disk_keeps_the_low_point() {
        let db = db();
        let one = RouteTotals {
            calls: 1,
            total_ms: 40,
            requests: 1,
            failed: 0,
        };
        add_route_times(&db, 3600, "/api/x", &one).unwrap();
        add_route_times(&db, 3700, "/api/x", &one).unwrap();
        add_route_times(&db, 7200, "/api/x", &one).unwrap();
        let first = route_times(&db, 3600, 7200).unwrap();
        assert_eq!((first[0].1.calls, first[0].1.total_ms), (2, 80));
        note_disk(&db, "mac", 86_400, 90).unwrap();
        note_disk(&db, "mac", 86_500, 70).unwrap();
        note_disk(&db, "mac", 86_600, 80).unwrap();
        assert_eq!(disk_days(&db, "mac", 0).unwrap(), vec![(1, 70)]);
    }
}
