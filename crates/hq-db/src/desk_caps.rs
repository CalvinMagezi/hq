//! The owner's spending cap for one desk (a harness session) and the pause that follows when the
//! desk reaches it. Spend is summed from the usage ledger rows the harness collector writes under
//! the session's id with `origin = 'harness'`.
//!
//! Setting, raising and clearing a cap are owner actions: only the owner's authenticated web routes
//! call [`set_cap`], [`raise`] and [`clear_cap`]. A test in `hq-web` fails if a tool, the agent or
//! the MCP gateway names them.

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

/// The ledger origin of a harness session's calls.
pub const ORIGIN_HARNESS: &str = "harness";
/// A cap above this is a typo, not a budget.
pub const MAX_CAP_USD: f64 = 100_000.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeskSpend {
    pub session_id: String,
    pub spent_usd: f64,
    pub cap_usd: Option<f64>,
    /// Waiting for the owner to raise the cap or stop the desk.
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cap {
    pub cap_usd: f64,
    pub step_usd: f64,
    pub paused: bool,
}

pub fn get(conn: &Connection, session_id: &str) -> Result<Option<Cap>> {
    Ok(conn
        .query_row(
            "SELECT cap_usd, step_usd, paused FROM desk_caps WHERE session_id = ?1",
            [session_id],
            |r| {
                Ok(Cap {
                    cap_usd: r.get(0)?,
                    step_usd: r.get(1)?,
                    paused: r.get::<_, i64>(2)? != 0,
                })
            },
        )
        .optional()?)
}

pub fn is_paused(conn: &Connection, session_id: &str) -> Result<bool> {
    Ok(get(conn, session_id)?.is_some_and(|c| c.paused))
}

/// What the session has spent so far, in USD.
pub fn spent(conn: &Connection, session_id: &str) -> Result<f64> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0) FROM task_outcomes WHERE session_id = ?1 AND origin = ?2",
        params![session_id, ORIGIN_HARNESS],
        |r| r.get(0),
    )?)
}

/// Owner only. Sets the cap, which is also the step each later raise adds.
pub fn set_cap(conn: &Connection, session_id: &str, cap_usd: f64, now: i64) -> Result<()> {
    if !cap_usd.is_finite() || cap_usd <= 0.0 || cap_usd > MAX_CAP_USD {
        bail!("the cap must be more than 0 and at most {MAX_CAP_USD} USD");
    }
    conn.execute(
        "INSERT INTO desk_caps (session_id, cap_usd, step_usd, paused, updated_at)
         VALUES (?1, ?2, ?2, 0, ?3)
         ON CONFLICT(session_id) DO UPDATE SET
           cap_usd = excluded.cap_usd, step_usd = excluded.step_usd, paused = 0,
           updated_at = excluded.updated_at",
        params![session_id, cap_usd, now],
    )?;
    Ok(())
}

/// Owner only. Removes the cap and any pause it caused.
pub fn clear_cap(conn: &Connection, session_id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM desk_caps WHERE session_id = ?1", [session_id])? > 0)
}

/// Owner only. Adds one step to the cap and lets the desk spend again. Returns the new cap.
pub fn raise(conn: &Connection, session_id: &str, now: i64) -> Result<Option<f64>> {
    let Some(cap) = get(conn, session_id)? else {
        return Ok(None);
    };
    let raised = (cap.cap_usd + cap.step_usd).min(MAX_CAP_USD);
    conn.execute(
        "UPDATE desk_caps SET cap_usd = ?2, paused = 0, updated_at = ?3 WHERE session_id = ?1",
        params![session_id, raised, now],
    )?;
    Ok(Some(raised))
}

/// Desks whose cap is reached and that are not yet paused: `(session, spent, cap)`.
pub fn reached(conn: &Connection) -> Result<Vec<(String, f64, f64)>> {
    let mut stmt = conn.prepare(
        "SELECT c.session_id, SUM(o.cost_usd), c.cap_usd
           FROM desk_caps c JOIN task_outcomes o
             ON o.session_id = c.session_id AND o.origin = ?1
          WHERE c.paused = 0
          GROUP BY c.session_id
         HAVING SUM(o.cost_usd) >= c.cap_usd",
    )?;
    let rows = stmt.query_map([ORIGIN_HARNESS], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Marks the desk paused. True when it was not paused before, so the caller raises the one ask.
pub fn pause(conn: &Connection, session_id: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE desk_caps SET paused = 1 WHERE session_id = ?1 AND paused = 0",
        [session_id],
    )? > 0)
}

/// Every desk with spend or a cap. Sessions HQ could not match (`external:` ids) are left out.
pub fn spend_rows(conn: &Connection) -> Result<Vec<DeskSpend>> {
    let mut stmt = conn.prepare(
        "SELECT s.session_id, s.spent, c.cap_usd, COALESCE(c.paused, 0) FROM (
             SELECT session_id, SUM(cost_usd) AS spent FROM task_outcomes
              WHERE origin = ?1 AND session_id NOT LIKE 'external:%' GROUP BY session_id
             UNION ALL
             SELECT session_id, 0 FROM desk_caps WHERE session_id NOT IN
               (SELECT session_id FROM task_outcomes WHERE origin = ?1)
         ) s LEFT JOIN desk_caps c ON c.session_id = s.session_id
         ORDER BY s.spent DESC, s.session_id",
    )?;
    let rows = stmt.query_map([ORIGIN_HARNESS], |r| {
        Ok(DeskSpend {
            session_id: r.get(0)?,
            spent_usd: r.get(1)?,
            cap_usd: r.get(2)?,
            paused: r.get::<_, i64>(3)? != 0,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::task_outcomes::{TaskOutcome, insert_if_new};

    fn spend(conn: &Connection, session: &str, usd: f64, ext: &str) {
        let mut o = TaskOutcome::now(session, 0, "m", "claude", "harness");
        o.origin = ORIGIN_HARNESS.into();
        o.cost_usd = usd;
        o.external_id = Some(ext.into());
        insert_if_new(conn, &o).unwrap();
    }

    #[test]
    fn spend_sums_per_session_and_reports_cap_and_pause() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            spend(c, "a", 0.5, "1");
            spend(c, "a", 0.25, "2");
            spend(c, "b", 1.0, "3");
            spend(c, "external:x:y", 9.0, "4");
            set_cap(c, "a", 0.7, 1)?;
            assert_eq!(reached(c)?, vec![("a".to_string(), 0.75, 0.7)]);
            assert!(pause(c, "a")?);
            assert!(!pause(c, "a")?, "the ask is raised once");
            let rows = spend_rows(c)?;
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].session_id, "b");
            assert_eq!(rows[1].cap_usd, Some(0.7));
            assert!(rows[1].paused);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn raise_adds_the_original_step_and_resumes() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            set_cap(c, "a", 2.0, 1)?;
            pause(c, "a")?;
            assert_eq!(raise(c, "a", 2)?, Some(4.0));
            assert_eq!(raise(c, "a", 3)?, Some(6.0));
            assert!(!is_paused(c, "a")?);
            assert_eq!(raise(c, "nope", 3)?, None);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_bad_cap_is_refused() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, MAX_CAP_USD + 1.0] {
                assert!(set_cap(c, "a", bad, 1).is_err());
            }
            Ok(())
        })
        .unwrap();
    }
}
