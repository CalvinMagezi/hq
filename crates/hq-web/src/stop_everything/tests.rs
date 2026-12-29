use super::*;
use hq_core::grants::SandboxDelta;
use hq_db::sandbox_grants as sandbox;

fn db() -> Database {
    Database::open_memory().unwrap()
}

fn waiting_item(db: &Database, source: &str, kind: ValueKind, key: &str) -> String {
    let item = ValueItem::new(source, kind, "t", "b").with_dedup_key(key);
    let id = item.id.clone();
    hq_db::value_items::emit(db, &item).unwrap();
    id
}

fn state_of(db: &Database, id: &str) -> String {
    db.with_conn(|c| {
        Ok(
            c.query_row("SELECT state FROM value_items WHERE id = ?1", [id], |r| {
                r.get::<_, String>(0)
            })?,
        )
    })
    .unwrap()
}

fn sandbox_row(db: &Database, session: &str, state: &str, now: i64) -> String {
    let delta = SandboxDelta::default();
    sandbox::file(
        db,
        &sandbox::NewGrant {
            session_id: session,
            task_id: None,
            host: "local",
            repo: "/r",
            capability: "fs_write",
            resource: session,
            delta: &delta,
            state,
            decided_by: sandbox::BY_OWNER,
            helper_reason: "",
            decision_note: "",
            expires_at: None,
        },
        now,
    )
    .unwrap()
}

#[test]
fn it_takes_back_every_permission_of_every_chat_and_declines_what_waits() {
    let db = db();
    let now = chrono::Utc::now().timestamp();
    // Permissions from two different chats: nothing is kept for being in another one.
    hq_db::owner_command_grants::grant(&db, "web:a", "mac", "/w", "git add", 3600).unwrap();
    hq_db::owner_command_grants::grant(&db, "web:b", "mac", "/w", "cargo test", 3600).unwrap();
    let policy = hq_core::command_policy::resolve("builder", &Default::default())
        .unwrap()
        .unwrap()
        .with_approved("git push origin x");
    db.with_conn(|c| hq_db::session_policies::record(c, "s1", &policy))
        .unwrap();
    hq_db::owner_folder_grants::grant(&db, "web:a", "/w", 3600).unwrap();
    hq_db::folder_grants::grant(&db, "mac", "/work", "connector").unwrap();
    db.with_conn(|c| hq_db::helper_waits::note(c, "web:a", Some("{}"), false, false, now))
        .unwrap();
    let live = sandbox_row(&db, "s1", sandbox::ACTIVE, now);
    let asked = sandbox_row(&db, "s2", sandbox::PENDING, now);
    let rule = sandbox_row(&db, "task:T-1", sandbox::ACTIVE, now);
    // A tool call waiting for approval, a helper's access request, and things that are not
    // approvals and must be left alone.
    let call = waiting_item(&db, "chat", ValueKind::ActionNeeded, "call-1");
    hq_db::owner_approvals::record(&db, &call, "host_run", &json!({"argv": ["ls"]})).unwrap();
    let access = waiting_item(
        &db,
        "sandbox-grants",
        ValueKind::ActionNeeded,
        "sandbox-grant:x",
    );
    let command = waiting_item(
        &db,
        "session-command",
        ValueKind::ActionNeeded,
        "command-approval:x",
    );
    let note = waiting_item(&db, "notify_owner", ValueKind::Fyi, "n-1");
    let question = waiting_item(&db, "notify_owner", ValueKind::ActionNeeded, "q-1");

    let report = run(&db);
    assert_eq!(report.waiting_starts, 1);

    assert_eq!(report.commands, 3);
    assert_eq!(report.folders, 2);
    assert_eq!(
        report.sandbox_grants, 2,
        "the live grant and the standing rule"
    );
    assert_eq!(report.standing_rules, 1);
    assert_eq!(report.declined, 3);
    assert!(report.complete(), "{:?}", report.failed);
    assert_eq!(
        sandbox::get(&db, &live).unwrap().unwrap().state,
        sandbox::REVOKED
    );
    assert_eq!(
        sandbox::get(&db, &rule).unwrap().unwrap().state,
        sandbox::REVOKED
    );
    assert_eq!(
        sandbox::get(&db, &asked).unwrap().unwrap().state,
        sandbox::DECLINED
    );
    assert!(
        hq_db::owner_command_grants::list(&db, "web:a")
            .unwrap()
            .is_empty()
    );
    assert!(
        hq_db::owner_command_grants::list(&db, "web:b")
            .unwrap()
            .is_empty()
    );
    assert!(
        hq_db::owner_folder_grants::list(&db, "web:a")
            .unwrap()
            .is_empty()
    );
    assert!(hq_db::folder_grants::list(&db).unwrap().is_empty());
    assert_eq!(state_of(&db, &call), "dismissed");
    assert_eq!(state_of(&db, &access), "dismissed");
    assert_eq!(state_of(&db, &command), "dismissed");
    assert_eq!(
        state_of(&db, &note),
        "pending",
        "a notice is not an approval"
    );
    assert_eq!(
        state_of(&db, &question),
        "pending",
        "a question is not an approval"
    );
}

