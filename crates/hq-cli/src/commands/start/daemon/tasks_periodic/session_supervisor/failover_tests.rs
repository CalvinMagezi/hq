//! A helper that failed at a sign-in, limit or sandbox before changing anything is moved to the
//! next lane, and the owner hears nothing unless that cannot be done.

use super::tests::{TEST_HOST_BUDGET, seed_for, task_state};
use super::*;
use hq_tools::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// A host with one agent (`name`, in `state`, drawing `screen`) that also answers the calls a
/// move makes: a look at the folder, closing the workspace and starting a new agent.
fn host(dir: &Path, name: &str, state: &str, screen: &str, changed: u32) -> ScriptedHost {
    let status = if state == "exited" {
        r#","status":"exited","exit_code":1"#
    } else {
        ""
    };
    let agent = format!(
        r#"{{"agent":"claude","agent_status":"{}","cwd":"/t","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":3{status}}}"#,
        if state == "exited" { "unknown" } else { state }
    );
    let one = format!(r#"{{"id":"x","result":{{"type":"agent_info","agent":{agent}}}}}"#);
    let created = r#"{"id":"x","result":{"type":"workspace_created","workspace":{"workspace_id":"w9"},"root_pane":{"pane_id":"w9:p1"}}}"#;
    let ok = r#"{"id":"x","result":{"type":"ok"}}"#;
    let tree = format!(
        r#"{{"id":"x","result":{{"branch":null,"head":"abc","changed":{changed},"ahead":0,"behind":0}}}}"#
    );
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls.log\"\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"agents\":[{agent}]}}}}' ;;\n  *\"agent read\"*) printf '%s' '{}' ;;\n  *\"worktree status\"*) printf '%s' '{tree}' ;;\n  *\"workspace close\"*) printf '%s' '{ok}' ;;\n  *\"workspace create\"*) printf '%s' '{created}' ;;\n  *\"agent start\"*) printf '%s' '{ok}' ;;\n  *\"agent prompt\"*) printf '%s' '{ok}' ;;\n  *\"agent get {name}\"*) printf '%s' '{one}' ;;\n  *\"agent get\"*) n=$(echo \"$*\" | sed 's/.*agent get //; s/ .*//'); printf '{{\"id\":\"x\",\"result\":{{\"type\":\"agent_info\",\"agent\":{{\"agent\":\"claude\",\"agent_status\":\"idle\",\"cwd\":\"/t\",\"name\":\"%s\",\"pane_id\":\"w9:p1\",\"workspace_id\":\"w9\",\"state_change_seq\":1}}}}}}' \"$n\" ;;\n  *) exit 2 ;;\nesac\n",
        screen.replace('\'', "")
    );
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path).without_binary_preflight()
}

/// A chat-watched, driven code session on claude-code with a brief and a record of its folder.
fn seed_failing(db: &Database, id: &str) -> String {
    use hq_db::tasks as t;
    let task = db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                [],
            )?;
            let new = t::NewTask {
                title: "rate limit the login",
                created_by: "test",
                ..Default::default()
            };
            let task = t::create_task(c, "tk-1", "in-1", &new)?;
            let patch = t::TaskPatch {
                status: Some(t::STATUS_IN_PROGRESS.into()),
                ..Default::default()
            };
            t::update_task(c, &task.id, &patch, None)?;
            Ok(task.id)
        })
        .unwrap();
    seed_for(db, id, Some(&task));
    let id = id.to_string();
    db.with_conn(move |c| {
        registry::set_goal(
            c,
            &id,
            Some("Add rate limiting to the login endpoint"),
            Some("Login returns 429 after five failed attempts and cargo test passes"),
            registry::ACTOR_HQ,
        )?;
        registry::watch_from_chat(c, &id, "th-1", true)?;
        hq_db::session_briefs::record(c, &id, "Add rate limiting to the login endpoint")?;
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: &id,
                folder: "/t",
                worktree: None,
                repo: None,
                branch: None,
                detached: None,
                owns: &[],
                head: Some("abc"),
            },
        )?;
        Ok(())
    })
    .unwrap();
    task
}

fn config() -> HqConfig {
    let mut cfg = HqConfig::default();
    cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into()];
    cfg
}

async fn sweep_with_failover(db: &Database, host: &ScriptedHost) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let mut sweep = Sweep::within(TEST_HOST_BUDGET);
    sweep.config = Some(Arc::new(config()));
    supervise(db, None, resolve, sweep).await.unwrap();
}

