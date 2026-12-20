use super::*;
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use rusqlite::params;

fn db() -> Database {
    Database::open_memory().unwrap()
}

fn run(c: &Connection, id: &str, team: &str, status: &str, role: &str) {
    c.execute(
        "INSERT INTO subagent_runs (run_id, child_id, goal, role, exec_status, started_at, last_activity_at, team_id)
         VALUES (?1, ?1, ?2, ?3, ?4, 1, 1, ?5)",
        params![id, format!("look into {id}\nmore detail"), role, status, team],
    )
    .unwrap();
}

fn team(c: &Connection, goal: &str) -> String {
    teams::create(
        c,
        &teams::New {
            goal: Some(goal.into()),
            ..teams::New::default()
        },
        now(),
    )
    .unwrap()
}

#[test]
fn a_team_lists_its_runs_with_a_first_line_and_working_ones_first() {
    let db = db();
    let id = db
        .with_conn(|c| {
            let id = team(c, "audit the vault");
            run(c, "r-done", &id, "completed", "explorer");
            c.execute(
                "UPDATE subagent_runs SET settled_at = 2 WHERE run_id = 'r-done'",
                [],
            )?;
            run(c, "r-live", &id, "running", "explorer");
            Ok(id)
        })
        .unwrap();
    let list = db
        .with_conn(|c| {
            teams::list_shown(c, 0, 10)?
                .iter()
                .map(|t| team_json(c, t, now()))
                .collect::<anyhow::Result<Vec<_>>>()
        })
        .unwrap();
    assert_eq!(list.len(), 1);
    let t = &list[0];
    assert_eq!(t["id"], id.as_str());
    assert_eq!(t["state"], "working");
    assert_eq!(t["live"], 1);
    assert_eq!(t["member_count"], 2);
    let members = t["members"].as_array().unwrap();
    assert_eq!(members[0]["id"], "r-live");
    assert_eq!(members[0]["label"], "look into r-live");
    assert_eq!(members[0]["purpose"], "explorer");
}

#[test]
fn a_team_nobody_joined_is_not_listed() {
    let db = db();
    db.with_conn(|c| {
        team(c, "alone");
        Ok(())
    })
    .unwrap();
    let n = db
        .with_conn(|c| Ok(teams::list_shown(c, 0, 10)?.len()))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn a_quiet_old_team_drops_off_the_list_but_a_working_one_stays() {
    let db = db();
    db.with_conn(|c| {
        let old = team(c, "old and over");
        run(c, "r1", &old, "completed", "explorer");
        c.execute(
            "UPDATE subagent_runs SET settled_at = 2 WHERE run_id = 'r1'",
            [],
        )?;
        c.execute("UPDATE teams SET created_at = 5 WHERE id = ?1", [&old])?;
        let busy = team(c, "old but busy");
        run(c, "r2", &busy, "running", "explorer");
        c.execute("UPDATE teams SET created_at = 5 WHERE id = ?1", [&busy])?;
        Ok(())
    })
    .unwrap();
    let goals: Vec<String> = db
        .with_conn(|c| {
            Ok(teams::list_shown(c, 1000, 10)?
                .into_iter()
                .filter_map(|t| t.goal)
                .collect())
        })
        .unwrap();
    assert_eq!(goals, vec!["old but busy".to_string()]);
}

#[test]
fn stopping_a_team_cancels_its_open_runs_and_leaves_finished_ones() {
    let db = Arc::new(db());
    let id = db
        .with_conn(|c| {
            let id = team(c, "stop me");
            run(c, "r-live", &id, "running", "explorer");
            run(c, "r-wait", &id, "queued", "explorer");
            run(c, "r-done", &id, "completed", "explorer");
            c.execute(
                "UPDATE subagent_runs SET settled_at = 2 WHERE run_id = 'r-done'",
                [],
            )?;
            Ok(id)
        })
        .unwrap();
    let report = stop_team(&db, &id).unwrap().unwrap();
    assert_eq!(report["runs_cancelled"], 2);
    assert_eq!(report["helpers_stopped"], 0);
    let status = |run: &str| -> String {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT exec_status FROM subagent_runs WHERE run_id = ?1",
                [run],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    };
    assert_eq!(status("r-live"), "cancelled");
    assert_eq!(status("r-wait"), "cancelled");
    assert_eq!(status("r-done"), "completed");
}

#[test]
fn stopping_an_unknown_team_is_not_found() {
    let db = Arc::new(db());
    assert!(stop_team(&db, "team-nope").unwrap().is_none());
}

#[test]
fn a_long_checkpoint_line_is_cut_to_one_short_line() {
    let long = format!("first line {}\nsecond", "x".repeat(400));
    let s = short(&long);
    assert!(s.chars().count() <= LINE_CHARS);
    assert!(s.ends_with('…'));
    assert!(!s.contains('\n'));
    assert_eq!(short("\n\n  hello \nthere"), "hello");
}

fn session(c: &Connection, id: &str, status: &str) {
    use hq_db::harness_sessions_registry::{NewSession, Placement};
    registry::insert(
        c,
        &NewSession {
            id,
            harness: "claude-code",
            label: "build the thing",
            cwd: "/tmp/repo",
            mission_id: None,
            placement: Placement {
                host: "local",
                agent_name: id,
                workspace_id: "w",
                pane_id: "w:p",
            },
            purpose: Some("builder"),
        },
    )
    .unwrap();
    c.execute(
        "UPDATE harness_sessions SET last_agent_status = ?2 WHERE id = ?1",
        params![id, status],
    )
    .unwrap();
}

#[test]
fn a_session_member_shows_its_agent_state_and_the_lead_comes_first() {
    let db = db();
    let json = db
        .with_conn(|c| {
            session(c, "lead", "idle");
            session(c, "worker", "blocked");
            let id = teams::ensure_for_root(c, "lead", now())?;
            teams::assign_session(c, "worker", &id)?;
            let team = teams::get(c, &id)?.unwrap();
            team_json(c, &team, now())
        })
        .unwrap();
    // The lead's own state says nothing about the work: it is listed, but never counted as a worker waiting.
    let members = json["members"].as_array().unwrap();
    assert_eq!(members[0]["id"], "lead");
    assert_eq!(members[0]["lead"], true);
    assert_eq!(members[1]["id"], "worker");
    assert_eq!(members[1]["waiting"], true);
    assert_eq!(members[1]["initials"], "CC");
    assert_eq!(json["waiting"], 1);
    assert_eq!(json["live"], 1);
    assert_eq!(json["state"], "working");
}

#[test]
fn a_task_with_no_checkpoint_gives_no_line() {
    let db = db();
    let lines = db
        .with_conn(|c| {
            Ok((
                checkpoint_lines(c, None),
                checkpoint_lines(c, Some("T-none")),
            ))
        })
        .unwrap();
    assert_eq!(lines.0, (None, None));
    assert_eq!(lines.1, (None, None));
}
