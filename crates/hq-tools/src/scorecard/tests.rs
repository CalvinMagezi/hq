use super::*;
use chrono::Duration;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::harness_sessions_registry as registry;

fn inputs(now: DateTime<Utc>) -> Inputs {
    Inputs {
        now,
        window_days: 7,
        skills_dir: None,
        registered_tools: None,
    }
}

fn find<'a>(s: &'a Snapshot, id: &str) -> &'a Measure {
    s.measures.iter().find(|m| m.id == id).expect("measure")
}

fn exec(db: &Database, sql: &str, args: &[&dyn rusqlite::ToSql]) {
    db.with_conn(|c| {
        c.execute(sql, args)?;
        Ok(())
    })
    .unwrap();
}

fn outcome(db: &Database, now: DateTime<Utc>, origin: &str, input: i64, cache: i64) {
    exec(
        db,
        "INSERT INTO task_outcomes (session_id, turn_idx, model, provider, task_hint, latency_ms,
             input_tokens, output_tokens, cost_usd, success, recorded_at, cache_read_tokens, origin)
         VALUES ('s', 0, 'm', 'p', 'chat', 10, ?1, 5, 0.0, 1, ?2, ?3, ?4)",
        &[&input, &now.timestamp(), &cache, &origin],
    );
}

fn session(db: &Database, id: &str) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id,
                harness: "claude",
                label: "",
                cwd: "/tmp/example",
                mission_id: None,
                placement: registry::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
}

#[test]
fn an_empty_install_measures_nothing_and_says_so() {
    let db = Database::open_memory().unwrap();
    let snap = collect(&db, &inputs(Utc::now()));
    for id in [
        "cache_share",
        "helper_prompts",
        "idle_after_done",
        "office_files",
        "owner_answered",
        "told_after_done",
        "blocked_moved",
    ] {
        let m = find(&snap, id);
        assert_eq!(m.value, None, "{id} must not invent a number");
        assert!(!m.note.is_empty(), "{id} must say why");
    }
    assert_eq!(find(&snap, "needs_you").value, Some(0.0));
    assert_eq!(find(&snap, "topic_route").value, None);
    assert_eq!(find(&snap, "lines").value, None);
    assert_eq!(find(&snap, "scenarios").value, None);
}

#[test]
fn cache_share_counts_chat_calls_only() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    outcome(&db, now - Duration::hours(2), "chat", 1000, 700);
    outcome(&db, now - Duration::hours(3), "chat", 1000, 700);
    outcome(&db, now - Duration::hours(3), "memory", 1000, 0);
    outcome(&db, now - Duration::days(30), "chat", 1000, 0);
    let m = find(&collect(&db, &inputs(now)), "cache_share").clone();
    assert_eq!(m.value, Some(70.0));
    assert!(m.note.contains("2 chat calls"), "{}", m.note);
}

#[test]
fn helper_prompts_are_counted_per_helper_started() {
    let db = Database::open_memory().unwrap();
    for id in ["hs-a", "hs-b"] {
        session(&db, id);
    }
    for (item, answered) in [("i1", true), ("i2", false)] {
        exec(
            &db,
            "INSERT INTO dialog_alerts (item_id, session_id, pending_seq, kind, options, answered_at)
             VALUES (?1, 'hs-a', 1, 'command', '[]', ?2)",
            &[&item, &answered.then_some("2020-01-01")],
        );
    }
    let m = find(&collect(&db, &inputs(Utc::now())), "helper_prompts").clone();
    assert_eq!(m.value, Some(1.0));
    assert!(m.note.contains("2 prompts") && m.note.contains("1 answered"));
}

#[test]
fn idle_time_runs_from_the_done_report_to_the_end() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    session(&db, "hs-a");
    let done = (now - Duration::minutes(50))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let ended = (now - Duration::minutes(20))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    exec(
        &db,
        "UPDATE harness_sessions SET status = 'exited', done_reported_at = ?1, updated_at = ?2",
        &[&done, &ended],
    );
    let m = find(&collect(&db, &inputs(now)), "idle_after_done").clone();
    assert!((m.value.unwrap() - 30.0).abs() < 0.5, "{:?}", m.value);
}

#[test]
fn the_stale_share_is_read_from_the_clearing_rules() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let mut expired =
        ValueItem::new("tips", ValueKind::ActionNeeded, "A title", "body").with_dedup_key("tip-1");
    expired.created_at = now - Duration::days(10);
    hq_db::value_items::insert(&db, &expired).unwrap();
    let mut fresh =
        ValueItem::new("tips", ValueKind::ActionNeeded, "Another", "body").with_dedup_key("tip-2");
    fresh.created_at = now - Duration::hours(1);
    hq_db::value_items::insert(&db, &fresh).unwrap();
    exec(&db, "UPDATE value_items SET state = 'delivered'", &[]);
    let snap = collect(&db, &inputs(now));
    assert_eq!(find(&snap, "needs_you").value, Some(2.0));
    assert_eq!(find(&snap, "stale_share").value, Some(50.0));
}

