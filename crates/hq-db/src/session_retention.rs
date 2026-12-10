//! How much of the helper-session registry is old, counted and nothing more.
//!
//! The registry and its event log only grow. This reads what a retention rule would touch (ended
//! sessions untouched for a while, and the events of those sessions or older than the cutoff) so
//! the owner can decide first. Nothing here deletes: removing rows is a separate step that waits
//! for the owner's explicit yes, and the counts below are what that yes would be given for.

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

/// Shortest cutoff a report accepts, so a typo cannot make "old" mean "recent".
pub const MIN_DAYS: u32 = 7;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub days: u32,
    pub sessions_total: i64,
    pub sessions_running: i64,
    /// Exited, stopped or orphaned, and not updated for `days`.
    pub ended_sessions_older: i64,
    /// Events written by those sessions.
    pub events_of_those: i64,
    /// Events older than the cutoff, of any session, including a running one.
    pub events_older: i64,
    pub events_total: i64,
    /// Ended sessions older than the cutoff that a task or team still points at: a rule that
    /// removes sessions would have to keep these, or say so.
    pub ended_older_still_referenced: i64,
    pub oldest_event: Option<String>,
}

pub fn report(conn: &Connection, days: u32) -> Result<Report> {
    let days = days.max(MIN_DAYS);
    let cutoff = format!("-{days} days");
    let one = |sql: &str| -> Result<i64> { Ok(conn.query_row(sql, [&cutoff], |r| r.get(0))?) };
    let ended = "status IN ('exited','stopped','orphaned') AND updated_at < datetime('now', ?1)";
    Ok(Report {
        days,
        sessions_total: conn
            .query_row("SELECT COUNT(*) FROM harness_sessions", [], |r| r.get(0))?,
        sessions_running: conn.query_row(
            "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running'",
            [],
            |r| r.get(0),
        )?,
        ended_sessions_older: one(&format!(
            "SELECT COUNT(*) FROM harness_sessions WHERE {ended}"
        ))?,
        events_of_those: one(&format!(
            "SELECT COUNT(*) FROM harness_session_events WHERE session_id IN
             (SELECT id FROM harness_sessions WHERE {ended})"
        ))?,
        events_older: one(
            "SELECT COUNT(*) FROM harness_session_events WHERE created_at < datetime('now', ?1)",
        )?,
        events_total: conn.query_row("SELECT COUNT(*) FROM harness_session_events", [], |r| {
            r.get(0)
        })?,
        ended_older_still_referenced: one(&format!(
            "SELECT COUNT(*) FROM harness_sessions s WHERE {ended}
             AND (s.mission_id IS NOT NULL
                  OR EXISTS (SELECT 1 FROM harness_sessions c WHERE c.parent_session_id = s.id))"
        ))?,
        oldest_event: conn.query_row(
            "SELECT MIN(created_at) FROM harness_session_events",
            [],
            |r| r.get(0),
        )?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn session(c: &Connection, id: &str, status: &str, age_days: i64, parent: Option<&str>) {
        crate::harness_sessions_registry::insert(
            c,
            &crate::harness_sessions_registry::NewSession {
                id,
                harness: "claude-code",
                label: id,
                cwd: "/w",
                mission_id: None,
                placement: crate::harness_sessions_registry::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )
        .unwrap();
        c.execute(
            "UPDATE harness_sessions SET status = ?2, parent_session_id = ?4,
             created_at = datetime('now', ?3), updated_at = datetime('now', ?3) WHERE id = ?1",
            rusqlite::params![id, status, format!("-{age_days} days"), parent],
        )
        .unwrap();
    }

    fn event(c: &Connection, id: &str, age_days: i64) {
        c.execute(
            "INSERT INTO harness_session_events (session_id, kind, actor, created_at)
             VALUES (?1, 'finished', 'supervisor', datetime('now', ?2))",
            rusqlite::params![id, format!("-{age_days} days")],
        )
        .unwrap();
    }

    #[test]
    fn it_counts_what_a_rule_would_touch_and_deletes_nothing() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "old-done", "exited", 200, None);
            session(c, "old-parent", "stopped", 150, None);
            session(c, "old-child", "exited", 1, Some("old-parent"));
            session(c, "old-running", "running", 300, None);
            session(c, "fresh", "exited", 3, None);
            for (id, age) in [
                ("old-done", 200),
                ("old-done", 199),
                ("old-parent", 150),
                ("old-running", 120),
                ("old-running", 2),
                ("fresh", 3),
            ] {
                event(c, id, age);
            }
            let r = report(c, 90)?;
            assert_eq!(r.sessions_total, 5);
            assert_eq!(r.sessions_running, 1);
            assert_eq!(r.ended_sessions_older, 2, "old-done and old-parent");
            assert_eq!(r.events_of_those, 3);
            assert_eq!(
                r.events_older, 4,
                "a running session's old events count too"
            );
            assert_eq!(r.events_total, 6);
            assert_eq!(r.ended_older_still_referenced, 1, "old-parent has a child");
            assert!(r.oldest_event.is_some());
            let again = report(c, 90)?;
            assert_eq!(r, again, "reading changes nothing");
            assert_eq!(report(c, 1)?.days, MIN_DAYS, "a cutoff of a day is raised");
            Ok(())
        })
        .unwrap();
    }
}
