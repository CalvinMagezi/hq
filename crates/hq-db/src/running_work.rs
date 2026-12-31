//! The helpers at work now, for the Work screen (`docs/WORK_STREAMS.md`): the coding sessions on
//! computers and HQ's own. Read from what is recorded, so a screen that asks every few seconds never
//! reaches for a computer.

use crate::subagent_runs::Liveness;
use anyhow::Result;
use rusqlite::Connection;

/// The `harness` of a helper that runs inside HQ.
pub const OWN_HARNESS: &str = "hq";
/// Longest title taken from such a helper's goal.
const TITLE_CHARS: usize = 120;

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
    /// It is at its own prompt with nothing running just now.
    pub quiet: bool,
    /// RFC 3339.
    pub since: String,
}

/// HQ's own helpers: the children a reply asked for, which run inside HQ and have no terminal
/// session. Oldest first. One past its deadline is left out, since nothing says it is still running,
/// and so is HQ's coder (`edge-…`), which is already listed as its session.
pub fn in_process_helpers(conn: &Connection, now: i64) -> Result<Vec<BusyHelper>> {
    // Settled after `now` matches nothing, so only the open runs come back.
    let mut runs = crate::subagent_runs::list_open_or_settled_since(conn, now + 1)?;
    runs.retain(|r| r.liveness(now) != Liveness::Hung && !r.child_id.starts_with("edge-"));
    runs.sort_by(|a, b| (a.started_at, &a.run_id).cmp(&(b.started_at, &b.run_id)));
    Ok(runs
        .into_iter()
        .map(|r| BusyHelper {
            id: r.run_id,
            harness: OWN_HARNESS.into(),
            host: "local".into(),
            title: r
                .goal
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(TITLE_CHARS).collect()),
            needs_owner: false,
            quiet: false,
            since: chrono::DateTime::from_timestamp(r.started_at, 0)
                .unwrap_or_default()
                .to_rfc3339(),
        })
        .collect())
}

/// The helpers that are running, oldest first: this one rule feeds the Work list, its count and the
/// phone's circles. A helper is listed from its start until it finishes, also while it is quiet
/// between steps. One whose turn is over or that reported done is not, and neither is one whose
/// computer has not been heard from for ten minutes. Terminals the owner opened in the desktop app
/// are their own, not HQ's work.
pub fn busy_helpers(conn: &Connection) -> Result<Vec<BusyHelper>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.harness, s.host,
                COALESCE(NULLIF(TRIM(s.label), ''), NULLIF(TRIM(s.goal), ''), NULLIF(TRIM(t.title), '')),
                s.last_agent_status = 'blocked' AND EXISTS (
                    SELECT 1 FROM dialog_alerts d JOIN value_items v ON v.id = d.item_id
                     WHERE d.session_id = s.id AND d.answered_at IS NULL
                       AND v.state IN ('pending', 'routed', 'delivered')),
                s.created_at,
                COALESCE(s.last_agent_status = 'idle', 0)
           FROM harness_sessions s LEFT JOIN tasks t ON t.id = s.mission_id
          WHERE s.status = 'running' AND s.origin <> 'desktop'
            AND (s.last_agent_status IN ('working', 'blocked')
                 OR (s.done_report IS NULL AND COALESCE(s.last_agent_status, '') <> 'done'))
            AND COALESCE(s.last_seen_at, s.created_at) >= datetime('now', '-10 minutes')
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
            quiet: r.get(6)?,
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
    fn helpers_are_listed_until_they_finish_or_go_unheard() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "busy", "running", "working", "-1 minutes", "user");
            session(c, "prompt", "running", "blocked", "-1 minutes", "user");
            session(c, "idle", "running", "idle", "-1 minutes", "user");
            // Just started: HQ has not read its screen or heard from it yet.
            session(c, "new", "running", "unknown", "-1 minutes", "user");
            c.execute(
                "UPDATE harness_sessions SET last_seen_at = NULL WHERE id = 'new'",
                [],
            )?;
            session(c, "turn-over", "running", "done", "-1 minutes", "user");
            session(c, "reported", "running", "idle", "-1 minutes", "user");
            c.execute(
                "UPDATE harness_sessions SET done_report = '{}' WHERE id = 'reported'",
                [],
            )?;
            session(c, "ended", "exited", "working", "-1 minutes", "user");
            session(c, "unheard", "running", "working", "-30 minutes", "user");
            session(c, "mine", "running", "working", "-1 minutes", "desktop");
            let found = busy_helpers(c)?;
            let ids: Vec<&str> = found.iter().map(|h| h.id.as_str()).collect();
            assert_eq!(ids, ["busy", "idle", "new", "prompt"]);
            assert!(found[1].quiet && !found[0].quiet);
            // A blank label is no name, and a prompt HQ is answering itself does not wait on the owner.
            assert_eq!(found[0].title, None);
            assert!(!found[3].needs_owner);
            Ok(())
        })
        .unwrap();
    }

    fn run(c: &Connection, id: &str, child: &str, goal: &str, started: i64, timeout: i64) {
        crate::subagent_runs::insert_run(
            c,
            &crate::subagent_runs::NewRun {
                run_id: id.into(),
                parent_run_id: None,
                parent_turn_id: None,
                origin: None,
                task_id: None,
                child_id: child.into(),
                role: "explorer".into(),
                goal: goal.into(),
                success_criteria: vec![],
                required_tools: vec![],
                detached: false,
                owner_pid: None,
                followup_depth: 0,
            },
            started,
        )
        .unwrap();
        crate::subagent_runs::mark_running(c, id, started, timeout).unwrap();
    }

    #[test]
    fn hq_own_helpers_are_listed_while_they_run_and_the_coder_is_not() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let now = 1_000_000;
            run(
                c,
                "b",
                "t2",
                "\n  Read the notes  \nand more",
                now - 10,
                300,
            );
            run(c, "a", "t1", "Check the plan", now - 60, 300);
            run(c, "late", "t3", "Long gone", now - 5_000, 300);
            run(c, "coder", "edge-hs-x-0", "Fix the test", now - 10, 300);
            let found = in_process_helpers(c, now)?;
            let ids: Vec<_> = found.iter().map(|h| h.id.as_str()).collect();
            assert_eq!(ids, ["a", "b"]);
            assert_eq!(found[1].title.as_deref(), Some("Read the notes"));
            assert_eq!(
                (found[0].harness.as_str(), found[0].host.as_str()),
                ("hq", "local")
            );
            assert!(crate::subagent_runs::cancel(c, "a", now)?);
            assert_eq!(in_process_helpers(c, now)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }
}