#[test]
fn office_files_are_a_share_of_all_exports() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now().timestamp();
    for tool in [
        "office_export",
        "office_export",
        "office_export",
        "vault_export",
    ] {
        exec(
            &db,
            "INSERT INTO tool_usage (tool_name, agent_name, session_id, timestamp, success)
             VALUES (?1, 'a', 's', ?2, 1)",
            &[&tool, &now],
        );
    }
    let m = find(&collect(&db, &inputs(Utc::now())), "office_files").clone();
    assert_eq!(m.value, Some(75.0));
}

#[test]
fn unused_tools_are_the_registered_ones_nobody_called() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    exec(
        &db,
        "INSERT INTO tool_usage (tool_name, agent_name, session_id, timestamp, success)
         VALUES ('vault_search', 'a', 's', ?1, 1)",
        &[&now.timestamp()],
    );
    let mut i = inputs(now);
    assert_eq!(find(&collect(&db, &i), "unused_tools").value, None);
    i.registered_tools = Some(vec![
        "vault_search".into(),
        "host_run".into(),
        "pr_merge".into(),
    ]);
    let m = find(&collect(&db, &i), "unused_tools").clone();
    assert_eq!(m.value, Some(2.0));
    assert!(m.note.contains("host_run, pr_merge"), "{}", m.note);
}

#[test]
fn self_made_tools_are_counted_and_never_named() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let i = inputs(now);
    assert_eq!(find(&collect(&db, &i), "self_tools").value, None);
    hq_db::self_tools::start_state(&db, "momo-total", now.timestamp() - 100).unwrap();
    hq_db::self_tools::start_state(&db, "csv-tidy", now.timestamp() - 100).unwrap();
    hq_db::self_tools::record_run(&db, "momo-total", now.timestamp(), true).unwrap();
    hq_db::self_tools::record_run(&db, "momo-total", now.timestamp(), false).unwrap();
    hq_db::self_tools::turn_off(&db, "csv-tidy", hq_db::self_tools::IDLE_REASON, 1).unwrap();
    let m = find(&collect(&db, &i), "self_tools").clone();
    assert_eq!(m.value, Some(1.0));
    assert!(m.note.contains("2 made, 1 on, 1 switched"), "{}", m.note);
    assert!(
        m.note.contains("2 runs in all, 1 of them failed"),
        "{}",
        m.note
    );
    assert!(
        !m.note.contains("momo") && !m.note.contains("csv"),
        "{}",
        m.note
    );
}

#[test]
fn skills_made_and_retired_come_from_the_audit_trail() {
    let dir = tempfile::tempdir().unwrap();
    let now = Utc::now();
    let line = |name: &str, version: u32, disposition: &str, at: DateTime<Utc>| {
        format!(
            "{{\"ts\":\"{}\",\"name\":\"{name}\",\"version\":{version},\"sha256\":\"x\",\"disposition\":\"{disposition}\"}}\n",
            at.to_rfc3339()
        )
    };
    let text = [
        line("new-one", 1, "adopted", now - Duration::days(1)),
        line("new-one", 2, "adopted", now - Duration::days(1)),
        line("gone", 3, "deleted", now - Duration::days(2)),
        line("old", 1, "adopted", now - Duration::days(60)),
    ]
    .concat();
    std::fs::write(dir.path().join("_audit.jsonl"), text).unwrap();
    let mut i = inputs(now);
    i.skills_dir = Some(dir.path().to_path_buf());
    let db = Database::open_memory().unwrap();
    let m = find(&collect(&db, &i), "skills_churn").clone();
    assert_eq!(m.value, Some(1.0));
    assert!(m.note.contains("1 retired"), "{}", m.note);
}

#[test]
fn a_run_is_compared_with_the_one_before_and_history_survives_the_note() {
    let at = Utc::now();
    let one = |cache: f64, idle: Option<f64>| Snapshot {
        at,
        window_days: 7,
        measures: vec![
            Measure::new(
                "cache_share",
                "Cache share",
                Unit::Percent,
                Better::Up,
                cache,
                "n".into(),
            ),
            match idle {
                Some(v) => Measure::new("idle", "Idle", Unit::Minutes, Better::Down, v, "n".into()),
                None => {
                    Measure::not_measured("idle", "Idle", Unit::Minutes, Better::Down, "no data")
                }
            },
        ],
    };
    let first = render(&one(70.0, Some(30.0)), &[]);
    assert!(first.contains("first reading"));
    let history = history_in(&first);
    assert_eq!(history.len(), 1);

    let second = render(&one(80.0, None), &history);
    assert!(second.contains("up 10.0%, better"), "{second}");
    assert!(second.contains("not measured") && second.contains("no data"));
    assert_eq!(history_in(&second).len(), 2);

    let third = render(&one(60.0, Some(40.0)), &history_in(&second));
    assert!(third.contains("down 20.0%, worse"), "{third}");
}

