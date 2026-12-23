use super::*;
use chrono::Duration;

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339()
}

fn sqlite_ts(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn item(db: &Database, id: &str, source: &str, state: &str, at: DateTime<Utc>) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO value_items (id, source_task, kind, title, body, state, created_at)
             VALUES (?1, ?2, 'action_needed', 't', 'b', ?3, ?4)",
            params![id, source, state, ts(at)],
        )?;
        Ok(())
    })
    .unwrap();
}

fn decision(
    db: &Database,
    id: &str,
    tool: &str,
    shape: &str,
    verdict: &str,
    wait: i64,
    at: DateTime<Utc>,
) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO approval_decisions (item_id, tool, shape, folder_class, verdict, seconds_waited, asked_at, decided_at)
             VALUES (?1, ?2, ?3, 'work_folder', ?4, ?5, ?6, ?6)",
            params![id, tool, shape, verdict, wait, sqlite_ts(at)],
        )?;
        Ok(())
    })
    .unwrap();
}

fn session(db: &Database, id: &str, status: &str, from: DateTime<Utc>, to: DateTime<Utc>) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO harness_sessions (id, harness, agent_name, cwd, logfile, status, created_at, updated_at)
             VALUES (?1, 'claude', 't', '/w', '/l', ?2, ?3, ?4)",
            params![id, status, sqlite_ts(from), sqlite_ts(to)],
        )?;
        Ok(())
    })
    .unwrap();
}

