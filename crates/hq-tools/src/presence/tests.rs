use super::*;
use hq_db::subagent_runs::NewRun;

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn tool(db: &Arc<Database>) -> PresenceTool {
    PresenceTool {
        db: db.clone(),
        turns: Turns::default(),
    }
}

fn add_run(db: &Database, id: &str) {
    let run = NewRun {
        run_id: id.into(),
        parent_run_id: None,
        parent_turn_id: None,
        origin: None,
        task_id: None,
        child_id: "c".into(),
        role: "verifier".into(),
        goal: "x".repeat(200),
        success_criteria: Vec::new(),
        required_tools: Vec::new(),
        detached: false,
        owner_pid: None,
        followup_depth: 0,
    };
    db.with_conn(|c| runs::insert_run(c, &run, Utc::now().timestamp()))
        .unwrap();
}

fn add_session(db: &Database, id: &str, origin: &str, parent: Option<&str>, status: &str) {
    db.with_conn(|c| {
        sessions::insert(
            c,
            &sessions::NewSession {
                id,
                harness: "claude-code",
                label: "worker",
                cwd: "/tmp",
                mission_id: None,
                placement: sessions::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        sessions::set_origin(c, id, origin)?;
        if let Some(parent) = parent {
            sessions::set_parent(c, id, parent, 1)?;
        }
        sessions::set_seen(c, id, status)
    })
    .unwrap();
}

fn ids(reply: &Value) -> Vec<(&str, &str)> {
    reply["helpers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["id"].as_str().unwrap(), h["state"].as_str().unwrap()))
        .collect()
}

#[test]
fn an_idle_hq_reports_no_turn_and_no_helpers() {
    let reply = tool(&db()).reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(
        reply["turn"],
        json!({"active": false, "since": null, "activity": null, "recent": []})
    );
    assert_eq!(reply["approval"], Value::Null);
    assert_eq!(reply["helpers"], json!([]));
    assert_eq!(reply["done_today"], 0);
}

#[test]
fn a_running_turn_is_reported_until_it_ends() {
    let tool = tool(&db());
    let guard = tool.turns.begin();
    let busy = tool.reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(busy["turn"]["active"], true);
    assert_eq!(busy["turn"]["activity"], "thinking");
    drop(guard);
    let after = tool.reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(after["turn"]["active"], false);
}

#[test]
fn a_short_run_is_listed_as_done_and_leaves_after_the_window() {
    let db = db();
    add_run(&db, "r1");
    db.with_conn(|c| {
        c.execute(
            "UPDATE subagent_runs SET exec_status = 'completed', settled_at = ?1",
            [Utc::now().timestamp()],
        )?;
        Ok(())
    })
    .unwrap();
    let tool = tool(&db);
    let reply = tool.reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(ids(&reply), [("r1", "done")]);
    assert!(reply["helpers"][0].get("title").is_none());
    let later = Utc::now() + chrono::Duration::seconds(ENDED_WINDOW_SECS + 5);
    assert_eq!(tool.reply(&json!({}), later).unwrap()["helpers"], json!([]));
}

#[test]
fn a_run_far_past_its_deadline_is_left_out() {
    let db = db();
    add_run(&db, "lost");
    let later = Utc::now() + chrono::Duration::days(2);
    assert_eq!(
        tool(&db).reply(&json!({}), later).unwrap()["helpers"],
        json!([])
    );
}

#[test]
fn only_sessions_hq_started_and_their_descendants_are_listed() {
    let db = db();
    add_session(&db, "mine", sessions::ORIGIN_ASK, None, "working");
    add_session(&db, "child", sessions::ORIGIN_MCP, Some("mine"), "blocked");
    add_session(&db, "theirs", sessions::ORIGIN_MCP, None, "working");
    let reply = tool(&db).reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(ids(&reply), [("mine", "working"), ("child", "blocked")]);
    assert_eq!(reply["helpers"][1]["parent_id"], "mine");
}

#[test]
fn a_long_list_is_cut_and_counted_and_titles_stay_short() {
    let db = db();
    for n in 0..MAX_HELPERS + 3 {
        add_run(&db, &format!("r{n}"));
    }
    let reply = tool(&db)
        .reply(&json!({"title": true}), Utc::now())
        .unwrap();
    assert_eq!(reply["helpers"].as_array().unwrap().len(), MAX_HELPERS);
    assert_eq!(reply["helpers_omitted"], 3);
    let title = reply["helpers"][0]["title"].as_str().unwrap();
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
}

#[test]
fn a_bad_since_is_refused() {
    let reply = tool(&db()).reply(&json!({"since": "yesterday"}), Utc::now());
    assert!(reply.is_err());
}

#[test]
fn a_session_spawned_by_a_relay_turn_is_listed() {
    let db = db();
    add_session(&db, "relay", sessions::ORIGIN_MCP, None, "working");
    db.with_conn(|c| sessions::record_event(c, "relay", sessions::EVENT_STARTED_BY_HQ, "hq", None))
        .unwrap();
    let reply = tool(&db).reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(ids(&reply), [("relay", "working")]);
}

#[test]
fn a_crash_is_failed_and_a_later_edit_does_not_bring_it_back() {
    let db = db();
    add_session(&db, "boom", sessions::ORIGIN_ASK, None, "working");
    db.with_conn(|c| {
        sessions::set_status(c, "boom", sessions::STATUS_EXITED)?;
        sessions::record_event(
            c,
            "boom",
            "exited",
            "supervisor",
            Some(r#"{"exit_code":2}"#),
        )
    })
    .unwrap();
    let tool = tool(&db);
    let reply = tool.reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(ids(&reply), [("boom", "failed")]);
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_session_events SET created_at = datetime('now', '-1 day')",
            [],
        )?;
        sessions::set_status(c, "boom", sessions::STATUS_EXITED)
    })
    .unwrap();
    assert_eq!(
        tool.reply(&json!({}), Utc::now()).unwrap()["helpers"],
        json!([])
    );
}

#[test]
fn a_session_the_supervisor_lost_sight_of_is_not_shown_as_working() {
    let db = db();
    add_session(&db, "asleep", sessions::ORIGIN_ASK, None, "working");
    let later = Utc::now() + chrono::Duration::seconds(SEEN_STALE_SECS + 5);
    assert_eq!(
        tool(&db).reply(&json!({}), later).unwrap()["helpers"],
        json!([])
    );
}

#[test]
fn the_oldest_waiting_approval_is_named_without_its_text() {
    use hq_core::types::{ValueItem, ValueKind};
    let db = db();
    let ask = |key: &str, hours_ago: i64| {
        let mut item =
            ValueItem::new("t", ValueKind::Proposal, "secret title", "body").with_dedup_key(key);
        item.created_at = Utc::now() - chrono::Duration::hours(hours_ago);
        hq_db::value_items::insert(&db, &item).unwrap();
        item.id
    };
    ask("merge-approval:new", 1);
    let old = ask("publish-grant:old", 2);
    ask("note:older-but-not-an-approval", 3);
    let reply = tool(&db).reply(&json!({}), Utc::now()).unwrap();
    assert_eq!(reply["approval"]["inbox_id"], old);
    assert!(reply["approval"]["since"].is_string());
    assert!(reply["approval"].get("title").is_none());
    assert_eq!(reply["turn"]["activity"], "waiting_approval");
    assert!(!reply.to_string().contains("secret"));
}

#[test]
fn a_session_gives_its_label_and_folder_name_only_when_titles_are_asked_for() {
    let db = db();
    add_session(&db, "mine", sessions::ORIGIN_ASK, None, "working");
    let tool = tool(&db);
    let bare = tool.reply(&json!({}), Utc::now()).unwrap();
    assert!(bare["helpers"][0].get("label").is_none());
    assert!(bare["helpers"][0].get("cwd_name").is_none());
    let full = tool.reply(&json!({"title": true}), Utc::now()).unwrap();
    assert_eq!(full["helpers"][0]["label"], "worker");
    assert_eq!(full["helpers"][0]["cwd_name"], "tmp");
}

#[test]
fn a_waiting_command_is_named_by_program_and_action_only() {
    use hq_core::types::{ValueItem, ValueKind};
    for (command, expected) in [
        ("git push https://user:hunter2@example.com main", "git push"),
        ("/usr/bin/curl -H hunter2 example.com", "curl"),
        ("echo hunter", "echo"),
        ("TOKEN=hunter2 git push", "approve an action"),
    ] {
        let db = db();
        let item = ValueItem::new("t", ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key("owner-approval:web:t1:bash:ab");
        hq_db::value_items::insert(&db, &item).unwrap();
        hq_db::owner_approvals::record(&db, &item.id, "bash", &json!({ "command": command }))
            .unwrap();
        let reply = tool(&db)
            .reply(&json!({"title": true}), Utc::now())
            .unwrap();
        assert_eq!(reply["approval"]["title"], expected, "{command}");
        assert!(!reply.to_string().contains("hunter"));
    }
}

#[test]
fn the_last_three_results_stay_listed_after_their_helpers_leave() {
    let db = db();
    for n in 0..4 {
        add_run(&db, &format!("r{n}"));
        db.with_conn(|c| {
            c.execute(
                "UPDATE subagent_runs SET exec_status = 'completed', settled_at = ?1
                 WHERE run_id = ?2",
                (Utc::now().timestamp() - 600 + n, format!("r{n}")),
            )?;
            Ok(())
        })
        .unwrap();
    }
    add_session(&db, "boom", sessions::ORIGIN_ASK, None, "working");
    db.with_conn(|c| {
        sessions::set_status(c, "boom", sessions::STATUS_EXITED)?;
        sessions::record_event(
            c,
            "boom",
            "exited",
            "supervisor",
            Some(r#"{"exit_code":2}"#),
        )
    })
    .unwrap();
    let reply = tool(&db).reply(&json!({}), Utc::now()).unwrap();
    let results = reply["finished"].as_array().unwrap();
    let states: Vec<_> = results
        .iter()
        .map(|r| r["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["failed", "done", "done"]);
    assert!(results[0].get("title").is_none());
}
