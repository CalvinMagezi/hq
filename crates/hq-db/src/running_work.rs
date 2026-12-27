//! The helpers at work now, for the Work screen (`docs/WORK_STREAMS.md`). Read from the last sweep's
//! record, so a screen that asks every few seconds never reaches for a computer.

use anyhow::Result;
use rusqlite::Connection;

/// One helper that is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyHelper {
    pub id: String,
    pub harness: String,
    pub host: String,
    /// The job in words: its label, else its goal, else the task it serves. None when it has none.
    pub title: Option<String>,
    /// It is stopped at a prompt that only the owner can answer.
    pub needs_owner: bool,
    /// RFC 3339.
    pub since: String,
}

/// The helpers that are working, or stopped at a prompt, oldest first. One whose computer has not
/// been heard from for ten minutes is left out: nothing says it is still running. Terminals the owner
/// opened in the desktop app are their own, not HQ's work.
pub fn busy_helpers(conn: &Connection) -> Result<Vec<BusyHelper>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.harness, s.host,
                COALESCE(NULLIF(TRIM(s.label), ''), NULLIF(TRIM(s.goal), ''), NULLIF(TRIM(t.title), '')),
                s.last_agent_status = 'blocked' AND EXISTS (
                    SELECT 1 FROM dialog_alerts d JOIN value_items v ON v.id = d.item_id
                     WHERE d.session_id = s.id AND d.answered_at IS NULL
                       AND v.state IN ('pending', 'routed', 'delivered')),
                s.created_at
           FROM harness_sessions s LEFT JOIN tasks t ON t.id = s.mission_id
          WHERE s.status = 'running' AND s.origin <> 'desktop'
            AND s.last_agent_status IN ('working', 'blocked')
            AND s.last_seen_at >= datetime('now', '-10 minutes')
          ORDER BY s.created_at, s.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(BusyHelper {
            id: r.get(0)?,
            harness: r.get(1)?,
            host: r.get(2)?,
            title: r.get(3)?,
            needs_owner: r.get(4)?,
            since: crate::wire_time::to_instant(&r.get::<_, String>(5)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn session(c: &Connection, id: &str, status: &str, agent: &str, seen: &str, origin: &str) {
        c.execute(
            "INSERT INTO harness_sessions (id, harness, label, agent_name, cwd, logfile, status,
                                           last_agent_status, last_seen_at, origin)
             VALUES (?1, 'claude-code', '  ', ?1, '/tmp', '', ?2, ?3, datetime('now', ?4), ?5)",
            rusqlite::params![id, status, agent, seen, origin],
        )
        .unwrap();
    }

    #[test]
    fn only_helpers_heard_from_and_at_work_are_listed() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "busy", "running", "working", "-1 minutes", "user");
            session(c, "prompt", "running", "blocked", "-1 minutes", "user");
            session(c, "idle", "running", "idle", "-1 minutes", "user");
            session(c, "ended", "exited", "working", "-1 minutes", "user");
            session(c, "unheard", "running", "working", "-30 minutes", "user");
            session(c, "mine", "running", "working", "-1 minutes", "desktop");
            let found = busy_helpers(c)?;
            let ids: Vec<&str> = found.iter().map(|h| h.id.as_str()).collect();
            assert_eq!(ids, ["busy", "prompt"]);
            // A blank label is no name, and a prompt HQ is answering itself does not wait on the owner.
            assert_eq!(found[0].title, None);
            assert!(!found[1].needs_owner);
            Ok(())
        })
        .unwrap();
    }
}