fn user_message(db: &Database, id: &str, at: DateTime<Utc>) {
    db.with_conn(|c| {
        c.execute(
            "INSERT OR IGNORE INTO chat_threads (thread_id, title, created_at, updated_at)
             VALUES ('main', 'm', ?1, ?1)",
            params![ts(at)],
        )?;
        c.execute(
            "INSERT INTO chat_messages (message_id, thread_id, role, content, created_at)
             VALUES (?1, 'main', 'user', 'hi', ?2)",
            params![id, ts(at)],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn an_empty_database_reads_as_nothing_asked() {
    let db = Database::open_memory().unwrap();
    let c = census(&db, 7, Utc::now()).unwrap();
    assert_eq!(c.total_asks, 0);
    assert!(c.sources.is_empty() && c.host_run_shapes.is_empty() && c.escalations.is_empty());
    assert_eq!(c.load.asks_per_helper_hour, None);
    assert_eq!(c.load.counts.line(), None);
}

#[test]
fn decisions_count_by_tool_and_host_run_by_stripped_shape() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let t = now - Duration::hours(3);
    decision(&db, "a", "host_run", "cargo build", "approved", 40, t);
    decision(&db, "b", "host_run", "cargo build", "approved", 20, t);
    decision(&db, "c", "host_run", "brew install", "declined", 5, t);
    decision(&db, "d", "pr_merge", "", "expired", 600, t);
    decision(
        &db,
        "old",
        "host_run",
        "ls",
        "approved",
        1,
        now - Duration::days(9),
    );
    let c = census(&db, 7, now).unwrap();
    assert_eq!(
        c.total_asks, 4,
        "the nine-day-old decision is outside the window"
    );
    let host = c.sources.iter().find(|s| s.detail == "host_run").unwrap();
    assert_eq!((host.asked, host.approved, host.declined), (3, 2, 1));
    assert_eq!(host.wait_secs, 65);
    assert_eq!(c.sources[0].detail, "host_run", "most asked first");
    let merge = c.sources.iter().find(|s| s.detail == "pr_merge").unwrap();
    assert_eq!((merge.expired, merge.answered), (1, 0));
    assert_eq!(c.host_run_shapes[0].shape, "cargo build");
    assert_eq!(c.host_run_shapes[0].asked, 2);
    assert_eq!(c.host_run_shapes[1].shape, "brew install");
}

#[test]
fn a_waiting_approval_counts_once_and_a_decided_one_is_not_counted_twice() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    item(
        &db,
        "w",
        "owner-approval",
        "delivered",
        now - Duration::hours(1),
    );
    item(
        &db,
        "x",
        "owner-approval",
        "engaged",
        now - Duration::hours(1),
    );
    db.with_conn(|c| {
        for id in ["w", "x"] {
            c.execute(
                "INSERT INTO owner_approvals (item_id, tool, args, created_at) VALUES (?1, 'host_run', '{}', ?2)",
                params![id, sqlite_ts(now - Duration::hours(1))],
            )?;
        }
        Ok(())
    })
    .unwrap();
    decision(
        &db,
        "x",
        "host_run",
        "cargo test",
        "approved",
        30,
        now - Duration::hours(1),
    );
    let c = census(&db, 7, now).unwrap();
    let host = c.sources.iter().find(|s| s.detail == "host_run").unwrap();
    assert_eq!((host.asked, host.waiting, host.approved), (2, 1, 1));
    assert!(
        c.sources.iter().all(|s| s.source != "other_gate"),
        "the approval items are not counted again as other gates"
    );
}

#[test]
fn dialogs_grants_asks_and_other_gates_each_count_in_their_own_row() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let t = now - Duration::hours(2);
    item(&db, "d1", "session-dialog", "engaged", t);
    item(&db, "g1", "sandbox-grants", "delivered", t);
    item(&db, "m1", "session-merge", "engaged", t);
    item(&db, "m2", "session-merge", "pending", t);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO dialog_alerts (item_id, session_id, pending_seq, kind, options, created_at, answered_at)
             VALUES ('d1', 's', 1, 'command', '[]', ?1, ?2)",
            params![sqlite_ts(t), sqlite_ts(t + Duration::seconds(90))],
        )?;
        c.execute(
            "INSERT INTO sandbox_grants (id, session_id, capability, resource, state, decided_by, requested_at, decided_at)
             VALUES ('1', 's', 'path', 'x', 'active', 'owner', ?1, ?2)",
            params![t.timestamp(), t.timestamp() + 30],
        )?;
        c.execute(
            "INSERT INTO sandbox_grants (id, session_id, capability, resource, state, decided_by, requested_at)
             VALUES ('2', 's', 'path', 'y', 'active', 'policy', ?1)",
            params![t.timestamp()],
        )?;
        c.execute(
            "INSERT INTO owner_asks (id, scope, dedup_key, title, risk, questions_json, created_at, expires_at)
             VALUES ('a', 'x', 'k', 't', 'R1', '[]', ?1, ?2)",
            params![t.timestamp(), t.timestamp() + 86_400],
        )?;
        Ok(())
    })
    .unwrap();
    let c = census(&db, 1, now).unwrap();
    let row = |source: &str| c.sources.iter().find(|s| s.source == source).unwrap();
    assert_eq!(
        (
            row("dialog").asked,
            row("dialog").answered,
            row("dialog").wait_secs
        ),
        (1, 1, 90)
    );
    assert_eq!(
        (
            row("sandbox_grant").asked,
            row("sandbox_grant").approved,
            row("sandbox_grant").wait_secs
        ),
        (1, 1, 30),
        "a grant HQ's policy settled alone is not an ask"
    );
    assert_eq!((row("owner_ask").asked, row("owner_ask").waiting), (1, 1));
    let gate = row("other_gate");
    assert_eq!(
        (
            gate.detail.as_str(),
            gate.asked,
            gate.approved,
            gate.waiting
        ),
        ("session-merge", 2, 1, 1)
    );
    assert_eq!(c.total_asks, 5);
}