#[test]
fn a_second_press_finds_nothing_and_says_so() {
    let db = db();
    hq_db::owner_command_grants::grant(&db, "web:a", "mac", "/w", "git add", 3600).unwrap();
    assert!(!run(&db).nothing_was_open());
    let again = run(&db);
    assert!(again.nothing_was_open() && again.complete());
    assert!(again.summary().starts_with("Nothing was open"));
}

#[test]
fn a_helper_that_cannot_be_stopped_is_named_and_the_rest_still_goes_through() {
    let db = db();
    hq_db::owner_command_grants::grant(&db, "web:a", "mac", "/w", "git add", 3600).unwrap();
    // A running helper on a computer HQ does not know: the stop fails, and says so.
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: "hs-1",
                harness: "claude-code",
                label: "auth fix",
                cwd: "/tmp",
                mission_id: None,
                placement: registry::Placement {
                    host: "no-such-computer",
                    agent_name: "hs-1",
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    let report = run(&db);
    assert_eq!(
        report.commands, 1,
        "the permissions went first and went through"
    );
    assert_eq!(report.helpers_stopped, 0);
    assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
    assert!(report.failed[0].contains("auth fix"), "{:?}", report.failed);
    assert!(
        report.failed[0].ends_with("HQ stops it when its computer answers"),
        "{:?}",
        report.failed
    );
    assert_eq!(hq_db::helper_stops::owed(&db).unwrap(), ["hs-1"]);
    assert!(report.summary().contains("Not done:"));
}

#[test]
fn the_summary_reads_as_one_plain_sentence() {
    let report = Report {
        commands: 2,
        folders: 1,
        declined: 1,
        helpers_stopped: 2,
        unsandboxed: 1,
        terminals_closed: 1,
        ..Report::default()
    };
    assert_eq!(
        report.summary(),
        "HQ took back 3 computer permissions, ended 1 approval to run a helper without its sandbox, declined 1 waiting request, closed 1 open terminal and stopped 2 helpers. Stopped helpers keep their work and can be resumed."
    );
    assert!(!report.summary().contains('\u{2014}'), "no em dash");
}

#[test]
fn it_pauses_every_outside_agent_key_and_the_summary_says_so() {
    let db = db();
    let made = db
        .with_conn(|c| hq_db::principals::create(c, "codex", "openai", "cli-local", "notes"))
        .unwrap();
    let report = run(&db);
    assert_eq!(report.agent_keys_paused, 1);
    assert!(
        report.summary().contains("paused 1 outside agent key"),
        "{}",
        report.summary()
    );
    let standing = db
        .with_conn(|c| hq_db::principals::standing(c, &made.key))
        .unwrap();
    assert!(matches!(standing, hq_db::principals::Standing::Paused(_)));
    assert_eq!(
        run(&db).agent_keys_paused,
        0,
        "a second press has nothing left to pause"
    );
}

#[test]
fn it_leaves_one_inbox_line_with_the_counts_and_no_names() {
    let db = db();
    hq_db::owner_command_grants::grant(&db, "web:a", "mac", "/Users/alice/p", "git add", 3600)
        .unwrap();
    let report = run(&db);
    leave_inbox_line(&db, &report);
    let items =
        hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
    let lines: Vec<_> = items.iter().filter(|i| i.source_task == SOURCE).collect();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].body.contains("1 computer permission"));
    assert!(!lines[0].body.contains("alice"), "no path in the line");
}

