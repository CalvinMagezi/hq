//! Which model providers have stopped taking HQ's calls, read from the record every call leaves in
//! `task_outcomes`. Nothing is asked of a provider to find out.

use anyhow::Result;

use crate::Database;

/// Older calls say nothing about now.
const LOOK_BACK_SECS: i64 = 7 * 24 * 60 * 60;
/// This many refusals since the last call that worked: one can be a passing fault.
const REFUSALS_NEEDED: i64 = 3;

/// Providers that refused HQ's sign-in or key, or said the account is spent, every time they were
/// asked since the last call that worked.
pub fn refused(db: &Database, now: i64) -> Result<Vec<String>> {
    db.with_conn(|c| {
        // `external_id` marks usage read from other programs, which says nothing about HQ's calls.
        let mut stmt = c.prepare(
            "WITH recent AS (
                 SELECT id, provider, success, error_class FROM task_outcomes
                 WHERE recorded_at >= ?1 AND external_id IS NULL
             ),
             worked AS (
                 SELECT provider, MAX(id) AS id FROM recent WHERE success = 1 GROUP BY provider
             )
             SELECT r.provider FROM recent r LEFT JOIN worked w ON w.provider = r.provider
             WHERE r.success = 0 AND r.error_class IN ('auth', 'quota') AND r.id > COALESCE(w.id, 0)
             GROUP BY r.provider HAVING COUNT(*) >= ?2
             ORDER BY r.provider",
        )?;
        let rows = stmt.query_map([now - LOOK_BACK_SECS, REFUSALS_NEEDED], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(db: &Database, provider: &str, error: Option<&str>, at: i64) {
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO task_outcomes (session_id, turn_idx, model, provider, task_hint,
                     latency_ms, cost_usd, success, error_class, recorded_at)
                 VALUES ('s', 0, 'some/model', ?1, 'chat', 1, 0, ?2, ?3, ?4)",
                rusqlite::params![provider, error.is_none(), error, at],
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_provider_counts_as_refusing_until_one_call_works_again() {
        let db = Database::open_memory().unwrap();
        let now = 10_000_000;
        for _ in 0..2 {
            call(&db, "alpha", Some("auth"), now - 60);
        }
        assert!(refused(&db, now).unwrap().is_empty(), "two can be a blip");
        call(&db, "alpha", Some("quota"), now - 50);
        call(&db, "alpha", Some("network"), now - 40);
        // Another provider's answers do not speak for this one.
        call(&db, "beta", None, now - 30);
        assert_eq!(refused(&db, now).unwrap(), ["alpha"]);
        call(&db, "alpha", None, now - 20);
        assert!(refused(&db, now).unwrap().is_empty());
    }

    #[test]
    fn trouble_that_is_not_the_sign_in_and_old_trouble_are_not_counted() {
        let db = Database::open_memory().unwrap();
        let now = 10_000_000;
        for _ in 0..5 {
            call(&db, "alpha", Some("timeout"), now - 60);
            call(&db, "beta", Some("auth"), now - LOOK_BACK_SECS - 60);
        }
        assert!(refused(&db, now).unwrap().is_empty());
    }
}