#[test]
fn old_runs_are_trimmed_and_a_damaged_state_is_no_history() {
    let at = Utc::now();
    let snap = Snapshot {
        at,
        window_days: 7,
        measures: vec![],
    };
    let many: Vec<Snapshot> = (0..HISTORY_RUNS + 5).map(|_| snap.clone()).collect();
    assert_eq!(history_in(&render(&snap, &many)).len(), HISTORY_RUNS);
    assert!(history_in("<!-- hq-scorecard-state {not json} -->").is_empty());
    assert!(history_in("no state here").is_empty());
}

#[test]
fn the_note_carries_counts_and_never_the_words_of_a_chat() {
    let db = Database::open_memory().unwrap();
    let mut item = ValueItem::new(
        "tips",
        ValueKind::ActionNeeded,
        "Call Moses about the school fees",
        "secret body",
    )
    .with_dedup_key("tip-1");
    item.created_at = Utc::now();
    hq_db::value_items::insert(&db, &item).unwrap();
    let text = render(&collect(&db, &inputs(Utc::now())), &[]);
    assert!(!text.contains("Moses") && !text.contains("secret"));
}

#[test]
fn what_came_of_hq_speaking_first_is_counted() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let at = |mins: i64| (now - Duration::minutes(mins)).to_rfc3339();
    let text = |mins: i64| {
        (now - Duration::minutes(mins))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    };
    exec(
        &db,
        "INSERT INTO chat_threads (thread_id, title, created_at, updated_at)
         VALUES ('main', 't', ?1, ?1)",
        &[&at(3000)],
    );
    let say = |id: &str, role: &str, mins: i64, meta: Option<&str>| {
        exec(
            &db,
            "INSERT INTO chat_messages (message_id, thread_id, role, content, created_at, meta)
             VALUES (?1, 'main', ?2, 'x', ?3, ?4)",
            &[&id, &role, &at(mins), &meta],
        );
    };
    let done = r#"{"driver":{"mode":"pulse_wrap","reason":"pulse"}}"#;
    let silent = r#"{"driver":{"mode":"pulse_wrap","reason":"pulse_continue"}}"#;
    say("m1", "assistant", 2000, Some(done));
    say("u1", "user", 1990, None);
    say("m2", "assistant", 1000, Some(done));
    say("u2", "user", 500, None);
    say("m3", "assistant", 1500, Some(silent));
    // Too new to judge.
    say("m4", "assistant", 10, Some(done));

    // Finished half an hour before the first message; the second finished long after the last.
    for (id, mins) in [("hs-told", 2030), ("hs-waiting", 2)] {
        session(&db, id);
        exec(
            &db,
            "UPDATE harness_sessions SET owner_thread = 'main', done_reported_at = ?2
             WHERE id = ?1",
            &[&id, &text(mins)],
        );
    }

    let snap = collect(&db, &inputs(now));
    let answered = find(&snap, "owner_answered");
    assert_eq!(answered.value, Some(50.0), "{}", answered.note);
    let told = find(&snap, "told_after_done");
    assert!((told.value.unwrap() - 30.0).abs() < 0.1, "{told:?}");
    assert!(told.note.contains("1 of 2"), "{}", told.note);
}

#[test]
fn a_task_that_left_blocked_is_counted_once() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    assert_eq!(
        find(&collect(&db, &inputs(now)), "blocked_moved").value,
        None
    );
    db.with_conn(|c| {
        hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Work", "work", "WK")?;
        let task = hq_db::tasks::NewTask {
            title: "x",
            created_by: "test",
            ..Default::default()
        };
        hq_db::tasks::create_task(c, "t1", "in-1", &task)?;
        for status in ["blocked", "to_do", "blocked", "to_do"] {
            c.execute(
                "INSERT INTO task_events (task_id, event_type, from_status, to_status)
                 VALUES ('t1', 'entered_to_do',
                         (SELECT status FROM tasks WHERE id = 't1'), ?1)",
                [status],
            )?;
            c.execute("UPDATE tasks SET status = ?1 WHERE id = 't1'", [status])?;
        }
        Ok(())
    })
    .unwrap();
    let snap = collect(&db, &inputs(now));
    assert_eq!(find(&snap, "blocked_moved").value, Some(1.0));
}