fn sessions(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, harness, status FROM harness_sessions ORDER BY created_at, rowid",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .unwrap()
}

fn owner_items(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'session-error-screen-%' OR dedup_key LIKE 'session-exit-%'",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn a_helper_stopped_at_a_usage_limit_with_nothing_changed_moves_without_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-old");
    let host = host(
        tmp.path(),
        "hs-old",
        "done",
        "Error: You've hit your usage limit. Try again at 9pm.",
        0,
    );

    sweep_with_failover(&db, &host).await;

    let all = sessions(&db);
    assert_eq!(all.len(), 2, "one new session: {all:?}");
    assert_eq!(all[0].2, registry::STATUS_STOPPED);
    assert_eq!(all[1].1, "codex");
    assert_eq!(all[1].2, registry::STATUS_RUNNING);
    assert_eq!(owner_items(&db), 0, "the owner is not asked");
    // The task shows the move and is not blocked.
    let (status, comments) = task_state(&db, &task);
    assert_eq!(status, hq_db::tasks::STATUS_IN_PROGRESS);
    assert!(comments >= 1);
    let new = db
        .with_conn(|c| registry::get(c, &all[1].0))
        .unwrap()
        .unwrap();
    assert_eq!(new.owner_thread.as_deref(), Some("th-1"));
    assert_eq!(new.pm_wake.as_deref(), Some(registry::WAKE_MOVED));
}

#[tokio::test]
async fn the_same_failure_after_work_was_done_is_not_a_lane_problem() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-old");
    // Two changed files: the screen's words are the helper's own output.
    let host = host(
        tmp.path(),
        "hs-old",
        "done",
        "Fixed the tests. The old code printed: rate limit exceeded",
        2,
    );

    sweep_with_failover(&db, &host).await;

    let all = sessions(&db);
    assert_eq!(all.len(), 1, "nothing was started: {all:?}");
    assert_eq!(all[0].2, registry::STATUS_RUNNING);
}

#[tokio::test]
async fn a_sign_in_failure_that_cannot_move_still_reaches_the_owner_with_the_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-old");
    let host = host(
        tmp.path(),
        "hs-old",
        "done",
        "Invalid API key · Please run /login",
        0,
    );
    // No config reaches the supervisor, so lane failover is not in play.
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    supervise(&db, None, resolve, Sweep::within(TEST_HOST_BUDGET))
        .await
        .unwrap();

    assert_eq!(sessions(&db).len(), 1);
    assert_eq!(owner_items(&db), 1, "the owner is told once, as before");
}

#[tokio::test]
async fn a_helper_whose_process_died_at_a_sandbox_failure_is_started_again_on_the_next_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-old");
    let host = host(
        tmp.path(),
        "hs-old",
        "exited",
        "sandbox-exec: sandbox_apply: Operation not permitted",
        0,
    );

    sweep_with_failover(&db, &host).await;

    let all = sessions(&db);
    let events: Vec<_> = db
        .with_conn(|c| registry::list_events(c, "hs-old", 50))
        .unwrap()
        .into_iter()
        .map(|e| (e.kind, e.detail))
        .collect();
    assert_eq!(all.len(), 2, "{all:?} {events:?}");
    assert_eq!(all[0].2, registry::STATUS_EXITED);
    assert_eq!(all[1].1, "codex");
    assert_eq!(owner_items(&db), 0);
    let new = db
        .with_conn(|c| registry::get(c, &all[1].0))
        .unwrap()
        .unwrap();
    assert!(new.drive, "driven as the dead session was");
}

async fn sweep_stalled(db: &Database, host: &ScriptedHost) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let mut sweep = Sweep::within(TEST_HOST_BUDGET);
    sweep.config = Some(Arc::new(config()));
    sweep.stall_after = Some(Duration::ZERO);
    supervise(db, None, resolve, sweep).await.unwrap();
}

fn event_count(db: &Database, id: &str, kind: &str) -> usize {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, 500))
        .unwrap()
        .iter()
        .filter(|e| e.kind == kind)
        .count()
}

