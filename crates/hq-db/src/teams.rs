//! The team record (`sql/234_teams.sql`). A team is one row; its members are the harness sessions,
//! in-process sub-agent runs and edge sessions that carry its `team_id`. The tree of sessions
//! (`parent_session_id`) stays the way a session finds its team's root; this table adds what a
//! tree cannot hold: the goal, the folder and a status, and a way to count helpers that are not
//! sessions.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row as SqlRow, params};

use crate::harness_sessions_registry as registry;

pub const STATUS_RUNNING: &str = "running";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub charter_id: Option<String>,
    pub root_task_id: Option<String>,
    pub root_session_id: Option<String>,
    /// `hq` or a harness session id.
    pub lead: String,
    pub template: Option<String>,
    pub goal: Option<String>,
    pub done_criteria: Option<String>,
    pub folder: Option<String>,
    pub integration_branch: Option<String>,
    pub status: String,
    pub created_at: i64,
    pub settled_at: Option<i64>,
    pub closed_at: Option<i64>,
}

const COLS: &str = "id, charter_id, root_task_id, root_session_id, lead, template, goal, \
    done_criteria, folder, integration_branch, status, created_at, settled_at, closed_at";

fn read(r: &SqlRow<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        charter_id: r.get(1)?,
        root_task_id: r.get(2)?,
        root_session_id: r.get(3)?,
        lead: r.get(4)?,
        template: r.get(5)?,
        goal: r.get(6)?,
        done_criteria: r.get(7)?,
        folder: r.get(8)?,
        integration_branch: r.get(9)?,
        status: r.get(10)?,
        created_at: r.get(11)?,
        settled_at: r.get(12)?,
        closed_at: r.get(13)?,
    })
}

/// What a new team starts with. Everything but `lead` may be absent.
#[derive(Debug, Clone, Default)]
pub struct New {
    pub charter_id: Option<String>,
    pub root_task_id: Option<String>,
    pub root_session_id: Option<String>,
    pub lead: Option<String>,
    pub goal: Option<String>,
    pub done_criteria: Option<String>,
    pub folder: Option<String>,
}

pub fn create(conn: &Connection, new: &New, now: i64) -> Result<String> {
    let id = format!("team-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    conn.execute(
        "INSERT INTO teams (id, charter_id, root_task_id, root_session_id, lead, goal, done_criteria, folder, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            new.charter_id,
            new.root_task_id,
            new.root_session_id,
            new.lead.as_deref().unwrap_or("hq"),
            new.goal,
            new.done_criteria,
            new.folder,
            STATUS_RUNNING,
            now,
        ],
    )?;
    Ok(id)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Row>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM teams WHERE id = ?1"),
            params![id],
            read,
        )
        .optional()?)
}

/// The team a harness session carries, if any.
pub fn of_session(conn: &Connection, session_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT team_id FROM harness_sessions WHERE id = ?1",
            params![session_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// Puts a session (and its edge row, if it has one) in a team.
pub fn assign_session(conn: &Connection, session_id: &str, team_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET team_id = ?2 WHERE id = ?1",
        params![session_id, team_id],
    )?;
    conn.execute(
        "UPDATE edge_sessions SET team_id = ?2 WHERE session_id = ?1",
        params![session_id, team_id],
    )?;
    Ok(())
}

/// Puts an in-process sub-agent run in a team.
pub fn assign_run(conn: &Connection, run_id: &str, team_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE subagent_runs SET team_id = ?2 WHERE run_id = ?1",
        params![run_id, team_id],
    )?;
    Ok(())
}

/// The team of the tree whose root is `root_session_id`: the one the root carries, else the one
/// that names it, else a new one (goal and task taken from the root). The root joins it. Called
/// the first time a session delegates or a client adds a session, so a team HQ ran before this
/// table existed gets its row then.
pub fn ensure_for_root(conn: &Connection, root_session_id: &str, now: i64) -> Result<String> {
    if let Some(team) = of_session(conn, root_session_id)? {
        return Ok(team);
    }
    let named: Option<String> = conn
        .query_row(
            "SELECT id FROM teams WHERE root_session_id = ?1 AND closed_at IS NULL ORDER BY created_at DESC LIMIT 1",
            params![root_session_id],
            |r| r.get(0),
        )
        .optional()?;
    let team = match named {
        Some(id) => id,
        None => {
            let root = registry::get(conn, root_session_id)?;
            create(
                conn,
                &New {
                    root_task_id: root.as_ref().and_then(|r| r.mission_id.clone()),
                    root_session_id: Some(root_session_id.to_string()),
                    lead: Some(root_session_id.to_string()),
                    goal: root.as_ref().and_then(|r| r.goal.clone()),
                    done_criteria: root.as_ref().and_then(|r| r.done_criteria.clone()),
                    folder: root.as_ref().map(|r| r.cwd.clone()),
                    ..New::default()
                },
                now,
            )?
        }
    };
    assign_session(conn, root_session_id, &team)?;
    Ok(team)
}

