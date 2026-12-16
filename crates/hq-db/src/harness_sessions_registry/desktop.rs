//! Rows for agents the owner runs by hand in a desktop app pane (`ORIGIN_DESKTOP`).
//!
//! HQ does not launch, drive or watch these. The row exists only so the roster and agent
//! messaging can see the pane. The adopter (`hq_tools::harness_session::desktop_adopt`) calls these
//! functions with what the host listed; they keep one running row per placement.

use super::*;

/// [`list`], desktop rows included.
pub fn list_with_desktop(
    conn: &Connection,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<HarnessSessionRow>> {
    list_filtered(conn, status, limit, true)
}

pub(super) fn list_filtered(
    conn: &Connection,
    status: Option<&str>,
    limit: usize,
    desktop: bool,
) -> Result<Vec<HarnessSessionRow>> {
    let keep = if desktop { "1 = 1" } else { SUPERVISED };
    let (sql, has_status) = match status {
        Some(_) => (
            format!(
                "SELECT {COLS} FROM harness_sessions WHERE status = ?1 AND {keep} ORDER BY created_at DESC LIMIT ?2"
            ),
            true,
        ),
        None => (
            format!(
                "SELECT {COLS} FROM harness_sessions WHERE {keep} ORDER BY created_at DESC LIMIT ?1"
            ),
            false,
        ),
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = if has_status {
        stmt.query_map(params![status.unwrap(), limit as i64], row_to_session)?
            .filter_map(|r| r.ok())
            .collect()
    } else {
        stmt.query_map(params![limit as i64], row_to_session)?
            .filter_map(|r| r.ok())
            .collect()
    };
    Ok(rows)
}

/// What [`adopt`] did for one pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adopted {
    /// A new row was made.
    Created(String),
    /// The pane already had a row for this agent kind.
    Existing(String),
    /// The agent kind changed: the old row was settled and a new one made.
    Replaced { old: String, new: String },
    /// A session HQ launched owns this placement; nothing was made.
    Launched,
}

/// The running desktop rows of one host, oldest first.
pub fn running_desktop(conn: &Connection, host: &str) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE status = 'running' AND origin = ?1 AND host = ?2 ORDER BY created_at, id"
    ))?;
    let rows = stmt
        .query_map(params![ORIGIN_DESKTOP, host], row_to_session)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Makes sure the pane `name` on `host` running agent `kind` in `cwd` has exactly one running
/// desktop row. Idempotent: a second call with the same input changes nothing.
pub fn adopt(conn: &Connection, host: &str, name: &str, kind: &str, cwd: &str) -> Result<Adopted> {
    let running_here = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM harness_sessions
             WHERE status = 'running' AND host = ?1 AND agent_name = ?2"
        ))?;
        stmt.query_map(params![host, name], row_to_session)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    if running_here.iter().any(|r| r.origin != ORIGIN_DESKTOP) {
        return Ok(Adopted::Launched);
    }
    let mut replaced = None;
    if let Some(row) = running_here.into_iter().next() {
        if row.harness == kind {
            if row.cwd != cwd {
                conn.execute(
                    "UPDATE harness_sessions SET cwd = ?2 WHERE id = ?1",
                    params![row.id, cwd],
                )?;
            }
            return Ok(Adopted::Existing(row.id));
        }
        set_status_exited_if_running(conn, &row.id)?;
        replaced = Some(row.id);
    }
    let id = format!(
        "hs-desk-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    );
    let made = conn.execute(
        "INSERT INTO harness_sessions
             (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, purpose, origin)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?5, ?6, '', ?7, ?8)",
        params![id, kind, name, host, name, cwd, PURPOSE_CODE, ORIGIN_DESKTOP],
    );
    match made {
        Ok(_) => {
            changed(&id);
            Ok(match replaced {
                Some(old) => Adopted::Replaced { old, new: id },
                None => Adopted::Created(id),
            })
        }
        // A sweep that raced this one made the row first (the unique index): that one stands.
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            let existing: String = conn.query_row(
                "SELECT id FROM harness_sessions
                 WHERE status = 'running' AND origin = ?1 AND host = ?2 AND agent_name = ?3",
                params![ORIGIN_DESKTOP, host, name],
                |r| r.get(0),
            )?;
            Ok(Adopted::Existing(existing))
        }
        Err(e) => Err(e.into()),
    }
}