#[test]
fn a_press_with_nothing_open_leaves_no_inbox_line() {
    let db = db();
    let report = run(&db);
    assert!(report.nothing_was_open());
    leave_inbox_line(&db, &report);
    let items =
        hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
    assert!(items.is_empty());
}

#[test]
fn it_cancels_the_work_hq_started_inside_itself() {
    use hq_db::subagent_runs as runs;
    let db = db();
    let now = chrono::Utc::now().timestamp();
    let new = runs::NewRun {
        run_id: "run-1".into(),
        parent_run_id: None,
        parent_turn_id: None,
        origin: None,
        task_id: None,
        child_id: "c1".into(),
        role: "researcher".into(),
        goal: "read the docs".into(),
        success_criteria: Vec::new(),
        required_tools: Vec::new(),
        detached: true,
        owner_pid: None,
        followup_depth: 0,
    };
    db.with_conn(|c| runs::insert_run(c, &new, now)).unwrap();

    let report = run(&db);
    assert_eq!(report.runs_cancelled, 1);
    assert_eq!(report.summary(), "HQ ended 1 piece of work of its own.");
    let row = db.with_conn(|c| runs::get(c, "run-1")).unwrap().unwrap();
    assert_eq!(row.exec_status, runs::EXEC_CANCELLED);
    assert_eq!(run(&db).runs_cancelled, 0);
}

/// A reply carries on calling tools that need no card, so a press that left it running would not
/// have stopped everything.
#[tokio::test]
async fn it_stops_every_reply_in_progress_and_says_how_many() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    for thread in ["main", "topic"] {
        state
            .active_chat_turns
            .write()
            .await
            .insert(thread.into(), crate::ws::ChatTurnSlot::never_ending());
    }
    let res = stop_handler(State(state.clone())).await;
    assert_eq!(res.status(), 200);
    assert!(state.active_chat_turns.read().await.is_empty());
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["report"]["replies_stopped"], 2);
    assert_eq!(body["summary"], "HQ stopped 2 replies it was writing.");
}

#[test]
fn lite_does_not_serve_it() {
    assert!(!crate::profile_gate::lite_allows("/api/stop-everything"));
}

/// Only the owner's apps and terminal press this: nothing in the tools, the agent or the MCP
/// gateway names the module or the route, so no model, helper or connector can ask for it.
#[test]
fn no_tool_or_mcp_route_reaches_stop_everything() {
    const NAMES: [&str; 3] = ["stop-everything", "stop_everything", "revoke_every"];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
        let mut stack = vec![crates.join(krate)];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for name in NAMES {
                        assert!(!text.contains(name), "{} names {name}", path.display());
                    }
                }
            }
        }
    }
}

