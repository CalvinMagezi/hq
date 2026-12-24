//! A helper that failed at a sign-in, limit or sandbox before changing anything is moved to the
//! next lane, and the owner hears nothing unless that cannot be done.

use super::tests::{TEST_HOST_BUDGET, seed_for, task_state};
use super::*;
use hq_tools::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// A host with one agent (`name`, in `state`, drawing `screen`) that also answers the calls a
/// move makes: a look at the folder, closing the workspace and starting a new agent.
pub(super) fn host(
    dir: &Path,
    name: &str,
    state: &str,
    screen: &str,
    changed: u32,
) -> ScriptedHost {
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
pub(super) fn seed_failing(db: &Database, id: &str) -> String {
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
    let task = seed_failing(&db, "hs-old-a");
    let host = host(
        tmp.path(),
        "hs-old-a",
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
    seed_failing(&db, "hs-old-b");
    // Two changed files: the screen's words are the helper's own output.
    let host = host(
        tmp.path(),
        "hs-old-b",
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
    seed_failing(&db, "hs-old-c");
    let host = host(
        tmp.path(),
        "hs-old-c",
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
    seed_failing(&db, "hs-old-d");
    let host = host(
        tmp.path(),
        "hs-old-d",
        "exited",
        "sandbox-exec: sandbox_apply: Operation not permitted",
        0,
    );

    sweep_with_failover(&db, &host).await;

    let all = sessions(&db);
    let events: Vec<_> = db
        .with_conn(|c| registry::list_events(c, "hs-old-d", 50))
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
    sweep_stalled(&db, &host).await;
    assert_eq!(event_count(&db, "hs-sit", "stall_redirect"), 1);
    assert_eq!(event_count(&db, "hs-sit", "stalled"), 1);
}

#[tokio::test]
async fn the_lead_of_a_stuck_worker_hears_that_it_is_stuck() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-still");
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET parent_session_id = 'hs-lead' WHERE id = 'hs-still'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let host = host(
        tmp.path(),
        "hs-still",
        "working",
        "Running the migration",
        0,
    );
    for _ in 0..4 {
        sweep_stalled(&db, &host).await;
    }
    let told: Vec<(String, String)> = db
        .with_conn(move |c| {
            let mut stmt = c.prepare(
                "SELECT to_session_id, body FROM task_comments WHERE task_id = ?1 AND to_session_id IS NOT NULL",
            )?;
            let rows = stmt
                .query_map([task], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .unwrap();
    assert_eq!(told.len(), 1, "once per stall: {told:?}");
    assert_eq!(told[0].0, "hs-lead");
    assert!(told[0].1.contains("may be stuck"), "{told:?}");
    assert!(told[0].1.contains("Running the migration"), "{told:?}");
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

/// Makes the host's `workspace create` slow while `dir/slow` exists (`dir/entered` appears when it
/// is reached) and, with `dir/fail`, fail afterwards: the start a cut-off sweep leaves behind.
fn slow_start(dir: &Path) {
    let path = dir.join("scripted-host");
    let script = std::fs::read_to_string(&path).unwrap();
    let hook = "d=\"$(dirname \"$0\")\"\ncase \"$*\" in *\"workspace create\"*) if [ -f \"$d/slow\" ]; then touch \"$d/entered\"; sleep 1; [ -f \"$d/fail\" ] && exit 2; fi ;; esac\n";
    let (first, rest) = script.split_once("case \"$*\" in").unwrap();
    std::fs::write(&path, format!("{first}{hook}case \"$*\" in{rest}")).unwrap();
}

/// Begins the move of `id` and drops it as soon as the host is asked to start the replacement, the
/// way a daemon that stops mid-move does. (A sweep that is cut off no longer drops it.)
async fn move_cut_off(db: &Database, host: &ScriptedHost, dir: &Path, id: &str) {
    let entered = dir.join("entered");
    let row = db.with_conn(|c| registry::get(c, id)).unwrap().unwrap();
    let failure = hq_tools::harness_session::failover::classify(
        "Error: You've hit your usage limit. Try again at 9pm.",
    )
    .unwrap();
    let (cfg, host) = (config(), host.clone());
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    tokio::select! {
        _ = failover::try_move(db, Some(&cfg), &row, &failure, &resolve) => panic!("the move finished before it was cut off"),
        _ = async { while !entered.exists() { tokio::time::sleep(Duration::from_millis(10)).await } } => {}
    }
}

/// What the supervisor does first on its next pass, two minutes on. The rest of the pass is left
/// out: the scripted host does not list the replacement, so a full pass would read it as gone.
async fn next_pass(db: &Database, host: &ScriptedHost) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE failover_attempts SET started_at = started_at - 200",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    recover_now(db, host).await;
}

async fn recover_now(db: &Database, host: &ScriptedHost) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    failover::recover_interrupted(db, Some(&config()), &resolve).await;
}

fn attempt_of(db: &Database, id: &str) -> hq_db::failover_attempts::Attempt {
    db.with_conn(|c| hq_db::failover_attempts::get(c, id))
        .unwrap()
        .expect("an attempt was recorded")
}

#[tokio::test]
async fn a_move_cut_off_after_its_replacement_started_is_adopted_not_doubled() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-cut-a");
    let host = host(
        tmp.path(),
        "hs-cut-a",
        "done",
        "Error: You've hit your usage limit. Try again at 9pm.",
        0,
    );
    slow_start(tmp.path());
    std::fs::write(tmp.path().join("slow"), "").unwrap();

    move_cut_off(&db, &host, tmp.path(), "hs-cut-a").await;
    assert_eq!(attempt_of(&db, "hs-cut-a").status, "started");
    // The launch runs on its own task and lands after its caller is gone, with nothing written
    // on either session about the move.
    for _ in 0..200 {
        if sessions(&db).len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(sessions(&db).len(), 2, "the replacement landed");
    let new = sessions(&db)[1].0.clone();
    let landed = db.with_conn(|c| registry::get(c, &new)).unwrap().unwrap();
    assert_eq!(landed.pm_wake, None, "the move was never written down");

    next_pass(&db, &host).await;

    let all = sessions(&db);
    assert_eq!(all.len(), 2, "no second replacement: {all:?}");
    let after = attempt_of(&db, "hs-cut-a");
    assert_eq!(after.status, "moved");
    assert_eq!(after.replacement_id.as_deref(), Some(new.as_str()));
    let landed = db.with_conn(|c| registry::get(c, &new)).unwrap().unwrap();
    assert_eq!(landed.pm_wake.as_deref(), Some(registry::WAKE_MOVED));
    assert_eq!(landed.owner_thread.as_deref(), Some("th-1"));
    assert_eq!(owner_items(&db), 0, "the owner is not asked");
    assert!(task_state(&db, &task).1 >= 1, "the task shows the move");

    // Later passes find nothing left to do.
    next_pass(&db, &host).await;
    assert_eq!(sessions(&db).len(), 2);
}

#[tokio::test]
async fn a_move_cut_off_before_anything_started_is_retried_once_on_the_next_pass() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-cut-b");
    let host = host(
        tmp.path(),
        "hs-cut-b",
        "done",
        "Error: You've hit your usage limit. Try again at 9pm.",
        0,
    );
    slow_start(tmp.path());
    std::fs::write(tmp.path().join("slow"), "").unwrap();
    std::fs::write(tmp.path().join("fail"), "").unwrap();

    move_cut_off(&db, &host, tmp.path(), "hs-cut-b").await;
    // Let the abandoned launch finish and clean up after itself.
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert_eq!(
        sessions(&db).len(),
        1,
        "nothing landed: {:?}",
        sessions(&db)
    );
    assert_eq!(attempt_of(&db, "hs-cut-b").status, "started");
    std::fs::remove_file(tmp.path().join("slow")).unwrap();

    // Too soon: the first launch could still land, so the next pass leaves it alone.
    recover_now(&db, &host).await;
    assert_eq!(sessions(&db).len(), 1);

    next_pass(&db, &host).await;

    let all = sessions(&db);
    assert_eq!(all.len(), 2, "exactly one replacement: {all:?}");
    assert_eq!(all[1].1, "codex");
    assert_eq!(attempt_of(&db, "hs-cut-b").status, "moved");
    assert_eq!(attempt_of(&db, "hs-cut-b").tries, 2);
    assert_eq!(owner_items(&db), 0);
}

#[tokio::test]
async fn a_move_that_keeps_being_cut_off_is_reported_to_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-cut-c");
    let host = host(tmp.path(), "hs-cut-c", "idle", "A quiet helper", 0);
    let failure = hq_tools::harness_session::failover::classify(
        "Error: You've hit your usage limit. Try again at 9pm.",
    )
    .unwrap();
    db.with_conn(|c| {
        for _ in 0..3 {
            hq_db::failover_attempts::begin(c, "hs-cut-c", &failure.to_json(), 1)?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(attempt_of(&db, "hs-cut-c").tries, 3);

    sweep_with_failover(&db, &host).await;

    assert_eq!(sessions(&db).len(), 1, "no replacement was started");
    assert_eq!(attempt_of(&db, "hs-cut-c").status, "gave_up");
    let body: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body FROM value_items WHERE dedup_key = 'session-failover-interrupted-hs-cut-c'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(
        body.contains("cut off") && body.contains("usage or rate limit"),
        "{body}"
    );
    assert!(
        !body.contains("9pm"),
        "screen text is never repeated: {body}"
    );

    // Said once: another pass changes nothing.
    sweep_with_failover(&db, &host).await;
    assert_eq!(sessions(&db).len(), 1);
}

#[tokio::test]
async fn supervisor_records_failover_declined_when_no_lane_is_available() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-nolane");
    let host = host(
        tmp.path(),
        "hs-nolane",
        "done",
        "Invalid API key · Please run /login",
        0,
    );
    let mut cfg = config();
    // Only the failed lane is configured, so routing has no other lane to move to.
    cfg.agent_host.routing.code = vec!["claude-code".into()];
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let mut sweep = Sweep::within(TEST_HOST_BUDGET);
    sweep.config = Some(Arc::new(cfg));
    supervise(&db, None, resolve, sweep).await.unwrap();

    assert_eq!(sessions(&db).len(), 1);
    assert_eq!(owner_items(&db), 1);
    let declined: Vec<serde_json::Value> = db
        .with_conn(|c| registry::list_events(c, "hs-nolane", 50))
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "failover_declined")
        .filter_map(|e| e.detail.and_then(|d| serde_json::from_str(&d).ok()))
        .collect();
    assert_eq!(declined.len(), 1, "{declined:?}");
    assert_eq!(declined[0]["kind"], "auth");
    assert!(declined[0]["why"].as_str().is_some_and(|w| !w.is_empty()));
    let skipped = declined[0]["routing"]["skipped"].as_array().unwrap();
    assert!(
        skipped.iter().any(|s| s["harness"] == "claude-code"),
        "{skipped:?}"
    );
}

#[tokio::test]
async fn supervisor_records_failover_declined_when_failover_is_declined() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-disabled");
    let host = host(
        tmp.path(),
        "hs-disabled",
        "done",
        "Invalid API key · Please run /login",
        0,
    );
    let mut cfg = config();
    cfg.agent_host.failover.enabled = false;
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let mut sweep = Sweep::within(TEST_HOST_BUDGET);
    sweep.config = Some(Arc::new(cfg));
    supervise(&db, None, resolve, sweep).await.unwrap();

    assert_eq!(sessions(&db).len(), 1);
    assert_eq!(owner_items(&db), 1);
    let declined: Vec<serde_json::Value> = db
        .with_conn(|c| registry::list_events(c, "hs-disabled", 50))
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "failover_declined")
        .filter_map(|e| e.detail.and_then(|d| serde_json::from_str(&d).ok()))
        .collect();
    assert_eq!(declined.len(), 1, "{declined:?}");
    assert_eq!(declined[0]["kind"], "auth");
    assert!(
        declined[0]["why"]
            .as_str()
            .is_some_and(|w| w.contains("switched off")),
        "{declined:?}"
    );
}