/// Names the branch a team's members are folded into. Set once: a team that already has one keeps
/// it, and the name in force is returned.
pub fn set_integration_branch(conn: &Connection, team_id: &str, branch: &str) -> Result<String> {
    conn.execute(
        "UPDATE teams SET integration_branch = ?2 WHERE id = ?1 AND integration_branch IS NULL",
        params![team_id, branch],
    )?;
    Ok(conn
        .query_row(
            "SELECT integration_branch FROM teams WHERE id = ?1",
            params![team_id],
            |r| r.get::<_, Option<String>>(0),
        )?
        .unwrap_or_else(|| branch.to_string()))
}

/// The vault folder a team shares: every member's task is opened to read here and to add notes
/// (`context_note_write`), so a delegated worker with no paths in its description still has a
/// place to read the team's notes and to put its deliverable. Named for the team id, so it needs
/// no column and survives a renamed goal.
pub fn vault_folder(team_id: &str) -> String {
    format!("Notebooks/Teams/{team_id}")
}

/// One session of a team, with the task it works on, for a lead's view of the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub session_id: String,
    pub label: String,
    pub status: String,
    pub agent_status: Option<String>,
    pub purpose: String,
    pub parent_session_id: Option<String>,
    pub task_id: Option<String>,
}

/// The harness sessions of a team, oldest first. Bounded: a team's live cap is far below it.
pub fn members(conn: &Connection, team_id: &str) -> Result<Vec<Member>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, status, last_agent_status, purpose, parent_session_id, mission_id \
         FROM harness_sessions WHERE team_id = ?1 AND origin <> 'desktop' \
         ORDER BY created_at, id LIMIT 100",
    )?;
    let rows = stmt
        .query_map(params![team_id], |r| {
            Ok(Member {
                session_id: r.get(0)?,
                label: r.get(1)?,
                status: r.get(2)?,
                agent_status: r.get(3)?,
                purpose: r.get(4)?,
                parent_session_id: r.get(5)?,
                task_id: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The team that owns a task: the one whose root task it is, else the one a running or past member
/// session works the task for. Lets an in-process run on a team's task count as a member.
pub fn for_task(conn: &Connection, task_id: &str) -> Result<Option<String>> {
    let by_root: Option<String> = conn
        .query_row(
            "SELECT id FROM teams WHERE root_task_id = ?1 AND closed_at IS NULL ORDER BY created_at DESC LIMIT 1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?;
    if by_root.is_some() {
        return Ok(by_root);
    }
    Ok(conn
        .query_row(
            "SELECT team_id FROM harness_sessions WHERE mission_id = ?1 AND team_id IS NOT NULL \
             ORDER BY created_at DESC LIMIT 1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Helpers of every kind that are running now, counted for the shared ceiling. Sessions are the
/// ones HQ supervises that are not idle or done (so a pane left open for days costs no slot);
/// in-process runs are those started and not settled (a queued run holds nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Live {
    pub sessions: i64,
    pub in_process: i64,
}

impl Live {
    pub fn total(self) -> i64 {
        self.sessions + self.in_process
    }
}

/// `except` is a session that is itself being started or resumed and is already marked running.
pub fn live_helpers(conn: &Connection, except: Option<&str>) -> Result<Live> {
    let sessions = registry::count_active(conn, except)?;
    let in_process = conn.query_row(
        "SELECT COUNT(*) FROM subagent_runs WHERE exec_status = 'running' AND settled_at IS NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(Live {
        sessions,
        in_process,
    })
}

/// Running helpers of one team, for the roster: its sessions and its in-process runs.
pub fn live_in_team(conn: &Connection, team_id: &str) -> Result<Live> {
    let sessions = conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions WHERE team_id = ?1 AND status = 'running' \
         AND origin <> 'desktop' AND (last_agent_status IS NULL OR last_agent_status NOT IN ('idle', 'done'))",
        params![team_id],
        |r| r.get(0),
    )?;
    let in_process = conn.query_row(
        "SELECT COUNT(*) FROM subagent_runs WHERE team_id = ?1 AND exec_status = 'running' AND settled_at IS NULL",
        params![team_id],
        |r| r.get(0),
    )?;
    Ok(Live {
        sessions,
        in_process,
    })
}

/// An in-process sub-agent run that belongs to a team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub run_id: String,
    pub child_id: String,
    pub role: String,
    pub goal: String,
    pub exec_status: String,
}

/// In-process runs that belong to a team, newest first.
pub fn runs_in_team(conn: &Connection, team_id: &str) -> Result<Vec<Run>> {
    let mut stmt = conn.prepare(
        "SELECT run_id, child_id, role, goal, exec_status FROM subagent_runs \
         WHERE team_id = ?1 ORDER BY started_at DESC, run_id LIMIT 200",
    )?;
    let rows = stmt
        .query_map(params![team_id], |r| {
            Ok(Run {
                run_id: r.get(0)?,
                child_id: r.get(1)?,
                role: r.get(2)?,
                goal: r.get(3)?,
                exec_status: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness_sessions_registry::{NewSession, Placement};
    use crate::pool::Database;

    fn add(c: &Connection, id: &str, harness: &str, task: Option<&str>) {
        registry::insert(
            c,
            &NewSession {
                id,
                harness,
                label: "work",
                cwd: "/tmp/repo",
                mission_id: task,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "w:p",
                },
                purpose: None,
            },
        )
        .unwrap();
    }

    fn run(c: &Connection, id: &str, status: &str) {
        c.execute(
            "INSERT INTO subagent_runs (run_id, child_id, goal, exec_status, started_at, last_activity_at)
             VALUES (?1, ?1, 'look something up', ?2, 1, 1)",
            params![id, status],
        )
        .unwrap();
    }

    #[test]
    fn the_first_delegation_makes_the_team_and_a_second_reuses_it() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add(c, "root", "claude-code", None);
            add(c, "w1", "codex", None);
            add(c, "w2", "codex", None);
            let team = ensure_for_root(c, "root", 100)?;
            assign_session(c, "w1", &team)?;
            assert_eq!(ensure_for_root(c, "root", 200)?, team);
            assign_session(c, "w2", &team)?;
            assert_eq!(of_session(c, "w2")?.as_deref(), Some(team.as_str()));
            let row = get(c, &team)?.unwrap();
            assert_eq!(
                (
                    row.lead.as_str(),
                    row.root_session_id.as_deref(),
                    row.status.as_str()
                ),
                ("root", Some("root"), STATUS_RUNNING)
            );
            let count: i64 = c.query_row("SELECT COUNT(*) FROM teams", [], |r| r.get(0))?;
            assert_eq!(count, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_integration_branch_is_named_once() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add(c, "root", "claude-code", None);
            let team = ensure_for_root(c, "root", 100)?;
            assert_eq!(get(c, &team)?.unwrap().integration_branch, None);
            assert_eq!(set_integration_branch(c, &team, "hq/team-a")?, "hq/team-a");
            assert_eq!(set_integration_branch(c, &team, "hq/other")?, "hq/team-a");
            assert_eq!(
                get(c, &team)?.unwrap().integration_branch.as_deref(),
                Some("hq/team-a")
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn helpers_of_every_kind_count_but_idle_panes_and_queued_runs_do_not() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add(c, "a", "claude-code", None);
            add(c, "b", "codex", None);
            add(c, "idle", "codex", None);
            add(c, "pane", "claude-code", None);
            c.execute(
                "UPDATE harness_sessions SET last_agent_status = 'idle' WHERE id = 'idle'",
                [],
            )?;
            c.execute(
                "UPDATE harness_sessions SET origin = 'desktop' WHERE id = 'pane'",
                [],
            )?;
            run(c, "r-running", "running");
            run(c, "r-queued", "queued");
            run(c, "r-done", "completed");
            c.execute(
                "UPDATE subagent_runs SET settled_at = 5 WHERE run_id = 'r-done'",
                [],
            )?;
            assert_eq!(
                live_helpers(c, None)?,
                Live {
                    sessions: 2,
                    in_process: 1
                }
            );
            // A session being resumed is already marked running and is not counted twice.
            assert_eq!(live_helpers(c, Some("a"))?.sessions, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_run_on_a_teams_task_joins_the_team_and_shows_in_its_counts() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add(c, "root", "claude-code", Some("task-1"));
            let team = ensure_for_root(c, "root", 1)?;
            assert_eq!(for_task(c, "task-1")?.as_deref(), Some(team.as_str()));
            assert_eq!(for_task(c, "other")?, None);
            run(c, "r1", "running");
            assign_run(c, "r1", &team)?;
            let live = live_in_team(c, &team)?;
            assert_eq!((live.sessions, live.in_process), (1, 1));
            assert_eq!(runs_in_team(c, &team)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn assigning_a_session_marks_its_edge_row_too() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add(c, "edge1", "hq-edge", None);
            c.execute(
                "INSERT INTO edge_sessions (session_id, repo, branch, phase) VALUES ('edge1', 'o/r', 'b', 'start')",
                [],
            )?;
            assign_session(c, "edge1", "team-x")?;
            let team: Option<String> = c.query_row(
                "SELECT team_id FROM edge_sessions WHERE session_id = 'edge1'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(team.as_deref(), Some("team-x"));
            Ok(())
        })
        .unwrap();
    }
}