/// A job card is a permission: after the press no helper under it, resumed or not, has a
/// pre-approved push, and the report and its summary say so.
#[test]
fn it_ends_every_job_card_of_every_chat() {
    let db = db();
    let now = chrono::Utc::now().timestamp();
    let fields = |branch: &'static str| ("/work/app", "laptop", "acme/app", branch);
    let a = hq_db::job_cards::create(&db, "web:a", fields("hq/a"), (3600, 2), now).unwrap();
    hq_db::job_cards::create(&db, "web:b", fields("hq/b"), (3600, 2), now).unwrap();
    assert!(hq_db::job_cards::link_session(&db, &a, "hs-helper", now).unwrap());
    assert!(
        hq_db::job_cards::active_for_session(&db, "hs-helper", now + 1)
            .unwrap()
            .is_some()
    );

    let report = run(&db);
    assert_eq!(report.job_cards, 2);
    assert!(!report.nothing_was_open());
    assert!(
        report.summary().contains("2 job cards"),
        "{}",
        report.summary()
    );
    for chat in ["web:a", "web:b"] {
        assert!(
            hq_db::job_cards::active_for_scope(&db, chat, now + 1)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        hq_db::job_cards::active_for_session(&db, "hs-helper", now + 1)
            .unwrap()
            .is_none(),
        "a resumed helper has no pre-approved push"
    );
    assert_eq!(run(&db).job_cards, 0, "a second press finds none");
}

/// A charter is a standing yes for a piece of work: the press ends every one, and the summary says so.
#[test]
fn it_ends_every_charter_of_every_chat() {
    use hq_core::charter::{Charter, Fields, Scope};
    let db = db();
    let now = chrono::Utc::now().timestamp();
    let charter = Charter::from_fields(Fields {
        goal: "Build the launcher",
        scope: Scope {
            hosts: vec![],
            folders: vec!["/work/app".into()],
            repos: vec!["acme/app".into()],
            tasks: vec![],
        },
        ..Fields::default()
    })
    .unwrap();
    for chat in ["web:a", "web:b"] {
        hq_db::charters::create(&db, chat, &charter, now).unwrap();
    }
    let report = run(&db);
    assert_eq!(report.charters, 2);
    assert!(!report.nothing_was_open());
    assert!(
        report.summary().contains("2 charters"),
        "{}",
        report.summary()
    );
    for chat in ["web:a", "web:b"] {
        assert!(
            hq_db::charters::active_for_scope(&db, chat, now + 1)
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(run(&db).charters, 0, "a second press finds none");
}

#[test]
fn it_ends_an_outside_agents_leave_to_read_a_machine_and_voids_an_unused_yes() {
    let db = db();
    let now = chrono::Utc::now().timestamp();
    hq_db::machine_grants::grant(
        &db,
        "pr_codex",
        &["laptop".to_string()],
        hq_db::machine_grants::Tier::Basic,
        now,
        3600,
    )
    .unwrap();
    let id = waiting_item(
        &db,
        "machine-read",
        ValueKind::ActionNeeded,
        "machine-read:k",
    );
    assert!(hq_db::value_items::approve_by_id(&db, &id).unwrap());
    let report = run(&db);
    assert_eq!(report.machine_reads, 1);
    assert!(
        report.summary().contains("outside agent to read a machine"),
        "{}",
        report.summary()
    );
    assert!(
        hq_db::machine_grants::active_for(&db, "pr_codex", now)
            .unwrap()
            .is_empty()
    );
    assert!(
        !hq_db::value_items::is_signed_approval(&db, "machine-read:k").unwrap_or(false),
        "an approval nobody used is void"
    );
    assert_eq!(run(&db).machine_reads, 0);
}

#[test]
fn it_declines_and_voids_every_kind_of_permission_request() {
    let db = db();
    for source in hq_db::approval_requests::SOURCES {
        let yes = waiting_item(
            &db,
            source,
            ValueKind::ActionNeeded,
            &format!("{source}:yes"),
        );
        assert!(hq_db::value_items::approve_by_id(&db, &yes).unwrap());
        waiting_item(
            &db,
            source,
            ValueKind::ActionNeeded,
            &format!("{source}:open"),
        );
    }
    let report = run(&db);
    let kinds = hq_db::approval_requests::SOURCES.len();
    assert_eq!((report.declined, report.approvals_voided), (kinds, kinds));
    for source in hq_db::approval_requests::SOURCES {
        assert!(
            !hq_db::value_items::consume_approval(&db, &format!("{source}:yes")).unwrap(),
            "{source}"
        );
    }
}