#[tokio::test]
async fn a_helper_sitting_still_at_its_prompt_is_spoken_to_once_before_anyone_hears() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-sit");
    let host = host(tmp.path(), "hs-sit", "idle", "> ", 0);
    // The first look only remembers the screen; the second finds it unchanged and speaks.
    sweep_stalled(&db, &host).await;
    assert_eq!(event_count(&db, "hs-sit", "stall_redirect"), 0);
    sweep_stalled(&db, &host).await;
    assert_eq!(event_count(&db, "hs-sit", "stall_redirect"), 1);
    assert_eq!(
        event_count(&db, "hs-sit", "stalled"),
        0,
        "nobody is told while the redirect has a chance"
    );
    // Still the same screen: the owner or chat hears, and no second redirect goes.
    host_reset_clock("hs-sit");
    sweep_stalled(&db, &host).await;
    sweep_stalled(&db, &host).await;
    assert_eq!(event_count(&db, "hs-sit", "stall_redirect"), 1);
    assert_eq!(event_count(&db, "hs-sit", "stalled"), 1);
}

/// The stall memory is the process's own and the first redirect left the watch told: forget it so
/// the next two looks count again from the same unchanged screen.
fn host_reset_clock(id: &str) {
    stall::forget(id);
}

#[tokio::test]
async fn a_helper_stuck_on_a_usage_limit_that_changed_nothing_moves_when_it_sits_still() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-lim");
    let host = host(
        tmp.path(),
        "hs-lim",
        "working",
        "You've hit your usage limit. Try again at 9pm.",
        0,
    );
    sweep_stalled(&db, &host).await;
    sweep_stalled(&db, &host).await;
    let all = sessions(&db);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].1, "codex");
    assert_eq!(event_count(&db, "hs-lim", "stall_redirect"), 0);
}

const LOGIN_WRAPPED: &str =
    "Error: Failed to refresh OAuth token. Please sign in\nagain with /login to continue.";

#[tokio::test]
async fn a_helper_blocked_at_a_login_screen_moves_instead_of_being_asked_about() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-blk");
    let host = host(tmp.path(), "hs-blk", "blocked", LOGIN_WRAPPED, 0);

    sweep_with_failover(&db, &host).await;

    let all = sessions(&db);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].1, "codex");
    assert_eq!(owner_items(&db), 0);
}

#[tokio::test]
async fn an_idle_login_screen_is_moved_and_never_typed_into() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-idl");
    let host = host(tmp.path(), "hs-idl", "idle", LOGIN_WRAPPED, 0);

    sweep_stalled(&db, &host).await;
    sweep_stalled(&db, &host).await;

    assert_eq!(event_count(&db, "hs-idl", "stall_redirect"), 0);
    assert_eq!(sessions(&db).len(), 2, "{:?}", sessions(&db));
}

#[tokio::test]
async fn a_login_screen_after_an_earlier_bare_finished_event_still_moves_on_a_clean_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-fin");
    db.with_conn(|c| {
        registry::record_event(
            c,
            "hs-fin",
            "finished",
            registry::ACTOR_HQ,
            Some("{\"seq\":1}"),
        )?;
        Ok(())
    })
    .unwrap();
    let host = host(tmp.path(), "hs-fin", "done", LOGIN_WRAPPED, 0);

    sweep_with_failover(&db, &host).await;

    assert_eq!(sessions(&db).len(), 2, "{:?}", sessions(&db));
    assert_eq!(owner_items(&db), 0);
}

#[tokio::test]
async fn a_keychain_refresh_failure_tells_the_owner_about_the_keychain_not_a_bad_login() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-key");
    let host = host(
        tmp.path(),
        "hs-key",
        "done",
        "Could not refresh your login: can't save to the\nKeychain. Please run /login again.",
        0,
    );
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    supervise(&db, None, resolve, Sweep::within(TEST_HOST_BUDGET))
        .await
        .unwrap();

    let (title, body): (String, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, body FROM value_items WHERE dedup_key LIKE 'session-error-screen-%'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert!(title.contains("could not refresh its login"), "{title}");
    assert!(
        body.contains("Keychain") && body.contains("sandbox"),
        "{body}"
    );
    assert!(!body.contains("Fix the login or key"), "{body}");
}

#[tokio::test]
async fn a_broad_auth_phrase_after_real_work_raises_nothing_and_moves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-wrk");
    let host = host(
        tmp.path(),
        "hs-wrk",
        "done",
        "Added the guard. The endpoint now answers: authentication required",
        2,
    );

    sweep_with_failover(&db, &host).await;

    assert_eq!(sessions(&db).len(), 1);
    assert_eq!(owner_items(&db), 0);
}
