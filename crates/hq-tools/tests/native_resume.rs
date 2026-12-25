//! A restarted built-in host holds agents that had env until HQ supplies it.
#![cfg(unix)]

use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
use hq_host::{Host, ReadSource, Server, SpawnSpec};
use hq_tools::agent_host::{Host as HostHandle, NativeBackend};
use hq_tools::harness_session::resume_awaiting;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const SESSION: &str = "hs-restart";

fn sh(script: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), script.into()]
}

#[test]
fn a_restarted_host_gets_each_agents_env_back_from_hq() {
    let tmp = tempfile::tempdir().unwrap();
    let (first_dir, second_dir) = (tmp.path().join("one"), tmp.path().join("two"));

    // The host before the restart: an agent launched with HQ's session id.
    let first = Host::new().with_state_dir(&first_dir);
    let mut spec = SpawnSpec::new(SESSION, sh("sleep 60"), std::env::temp_dir());
    spec.env = vec![("HQ_SESSION_ID".into(), SESSION.into())];
    spec.resume_argv = Some(sh("echo session=$HQ_SESSION_ID; sleep 60"));
    first.spawn(spec).unwrap();

    // What a crash leaves behind, read by a fresh host.
    std::fs::create_dir_all(&second_dir).unwrap();
    std::fs::copy(
        first_dir.join("session.json"),
        second_dir.join("session.json"),
    )
    .unwrap();
    let second = Arc::new(Host::new().with_state_dir(&second_dir));
    assert!(second.restore().restored.is_empty());
    let server = Server::bind(&second_dir, second.clone()).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: SESSION,
                harness: "claude-code",
                label: "t",
                cwd: "/tmp",
                mission_id: None,
                placement: Placement {
                    host: "native",
                    agent_name: SESSION,
                    workspace_id: SESSION,
                    pane_id: SESSION,
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    // A session on another host may share the agent name; it must not win.
    // Inserted last so the newest-first listing offers it first.
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: "hs-elsewhere",
                harness: "codex",
                label: "t",
                cwd: "/tmp",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: SESSION,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    let mut rows = db.with_conn(|c| registry::list(c, None, 10)).unwrap();
    rows.sort_by_key(|r| r.host == "native");

    let backend: HostHandle = Arc::new(NativeBackend::new(&second_dir));
    resume_awaiting(&Arc::new(db.clone()), &rows, &backend);

    let deadline = Instant::now() + WAIT;
    let screen = loop {
        let text = second
            .read(SESSION, ReadSource::Visible, 0)
            .unwrap_or_default();
        if text.contains("session=hs-restart") || Instant::now() > deadline {
            break text;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        screen.contains("session=hs-restart"),
        "screen was: {screen}"
    );
    assert!(backend.awaiting().unwrap().is_empty());

    stop.stop();
    thread.join().unwrap();
}

#[test]
fn a_reported_conversation_id_becomes_the_hosts_restart_command() {
    use hq_host::Client;
    use hq_tools::agent_host::{HostBackend, LaunchRequest};
    use hq_tools::harness_session::refresh_restart_command;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let host = Arc::new(Host::new().with_state_dir(&dir));
    let server = Server::bind(&dir, host).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let backend: HostHandle = Arc::new(NativeBackend::new(&dir));
    backend
        .launch(&LaunchRequest {
            name: SESSION.into(),
            kind: "claude".into(),
            cwd: std::env::temp_dir().to_string_lossy().into(),
            label: "t".into(),
            env: vec![],
            args: vec![],
            command: Some("f() { echo started; cat; }; f".into()),
            resume_args: Some(vec!["-c".into()]),
            mcp: None,
            start_timeout: WAIT,
            policy: None,
            acp_argv: None,
            acp_model: None,
            strict: false,
            unsandboxed: None,
            grants: Default::default(),
            meta: vec![],
        })
        .unwrap();
    let saved_argv = || -> Vec<String> {
        let saved = std::fs::read_to_string(dir.join("session.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        serde_json::from_value(saved["panes"][0]["resume_argv"].clone()).unwrap()
    };
    let first = saved_argv();
    assert!(
        first.iter().any(|a| a == "--settings"),
        "a restart before the first report keeps the hooks too: {first:?}"
    );

    let mut client = Client::connect(&dir).unwrap();
    client
        .call(
            "agent.report",
            serde_json::json!({ "name": SESSION, "event": "SessionStart", "session_id": "conv-x" }),
        )
        .unwrap();

    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: SESSION,
                harness: "claude-code",
                label: "t",
                cwd: "/tmp",
                mission_id: None,
                placement: Placement {
                    host: "native",
                    agent_name: SESSION,
                    workspace_id: SESSION,
                    pane_id: SESSION,
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    let row = db
        .with_conn(|c| registry::get(c, SESSION))
        .unwrap()
        .unwrap();
    let agent = backend.agent(SESSION).unwrap().unwrap();
    assert_eq!(agent.agent_session_id.as_deref(), Some("conv-x"));

    refresh_restart_command(&db, &backend, &row, &agent).unwrap();

    let argv = saved_argv();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    assert_eq!(argv[0], "claude");
    let at = argv
        .iter()
        .position(|a| *a == "--resume")
        .expect("--resume missing");
    assert_eq!(argv[at + 1], "conv-x");
    assert!(
        argv.contains(&"--settings"),
        "hooks stay on after a restart: {argv:?}"
    );
    assert!(
        !argv.contains(&"-c"),
        "the id replaces continue-latest: {argv:?}"
    );

    stop.stop();
    thread.join().unwrap();
}

/// An approval to run without a sandbox that ran out `ago` seconds back.
fn approval_that_ran_out(db: &Database, ago: i64) {
    use hq_tools::agent_host::Lift;
    use hq_tools::harness_session::unsandboxed::{Grant, Where, record_approved};
    let grant = Grant {
        level: Lift::Wide,
        approval: "digest".into(),
        reason: "az needs my saved login".into(),
        asked_by: None,
        lifetime_secs: -ago,
        on_trust: false,
    };
    let at = Where {
        harness: "claude-code",
        host: "native",
        cwd: "/tmp",
        task: None,
    };
    record_approved(db, SESSION, &grant, &at).unwrap();
}

fn session_on_native(db: &Database) -> registry::HarnessSessionRow {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: SESSION,
                harness: "claude-code",
                label: "t",
                cwd: "/tmp",
                mission_id: None,
                placement: Placement {
                    host: "native",
                    agent_name: SESSION,
                    workspace_id: SESSION,
                    pane_id: SESSION,
                },
                purpose: None,
            },
        )?;
        registry::get(c, SESSION)
    })
    .unwrap()
    .unwrap()
}

/// A helper picks its own conversation id, and each new one makes HQ refresh the host's restart
/// command. That must not close the record of an approval that ran out while the helper still
/// runs: the sweep stops only helpers that have one.
#[test]
fn a_new_conversation_id_does_not_hide_a_helper_whose_approval_ran_out() {
    use hq_tools::harness_session::{refresh_restart_command, unsandboxed};
    let tmp = tempfile::tempdir().unwrap();
    let backend: HostHandle = Arc::new(NativeBackend::new(tmp.path()));
    let db = Arc::new(Database::open_memory().unwrap());
    let row = session_on_native(&db);
    approval_that_ran_out(&db, 5);
    let agent = hq_tools::agent_host::AgentInfo {
        name: Some(SESSION.into()),
        kind: "claude".into(),
        status: hq_tools::agent_host::AgentStatus::Working,
        pane_id: SESSION.into(),
        workspace_id: SESSION.into(),
        cwd: "/tmp".into(),
        title: None,
        state_change_seq: 1,
        launch_pending: false,
        agent_session_id: Some("conv-new".into()),
        exited: false,
        exit_code: None,
        rule: None,
        pending: None,
        pending_seq: None,
        acp: None,
    };
    // No host answers here; what counts is what the attempt leaves in the record.
    let _ = refresh_restart_command(&db, &backend, &row, &agent);
    let now = chrono::Utc::now().timestamp();
    let due = unsandboxed::due(&db, &Default::default(), now).unwrap();
    assert_eq!(due.len(), 1, "the sweep still has it to stop");
}

/// A restarted host holds its helpers as they were, sandbox off included, until HQ gives them
/// their environment.
#[test]
fn a_held_helper_whose_approval_ran_out_is_ended_and_not_brought_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let first = Host::new().with_state_dir(&dir);
    let mut spec = SpawnSpec::new(SESSION, sh("sleep 60"), std::env::temp_dir());
    spec.resume_argv = Some(sh("sleep 60"));
    spec.env = vec![("HQ_SESSION_ID".into(), SESSION.into())];
    first.spawn(spec).unwrap();
    first.shutdown();

    let second = Arc::new(Host::new().with_state_dir(&dir));
    second.restore();
    assert_eq!(second.awaiting().len(), 1);
    let server = Server::bind(&dir, second.clone()).unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || server.serve());

    let db = Arc::new(Database::open_memory().unwrap());
    let row = session_on_native(&db);
    approval_that_ran_out(&db, 5);
    let backend: HostHandle = Arc::new(NativeBackend::new(&dir));
    resume_awaiting(&db, &[row], &backend);

    assert!(second.list().is_empty(), "nothing was started");
    assert!(second.awaiting().is_empty(), "and nothing is held");
    let row = db
        .with_conn(|c| registry::get(c, SESSION))
        .unwrap()
        .unwrap();
    assert_eq!(row.status, registry::STATUS_STOPPED);
    let told = hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
    assert!(told.iter().any(|i| i.title.contains("approval ended")));

    stop.stop();
    thread.join().unwrap();
}