/// Ends a desktop row. False when it was not a running desktop row (a launched session is never
/// settled here).
pub fn settle_desktop(conn: &Connection, id: &str) -> Result<bool> {
    let is_desktop: bool = conn
        .query_row(
            "SELECT origin = ?2 FROM harness_sessions WHERE id = ?1",
            params![id, ORIGIN_DESKTOP],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false);
    if !is_desktop {
        return Ok(false);
    }
    set_status_exited_if_running(conn, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::Database;

    const HOST: &str = "native";

    fn launched(c: &Connection, id: &str) {
        insert(
            c,
            &NewSession {
                id,
                harness: "claude",
                label: "worker",
                cwd: "/tmp/example-app",
                mission_id: None,
                placement: Placement {
                    host: HOST,
                    agent_name: id,
                    workspace_id: id,
                    pane_id: id,
                },
                purpose: None,
            },
        )
        .unwrap();
    }

    fn desk(c: &Connection, pane: &str) -> String {
        match adopt(c, HOST, pane, "claude", "/tmp/example-app").unwrap() {
            Adopted::Created(id) => id,
            other => panic!("expected a new row, got {other:?}"),
        }
    }

    fn running(c: &Connection) -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_second_sweep_over_the_same_pane_makes_no_second_row() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            assert_eq!(
                adopt(c, HOST, "t1", "claude", "/tmp/example-app")?,
                Adopted::Existing(id.clone())
            );
            assert_eq!(running(c), 1);
            let row = get(c, &id)?.unwrap();
            assert_eq!(row.origin, ORIGIN_DESKTOP);
            assert_eq!(
                (row.harness.as_str(), row.agent_name.as_str()),
                ("claude", "t1")
            );
            assert!(!row.drive && row.owner_thread.is_none() && row.parent_session_id.is_none());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_unique_index_stops_a_racing_second_row() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            desk(c, "t1");
            let raced = c.execute(
                "INSERT INTO harness_sessions (id, harness, label, host, agent_name, cwd, logfile, origin)
                 VALUES ('hs-desk-x', 'claude', 't1', ?1, 't1', '/tmp', '', 'desktop')",
                params![HOST],
            );
            assert!(raced.is_err(), "a second running desktop row for one placement");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_kind_change_settles_the_old_row_and_makes_a_new_one() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let old = desk(c, "t1");
            let Adopted::Replaced { old: was, new } =
                adopt(c, HOST, "t1", "codex", "/tmp/example-app")?
            else {
                panic!("expected a replacement");
            };
            assert_eq!(was, old);
            assert_eq!(get(c, &old)?.unwrap().status, STATUS_EXITED);
            assert_eq!(get(c, &new)?.unwrap().harness, "codex");
            assert_eq!(running(c), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_session_hq_launched_is_never_adopted() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            launched(c, "hs-worker");
            assert_eq!(
                adopt(c, HOST, "hs-worker", "claude", "/tmp")?,
                Adopted::Launched
            );
            assert_eq!(running(c), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn settling_ends_a_desktop_row_and_never_a_launched_one() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            launched(c, "hs-worker");
            assert!(!settle_desktop(c, "hs-worker")?);
            assert_eq!(get(c, "hs-worker")?.unwrap().status, STATUS_RUNNING);
            assert!(settle_desktop(c, &id)?);
            assert!(!settle_desktop(c, &id)?, "settled once");
            assert!(running_desktop(c, HOST)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    // The guards: each place that walks or counts running rows leaves desktop rows out.

    #[test]
    fn a_desktop_row_is_not_in_the_default_listings() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            launched(c, "hs-worker");
            for rows in [
                list(c, None, 50)?,
                list(c, Some(STATUS_RUNNING), 50)?,
                list_running(c)?,
            ] {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].id, "hs-worker");
            }
            let all = list_with_desktop(c, Some(STATUS_RUNNING), 50)?;
            assert!(all.iter().any(|r| r.id == id), "asked for, it is there");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_desktop_row_holds_no_spawn_cap_or_driver_slot() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            desk(c, "t1");
            assert_eq!(count_active_unparented(c)?, 0);
            assert_eq!(count_active_unparented_for_harness(c, "claude")?, 0);
            assert!(count_active_unparented_by_harness(c)?.is_empty());
            // Even if something forced it driven, it holds no Drive slot.
            c.execute("UPDATE harness_sessions SET drive = 1", [])?;
            assert_eq!(count_driven_running(c)?, 0);
            launched(c, "hs-worker");
            assert_eq!(count_active_unparented(c)?, 1);
            assert_eq!(count_active_unparented_for_harness(c, "claude")?, 1);
            assert_eq!(
                count_active_unparented_by_harness(c)?.get("claude"),
                Some(&1)
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn drive_and_watching_cannot_be_turned_on_for_a_desktop_row() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            assert!(!watch_from_chat(c, &id, "thread-1", true)?);
            assert!(!set_owner(c, &id, Some("thread-1"))?);
            assert!(!set_drive(c, &id, true)?);
            let row = get(c, &id)?.unwrap();
            assert!(!row.drive && row.owner_thread.is_none());
            // Letting go still works.
            assert!(set_owner(c, &id, None)?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_driver_never_checks_in_on_or_wakes_a_desktop_row() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            // Forced into the shape the driver looks for: watched, driven, a wake pending, seen.
            c.execute(
                "UPDATE harness_sessions SET owner_thread = 't', drive = 1, pm_wake = 'finished',
                    last_seen_at = datetime('now')",
                [],
            )?;
            assert!(list_due_for_driver(c, 5)?.is_empty());
            assert!(!claim_checkin(c, &id, 0)?);
            assert!(!begin_settle(c, &id)?, "no finish clock");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_finished_desktop_agent_is_not_awaiting_a_decision_or_settling() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            desk(c, "t1");
            c.execute(
                "UPDATE harness_sessions SET last_agent_status = 'done', drive = 0,
                    done_reported_at = datetime('now', '-1 hour'),
                    settle_since = datetime('now', '-1 hour')",
                [],
            )?;
            assert!(settle::awaiting_decision(c, 10)?.is_empty());
            assert!(!settle::any_settling(c)?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_desktop_row_is_never_told_what_a_session_it_watches_did() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let id = desk(c, "t1");
            launched(c, "hs-worker");
            // Even a forced subscription gets no report: observers are supervised sessions.
            add_observed(c, &id, &["hs-worker".to_string()], None)?;
            assert!(running_observers(c, "hs-worker", "finished")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    fn begin_settle(c: &Connection, id: &str) -> Result<bool> {
        settle::begin(c, id)
    }
}
