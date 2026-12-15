//! Lanes sitting out of automatic routing after a failure a retry would share
//! (`sql/212_lane_health.sql`). A cooldown is a reading with an end time, never a ban: it lapses
//! by itself, and a passing helper check clears it early.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::Database;

pub const KIND_AUTH: &str = "auth";
pub const KIND_QUOTA: &str = "quota";
pub const KIND_SANDBOX: &str = "sandbox";

/// How long a lane sits out when nothing says when it comes back.
pub const DEFAULT_COOLDOWN_SECS: i64 = 30 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cooldown {
    pub host: String,
    pub harness: String,
    pub cooldown_until: i64,
    pub reason: String,
    pub kind: String,
    pub updated_at: i64,
}

/// Puts `harness` on `host` out of routing for [`DEFAULT_COOLDOWN_SECS`], or until `resets_at` when
/// that comes sooner. A `resets_at` already past is stale and ignored. Returns when it ends.
pub fn record_cooldown(
    db: &Database,
    host: &str,
    harness: &str,
    kind: &str,
    reason: &str,
    resets_at: Option<i64>,
    now: i64,
) -> Result<i64> {
    let mut until = now + DEFAULT_COOLDOWN_SECS;
    if let Some(reset) = resets_at.filter(|r| *r > now) {
        until = until.min(reset);
    }
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO lane_health (host, harness, cooldown_until, reason, kind, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(host, harness) DO UPDATE SET
               cooldown_until = excluded.cooldown_until,
               reason = excluded.reason,
               kind = excluded.kind,
               updated_at = excluded.updated_at",
            params![host, harness, until, reason, kind, now],
        )?;
        Ok(())
    })?;
    Ok(until)
}

const COLUMNS: &str = "host, harness, cooldown_until, reason, kind, updated_at FROM lane_health";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Cooldown> {
    Ok(Cooldown {
        host: r.get(0)?,
        harness: r.get(1)?,
        cooldown_until: r.get(2)?,
        reason: r.get(3)?,
        kind: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

/// Every cooldown still running at `now`.
pub fn active(db: &Database, now: i64) -> Result<Vec<Cooldown>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT {COLUMNS} WHERE cooldown_until > ?1 ORDER BY host, harness"
        ))?;
        let rows = stmt.query_map(params![now], from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// The cooldown of `harness` on `host` if it is still running at `now`.
pub fn active_for(db: &Database, host: &str, harness: &str, now: i64) -> Result<Option<Cooldown>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} WHERE host = ?1 AND harness = ?2 AND cooldown_until > ?3"),
            params![host, harness, now],
            from_row,
        )
        .optional()?)
    })
}

/// Ends the cooldown of `harness` on `host`. True when there was one.
pub fn clear(db: &Database, host: &str, harness: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM lane_health WHERE host = ?1 AND harness = ?2",
            params![host, harness],
        )? > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cooldown_lasts_half_an_hour_unless_the_allowance_resets_sooner() {
        let db = Database::open_memory().unwrap();
        let until =
            record_cooldown(&db, "laptop", "codex", KIND_QUOTA, "limit", None, 1_000).unwrap();
        assert_eq!(until, 1_000 + 1_800);
        // A reset in ten minutes ends it then; one in two hours does not lengthen it.
        let until = record_cooldown(
            &db,
            "laptop",
            "codex",
            KIND_QUOTA,
            "limit",
            Some(1_600),
            1_000,
        )
        .unwrap();
        assert_eq!(until, 1_600);
        let until = record_cooldown(
            &db,
            "laptop",
            "codex",
            KIND_QUOTA,
            "limit",
            Some(8_200),
            1_000,
        )
        .unwrap();
        assert_eq!(until, 2_800);
        // A reset that is already past is stale: the default stands.
        let until = record_cooldown(
            &db,
            "laptop",
            "codex",
            KIND_QUOTA,
            "limit",
            Some(500),
            1_000,
        )
        .unwrap();
        assert_eq!(until, 2_800);
    }

    #[test]
    fn only_a_running_cooldown_is_active_and_it_is_per_host_and_lane() {
        let db = Database::open_memory().unwrap();
        record_cooldown(
            &db,
            "laptop",
            "codex",
            KIND_AUTH,
            "sign-in refused",
            None,
            1_000,
        )
        .unwrap();
        let c = active_for(&db, "laptop", "codex", 1_001).unwrap().unwrap();
        assert_eq!(
            (c.kind.as_str(), c.reason.as_str()),
            ("auth", "sign-in refused")
        );
        assert_eq!(c.cooldown_until, 2_800);
        assert!(active_for(&db, "server", "codex", 1_001).unwrap().is_none());
        assert!(
            active_for(&db, "laptop", "cursor", 1_001)
                .unwrap()
                .is_none()
        );
        assert_eq!(active(&db, 1_001).unwrap().len(), 1);
        // At the end time and after, the lane is back.
        assert!(active_for(&db, "laptop", "codex", 2_800).unwrap().is_none());
        assert!(active(&db, 2_800).unwrap().is_empty());
    }

    #[test]
    fn a_new_failure_replaces_the_old_cooldown_and_clear_ends_it() {
        let db = Database::open_memory().unwrap();
        record_cooldown(&db, "laptop", "codex", KIND_AUTH, "a", None, 1_000).unwrap();
        record_cooldown(&db, "laptop", "codex", KIND_SANDBOX, "b", None, 2_000).unwrap();
        let all = active(&db, 2_001).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(
            (all[0].kind.as_str(), all[0].cooldown_until),
            ("sandbox", 3_800)
        );
        assert!(clear(&db, "laptop", "codex").unwrap());
        assert!(!clear(&db, "laptop", "codex").unwrap());
        assert!(active(&db, 2_001).unwrap().is_empty());
    }

    #[test]
    fn a_kind_outside_the_three_is_refused() {
        let db = Database::open_memory().unwrap();
        assert!(record_cooldown(&db, "laptop", "codex", "mood", "x", None, 1).is_err());
    }
}