#[test]
fn escalations_count_by_kind_and_never_carry_a_command() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    db.with_conn(|c| {
        for (kind, outcome) in [("command", "escalated"), ("command", "escalated"), ("edit", "escalated"), ("command", "allowed"), ("weird secret", "escalated")] {
            c.execute(
                "INSERT INTO harness_session_events (session_id, kind, actor, detail, created_at)
                 VALUES ('s', 'policy_decision', 'policy', ?1, ?2)",
                params![
                    serde_json::json!({"kind": kind, "outcome": outcome, "rule": "sh -c rm -rf /tmp/x"}).to_string(),
                    sqlite_ts(now - Duration::hours(1)),
                ],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let c = census(&db, 7, now).unwrap();
    assert_eq!(
        c.escalations,
        vec![
            ("command".to_string(), 2),
            ("edit".to_string(), 1),
            ("unknown".to_string(), 1)
        ]
    );
    let json = serde_json::to_string(&c).unwrap();
    assert!(!json.contains("rm -rf") && !json.contains("secret"));
}

#[test]
fn helper_hours_clip_to_the_window_and_a_stale_running_session_stops_at_its_last_update() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    // Two hours, all inside a 24 h window.
    session(
        &db,
        "a",
        "finished",
        now - Duration::hours(5),
        now - Duration::hours(3),
    );
    // Started two days ago, ended 20 h ago: only 4 h of it fall in the window.
    session(
        &db,
        "b",
        "finished",
        now - Duration::hours(48),
        now - Duration::hours(20),
    );
    // Running and fresh: counts to now (1 h).
    session(
        &db,
        "c",
        "running",
        now - Duration::hours(1),
        now - Duration::minutes(5),
    );
    // Running but silent for 10 h: counts to its last update only (1 h).
    session(
        &db,
        "d",
        "running",
        now - Duration::hours(12),
        now - Duration::hours(10) - Duration::hours(1),
    );
    let l = load(&db, 24, now).unwrap();
    assert!(
        (l.helper_hours - (2.0 + 4.0 + 1.0 + 1.0)).abs() < 0.05,
        "{}",
        l.helper_hours
    );
}

#[test]
fn an_hour_the_owner_touched_nothing_is_away_and_pings_in_it_are_counted() {
    let db = Database::open_memory().unwrap();
    // Half past an hour, so a clock hour boundary never splits the test.
    let now = DateTime::<Utc>::from_timestamp(1_800_001_800, 0).unwrap();
    user_message(&db, "m", now - Duration::hours(2));
    item(
        &db,
        "p1",
        "session-merge",
        "pending",
        now - Duration::hours(2),
    ); // the hour the owner was here
    item(
        &db,
        "p2",
        "session-merge",
        "pending",
        now - Duration::hours(5),
    ); // away
    item(
        &db,
        "p3",
        "session-publish",
        "pending",
        now - Duration::hours(6),
    ); // away
    let l = load(&db, 8, now).unwrap();
    assert_eq!(l.pings, 2);
    // 8 h back from half past the hour spans 9 clock hours, one of them active.
    assert_eq!(l.away_hours, 8);
}

#[test]
fn the_load_rates_come_from_the_whole_census() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    for i in 0..4 {
        decision(
            &db,
            &format!("d{i}"),
            "host_run",
            "cargo run",
            "approved",
            10,
            now - Duration::hours(2),
        );
    }
    session(
        &db,
        "s",
        "finished",
        now - Duration::hours(4),
        now - Duration::hours(2),
    );
    let c = census(&db, 1, now).unwrap();
    assert_eq!(c.load.counts.asks, 4);
    assert_eq!(c.load.asks_per_helper_hour, Some(2.0));
}

#[test]
fn connector_cards_are_counted_by_the_tool_they_asked_to_run() {
    let db = Database::open_memory().unwrap();
    let now = Utc::now();
    let at = now - Duration::hours(1);
    for (id, key) in [
        ("a", "connector:grant-1:git_log:aaaa"),
        ("b", "connector:grant-1:git_log:bbbb"),
        ("c", "connector:grant-2:list_dir:cccc"),
    ] {
        item(&db, id, "mcp-connector", "engaged", at);
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET dedup_key = ?2 WHERE id = ?1",
                params![id, key],
            )?;
            Ok(())
        })
        .unwrap();
    }
    let c = census(&db, 7, now).unwrap();
    assert_eq!(
        c.connector_tools,
        [("git_log".to_string(), 2), ("list_dir".to_string(), 1)]
    );
}
