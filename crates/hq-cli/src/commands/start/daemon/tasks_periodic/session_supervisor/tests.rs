use super::*;
use hq_tools::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A pane redraw as a terminal would have logged it: cursor hiding, screen
/// erase, an OSC title, colour runs, and carriage returns between rows.
const ANSI_SAMPLE: &str = "\x1b[?25l\x1b[2J\x1b[H\x1b]0;osc-window-title\x07\r\x1b[38;5;242m> working\x1b[0m\r\n\x1b[1mFINAL ANSWER: 42\x1b[0m\r\n\x1b[?25h";

/// A host whose `agent list` reports `agents` and whose `agent read`
/// prints `screen`.
fn fake_host(dir: &Path, agents: &[(&str, &str, u64)], screen: &str) -> ScriptedHost {
    let list: Vec<String> = agents
        .iter()
        .map(|(name, status, seq)| {
            format!(
                r#"{{"agent":"claude","agent_status":"{status}","cwd":"/tmp","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":{seq}}}"#
            )
        })
        .collect();
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"agents\":[{}]}}}}' ;;\n  *\"agent read\"*) printf '%s' '{}' ;;\n  *) exit 2 ;;\nesac\n",
        list.join(","),
        screen.replace('\'', "")
    );
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

fn gone_host(dir: &Path) -> ScriptedHost {
    fake_host(dir, &[], "")
}

fn seed(db: &Database, id: &str) {
    seed_for(db, id, None);
}

/// An in-progress HQ task, FR-001, with one session working on it.
fn seed_with_task(db: &Database, id: &str) -> String {
    use hq_db::tasks as t;
    let task = db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                [],
            )?;
            let new = t::NewTask {
                title: "durable missions",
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
    task
}

pub(super) fn task_state(db: &Database, task: &str) -> (String, usize) {
    db.with_conn(|c| {
        let status = hq_db::tasks::get_task(c, task)?.unwrap().status;
        Ok((status, hq_db::tasks::list_comments(c, task)?.len()))
    })
    .unwrap()
}

pub(super) fn seed_for(db: &Database, id: &str, mission: Option<&str>) {
    let id = id.to_string();
    db.with_conn(move |c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: &id,
                harness: "claude-code",
                label: "auth refactor",
                cwd: "/tmp",
                mission_id: mission,
                placement: registry::Placement {
                    host: "local",
                    agent_name: &id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
}

fn store_snapshot(db: &Database, id: &str, snapshot: &str) {
    let (id, snapshot) = (id.to_string(), snapshot.to_string());
    db.with_conn(move |c| registry::set_last_snapshot(c, &id, &snapshot))
        .unwrap();
}

/// What the supervisor told the owner about sessions that ended or finished a turn: the inbox
/// items it wrote, as (kind, title, body), oldest first.
fn notices(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT kind, title, body FROM value_items
              WHERE dedup_key LIKE 'session-exit-%' OR dedup_key LIKE 'session-finished-%'
              ORDER BY created_at, rowid",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .unwrap()
}

fn only_notice(db: &Database) -> (String, String, String) {
    let mut all = notices(db);
    assert_eq!(all.len(), 1, "expected one inbox notice, got {all:?}");
    all.remove(0)
}

/// The notice's text as the owner reads it in the inbox.
fn only_body(db: &Database) -> String {
    only_notice(db).2
}

/// Whether the one notice asks the owner to act, rather than being news.
fn needs_action(db: &Database) -> bool {
    only_notice(db).0 == hq_core::types::ValueKind::ActionNeeded.as_str()
}

/// Summarizer stub. `Ok` text is delivered as the summary, `Err` forces the
/// raw-excerpt fallback. No LLM is reachable from a test.
fn stub_summarizer(outcome: std::result::Result<&'static str, &'static str>) -> Summarizer {
    Arc::new(move |_text: String| -> SummaryFuture {
        Box::pin(async move {
            match outcome {
                Ok(summary) => Ok(summary.to_string()),
                Err(e) => bail!("{e}"),
            }
        })
    })
}

/// The production budget is sized for a real sweep. A loaded test machine
/// can take longer than that to fork the fake host's shell, which reads as
/// an unreachable host and posts nothing, so behaviour tests get room.
pub(super) const TEST_HOST_BUDGET: Duration = Duration::from_secs(60);

async fn sweep(db: &Database, host: &ScriptedHost, s: Option<&Summarizer>) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    supervise(db, s, resolve, Sweep::within(TEST_HOST_BUDGET))
        .await
        .unwrap();
}

fn status_of(db: &Database, id: &str) -> String {
    let id = id.to_string();
    db.with_conn(move |c| registry::get(c, &id))
        .unwrap()
        .unwrap()
        .status
}

#[tokio::test]
async fn dead_session_puts_its_final_output_in_the_inbox() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-dead");
    // Backticks in the output are what a markdown fence would choke on.
    store_snapshot(
        &db,
        "hs-dead",
        "```rust\nfn main() {}\n```\nFINAL ANSWER: 42\n",
    );

    sweep(&db, &gone_host(tmp.path()), None).await;

    assert_eq!(status_of(&db, "hs-dead"), registry::STATUS_EXITED);
    let msg = only_body(&db);
    assert!(msg.contains("hs-dead"));
    assert!(msg.contains("FINAL ANSWER: 42"));
    assert!(msg.contains("harness_session_resume"));
    assert!(msg.contains(OUTPUT_OPEN));
    assert!(msg.contains(OUTPUT_CLOSE));
}

/// The scheduler drops a sweep at its timeout. The exit was claimed by then, so no later sweep
/// would tell it.
#[tokio::test]
async fn an_exit_is_told_even_when_its_sweep_is_cut_off() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-cut");
    store_snapshot(&db, "hs-cut", "raw output");
    let (reached, go_on) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    let slow: Summarizer = {
        let (reached, go_on) = (reached.clone(), go_on.clone());
        Arc::new(move |_| -> SummaryFuture {
            let (reached, go_on) = (reached.clone(), go_on.clone());
            Box::pin(async move {
                reached.notify_one();
                go_on.notified().await;
                Ok("THE SUMMARY".to_string())
            })
        })
    };

    let host = gone_host(tmp.path());
    tokio::select! {
        () = sweep(&db, &host, Some(&slow)) => panic!("the sweep ended before it was cut off"),
        () = reached.notified() => {}
    }
    assert_eq!(status_of(&db, "hs-cut"), registry::STATUS_EXITED);
    assert!(notices(&db).is_empty());
    go_on.notify_one();
    for _ in 0..200 {
        if !notices(&db).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(only_body(&db).contains("THE SUMMARY"));
}

#[tokio::test]
async fn second_sweep_sends_nothing_more() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-once");
    store_snapshot(&db, "hs-once", "done");
    let host = gone_host(tmp.path());

    sweep(&db, &host, None).await;
    sweep(&db, &host, None).await;

    assert_eq!(notices(&db).len(), 1);
}

#[tokio::test]
async fn a_session_that_died_before_any_snapshot_still_notifies() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-nosnap");

    sweep(&db, &gone_host(tmp.path()), None).await;

    let body = only_body(&db);
    assert!(body.contains("hs-nosnap"));
    assert!(body.contains("no output was captured for this session"));
}

#[tokio::test]
async fn ansi_dense_snapshot_is_delivered_clean() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-ansi");
    store_snapshot(&db, "hs-ansi", ANSI_SAMPLE);

    sweep(&db, &gone_host(tmp.path()), None).await;

    let body = only_body(&db);
    assert!(body.contains("FINAL ANSWER: 42"));
    assert!(body.contains("> working"));
    assert!(!body.contains('\x1b'), "escape survived: {body:?}");
    assert!(!body.contains('\r'), "carriage return survived: {body:?}");
    assert!(!body.contains("[0m"));
    assert!(
        !body.contains("osc-window-title"),
        "OSC title survived: {body:?}"
    );
}

#[tokio::test]
async fn alive_session_is_snapshotted_not_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-alive");
    let host = fake_host(tmp.path(), &[("hs-alive", "working", 3)], "PANE-READY");

    sweep(&db, &host, None).await;

    assert_eq!(status_of(&db, "hs-alive"), registry::STATUS_RUNNING);
    assert!(notices(&db).is_empty());
    let snapshot = db
        .with_conn(|c| registry::last_snapshot(c, "hs-alive"))
        .unwrap()
        .unwrap_or_default();
    assert!(snapshot.contains("PANE-READY"));
}

#[tokio::test]
async fn an_unreachable_host_leaves_its_sessions_running() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-away");
    store_snapshot(&db, "hs-away", "last known screen");

    let resolve: HostResolver = Arc::new(|name| bail!("host '{name}' unreachable: no route"));
    supervise(&db, None, resolve, Sweep::within(HOST_SWEEP_BUDGET))
        .await
        .unwrap();

    assert_eq!(status_of(&db, "hs-away"), registry::STATUS_RUNNING);
    assert!(notices(&db).is_empty(), "laptop asleep is not an exit");
}

#[tokio::test]
async fn a_host_that_never_answers_is_cut_off_at_the_host_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-hung");
    let path = tmp.path().join("scripted-host");
    std::fs::write(&path, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hung = ScriptedHost::new(path).with_command_timeout(Duration::from_secs(30));
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(hung.clone()) as Host));

    let started = Instant::now();
    supervise(
        &db,
        None,
        resolve,
        Sweep::within(Duration::from_millis(500)),
    )
    .await
    .unwrap();

    assert!(
        started.elapsed() < Duration::from_secs(8),
        "a hung host held the sweep for {:?}",
        started.elapsed()
    );
    assert_eq!(status_of(&db, "hs-hung"), registry::STATUS_RUNNING);
    assert!(notices(&db).is_empty());
}

fn alert_count(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'session-blocked-%'",
            [],
            |r| r.get::<_, i64>(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn a_blocked_agent_alerts_once_until_its_state_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-blocked");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-blocked", "blocked", 4)],
        "Do you want to proceed?",
    );

    sweep(&db, &blocked, None).await;
    sweep(&db, &blocked, None).await;
    assert_eq!(alert_count(&db), 1, "same block must not re-alert");
    assert_eq!(status_of(&db, "hs-blocked"), registry::STATUS_RUNNING);

    let blocked_again = fake_host(
        tmp.path(),
        &[("hs-blocked", "blocked", 9)],
        "Approve the edit?",
    );
    sweep(&db, &blocked_again, None).await;
    assert_eq!(alert_count(&db), 2, "a new block is a new alert");
}

/// A host whose one agent is blocked at a dialog it read, numbered `seq`.
fn host_with_dialog(dir: &Path, name: &str, seq: u64) -> ScriptedHost {
    let pending = r#"{"kind":"path","question":"Do you want to allow this?","command":"/tmp","options":[{"id":1,"label":"Yes"},{"id":2,"label":"Yes, and remember this path","remember":true},{"id":3,"label":"No (Esc)"}]}"#;
    let agent = format!(
        r#"{{"agent":"copilot","agent_status":"blocked","cwd":"/tmp","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":{seq},"pending_seq":{seq},"pending":{pending}}}"#
    );
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"agents\":[{agent}]}}}}' ;;\n  *\"agent read\"*) printf '%s' 'Do you want to allow this?' ;;\n  *) exit 2 ;;\nesac\n"
    );
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

#[tokio::test]
async fn a_block_at_a_dialog_hq_can_read_ties_the_alert_to_that_dialog() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-path");
    let host = host_with_dialog(tmp.path(), "hs-path", 12);

    sweep(&db, &host, None).await;
    sweep(&db, &host, None).await;
    assert_eq!(alert_count(&db), 1);
    let item_id: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM value_items WHERE dedup_key = 'session-blocked-hs-path-12'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    let dialog = hq_db::dialog_alerts::get(&db, &item_id).unwrap().unwrap();
    assert_eq!(dialog.session_id, "hs-path");
    assert_eq!(dialog.pending_seq, 12);
    assert_eq!(dialog.kind, "path");
    assert_eq!(dialog.options.len(), 3);
    assert_eq!(
        dialog.approve_option,
        Some(1),
        "the button answers once, never remember"
    );
}

#[tokio::test]
async fn a_finished_agent_alerts_once_and_stays_running() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-done");
    let done = fake_host(
        tmp.path(),
        &[("hs-done", "done", 6)],
        "All tests pass. Nothing left to do.",
    );

    sweep(&db, &done, None).await;
    sweep(&db, &done, None).await;

    let body = only_body(&db);
    assert!(body.contains("finished its task"), "{body}");
    assert!(body.contains("All tests pass"), "{body}");
    assert!(!needs_action(&db), "a finished turn is news, not a blocker");
    assert_eq!(status_of(&db, "hs-done"), registry::STATUS_RUNNING);

    let idle = fake_host(tmp.path(), &[("hs-done", "idle", 6)], "");
    sweep(&db, &idle, None).await;
    assert_eq!(notices(&db).len(), 1, "idle is not an alert");
}

#[tokio::test]
async fn an_exit_is_recorded_on_the_task_once_across_sweeps() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-task");
    store_snapshot(&db, "hs-task", "panic: boom");
    let host = gone_host(tmp.path());

    // The second sweep stands in for a daemon restart re-reading the registry.
    sweep(&db, &host, None).await;
    sweep(&db, &host, None).await;

    assert_eq!(
        task_state(&db, &task),
        (hq_db::tasks::STATUS_BLOCKED.into(), 1)
    );
    let body = only_body(&db);
    assert!(body.contains("Task FR-001 is blocked"), "{body}");
    assert!(
        needs_action(&db),
        "stopped work on a task is a blocker, not news"
    );
}

#[tokio::test]
async fn an_exit_without_a_task_is_news_not_a_blocker() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-plain");

    sweep(&db, &gone_host(tmp.path()), None).await;

    assert!(!needs_action(&db));
}

#[tokio::test]
async fn routine_sweeps_of_a_working_task_session_notify_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-busy");
    let working = fake_host(tmp.path(), &[("hs-busy", "working", 2)], "editing files");

    for _ in 0..3 {
        sweep(&db, &working, None).await;
    }

    assert!(notices(&db).is_empty());
    assert_eq!(alert_count(&db), 0);
    assert_eq!(
        task_state(&db, &task),
        (hq_db::tasks::STATUS_IN_PROGRESS.into(), 0)
    );
}

#[tokio::test]
async fn an_unreachable_host_leaves_the_task_untouched() {
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-laptop");

    let resolve: HostResolver = Arc::new(|name| bail!("host '{name}' unreachable: no route"));
    supervise(&db, None, resolve, Sweep::within(HOST_SWEEP_BUDGET))
        .await
        .unwrap();

    assert_eq!(
        task_state(&db, &task),
        (hq_db::tasks::STATUS_IN_PROGRESS.into(), 0)
    );
}

#[tokio::test]
async fn a_finished_turn_puts_the_task_up_for_review_not_complete() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-review");
    let done = fake_host(tmp.path(), &[("hs-review", "done", 3)], "All tests pass.");

    sweep(&db, &done, None).await;
    sweep(&db, &done, None).await;

    assert_eq!(
        task_state(&db, &task),
        (hq_db::tasks::STATUS_READY_FOR_REVIEW.into(), 1)
    );
    assert!(only_body(&db).contains("Task FR-001 is ready for review"));
    assert!(!needs_action(&db), "a finished turn is a digest update");
}

#[tokio::test]
async fn a_finished_turn_leaves_a_record_on_the_task_that_never_quotes_the_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-rec");
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE tasks SET description = 'Review it.\n\nAcceptance criteria:\nWrite critique.md' WHERE id = ?1",
            [&task],
        )?)
    })
    .unwrap();
    let done = fake_host(
        tmp.path(),
        &[("hs-rec", "done", 3)],
        "SCREEN-ONLY-SECRET all tests pass",
    );

    sweep(&db, &done, None).await;
    sweep(&db, &done, None).await;

    let cp = db
        .with_conn(|c| hq_db::tasks::latest_checkpoint(c, &task))
        .unwrap()
        .expect("a finished turn leaves a checkpoint");
    assert_eq!(cp.actor, "hq-finish-record");
    // The test host cannot look at files, and the record says so rather than guessing.
    assert!(cp.summary.contains("critique.md"), "{}", cp.summary);
    assert!(cp.summary.contains("could not look"), "{}", cp.summary);
    assert!(!cp.summary.contains("SCREEN-ONLY-SECRET"));
    let n: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM task_checkpoints", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 1, "a second sweep of the same turn adds nothing");
}

#[tokio::test]
async fn an_agent_at_an_auth_error_screen_blocks_the_task_instead_of_finishing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-auth");
    // The host reads a quiet pane as `done`; the screen says the login failed.
    let done = fake_host(
        tmp.path(),
        &[("hs-auth", "done", 3)],
        "apiKeyHelper failed: exit status 1\nAPI Error: 401 authentication_error",
    );

    sweep(&db, &done, None).await;
    sweep(&db, &done, None).await;

    assert_eq!(
        task_state(&db, &task).0,
        hq_db::tasks::STATUS_BLOCKED,
        "never ready for review"
    );
    let reason: String = db
        .with_conn(|c| {
            Ok(hq_db::tasks::get_task(c, &task)?
                .unwrap()
                .blocked_reason
                .unwrap_or_default())
        })
        .unwrap();
    assert!(reason.contains("authentication_error"), "{reason}");
    let items: Vec<String> = db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT kind FROM value_items WHERE dedup_key LIKE 'session-error-screen-%'",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .unwrap();
    assert_eq!(
        items,
        [hq_core::types::ValueKind::ActionNeeded.as_str()],
        "the owner is told once, as something to act on, however many sweeps"
    );
    assert!(notices(&db).is_empty(), "no \"finished its task\" notice");
}

#[tokio::test]
async fn a_task_session_blocked_on_a_dialog_raises_one_action_item() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-ask");
    let blocked = fake_host(tmp.path(), &[("hs-ask", "blocked", 7)], "Approve the edit?");

    sweep(&db, &blocked, None).await;
    sweep(&db, &blocked, None).await;

    assert_eq!(alert_count(&db), 1);
    let body: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body FROM value_items WHERE dedup_key LIKE 'session-blocked-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(body.contains("Task FR-001 is in progress"), "{body}");
    assert_eq!(
        task_state(&db, &task),
        (hq_db::tasks::STATUS_IN_PROGRESS.into(), 1)
    );
}

fn watch_from_chat(db: &Database, id: &str) {
    db.with_conn(|c| registry::set_owner(c, id, Some("th-web")))
        .unwrap();
}

fn row_of(db: &Database, id: &str) -> registry::HarnessSessionRow {
    db.with_conn(|c| registry::get(c, id)).unwrap().unwrap()
}

fn value_item_count(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| {
            r.get::<_, i64>(0)
        })?)
    })
    .unwrap()
}

#[tokio::test]
async fn a_watched_session_wakes_its_chat_instead_of_the_relay() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-web");
    watch_from_chat(&db, "hs-web");

    let done = fake_host(tmp.path(), &[("hs-web", "done", 4)], "All tests pass.");
    sweep(&db, &done, None).await;
    let row = row_of(&db, "hs-web");
    assert_eq!(row.pm_wake.as_deref(), Some(WAKE_FINISHED));
    assert_eq!(row.last_agent_status.as_deref(), Some("done"));
    assert!(
        notices(&db).is_empty(),
        "web chat only: nothing for Telegram"
    );
    assert_eq!(
        task_state(&db, &task).0,
        hq_db::tasks::STATUS_READY_FOR_REVIEW
    );

    let blocked = fake_host(tmp.path(), &[("hs-web", "blocked", 5)], "Approve the edit?");
    sweep(&db, &blocked, None).await;
    assert_eq!(row_of(&db, "hs-web").pm_wake.as_deref(), Some(WAKE_BLOCKED));
    assert_eq!(
        value_item_count(&db),
        1,
        "one web-inbox badge for the block"
    );

    sweep(&db, &gone_host(tmp.path()), None).await;
    let row = row_of(&db, "hs-web");
    assert_eq!(row.status, registry::STATUS_EXITED);
    assert_eq!(row.pm_wake.as_deref(), Some(WAKE_EXITED));
    assert!(notices(&db).is_empty());
    assert_eq!(
        value_item_count(&db),
        1,
        "the exit adds nothing for the relay"
    );
}

#[tokio::test]
async fn a_working_watched_session_only_updates_its_seen_status() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-quiet");
    watch_from_chat(&db, "hs-quiet");
    let working = fake_host(tmp.path(), &[("hs-quiet", "working", 1)], "editing");

    sweep(&db, &working, None).await;

    let row = row_of(&db, "hs-quiet");
    assert_eq!(row.last_agent_status.as_deref(), Some("working"));
    assert!(row.pm_wake.is_none());
}

#[tokio::test]
async fn summary_replaces_the_raw_excerpt() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-sum");
    store_snapshot(&db, "hs-sum", "RAW PANE TEXT\nFINAL ANSWER: 42");

    let summarizer = stub_summarizer(Ok("Done: refactored auth, no open items."));
    sweep(&db, &gone_host(tmp.path()), Some(&summarizer)).await;

    let body = only_body(&db);
    assert!(body.contains("Done: refactored auth, no open items."));
    assert!(!body.contains("RAW PANE TEXT"));
    assert!(!body.contains(OUTPUT_OPEN));
    assert!(body.contains("harness_session_resume"));
}

#[tokio::test]
async fn summarizer_failure_falls_back_to_the_raw_excerpt() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-fail");
    store_snapshot(&db, "hs-fail", "RAW PANE TEXT\nFINAL ANSWER: 42");

    let summarizer = stub_summarizer(Err("provider unreachable"));
    sweep(&db, &gone_host(tmp.path()), Some(&summarizer)).await;

    let body = only_body(&db);
    assert!(body.contains("RAW PANE TEXT"));
    assert!(body.contains("FINAL ANSWER: 42"));
    assert!(body.contains(OUTPUT_OPEN));
}

#[test]
fn disabled_summary_config_means_no_summarizer() {
    let off = HqConfig {
        relay: hq_core::config::RelayConfig {
            summarize_session_exits: false,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(summarizer_for(&off).is_none());
    assert!(
        summarizer_for(&HqConfig::default()).is_none(),
        "no model by default"
    );
}

#[tokio::test]
async fn an_exit_lands_in_the_inbox_with_its_outcome_and_output() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-inbox");
    store_snapshot(&db, "hs-inbox", "RAW PANE TEXT\nFINAL ANSWER: 42");

    sweep(&db, &gone_host(tmp.path()), None).await;

    let items =
        hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
    let exit = items
        .iter()
        .find(|i| i.source_task == "session-supervisor")
        .expect("an exit item");
    assert!(exit.body.contains("FINAL ANSWER: 42"), "{}", exit.body);
    assert!(exit.body.contains("harness_session_resume"));
}

#[test]
fn tail_excerpt_keeps_the_end_char_safely() {
    let short = "all of it";
    assert_eq!(tail_excerpt(short, 100), short);

    let long: String = (0..200)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let cut = tail_excerpt(&long, 50);
    assert_eq!(cut.chars().count(), 51); // 50 + ellipsis
    assert!(cut.ends_with(&long[long.len() - 10..]));
}

#[test]
fn tail_excerpt_caps_bytes_on_multibyte_text() {
    // Four bytes per rocket: a byte cap that lands mid-character must walk
    // forward, never split, and never exceed the cap.
    let emoji = "🚀".repeat(200);
    let cut = tail_excerpt(&emoji, 50);
    let kept = cut.strip_prefix('…').unwrap();
    assert_eq!(kept.len(), 48);
    assert_eq!(kept.chars().count(), 12);
    assert!(emoji.ends_with(kept));

    let mixed = format!("{}{}", "é".repeat(100), "tail");
    let cut = tail_excerpt(&mixed, 25);
    let kept = cut.strip_prefix('…').unwrap();
    assert!(kept.len() <= 25);
    assert!(kept.ends_with("tail"));
}

#[test]
fn clean_pty_text_flattens_carriage_returns() {
    let cleaned = clean_pty_text("first\rsecond\r\nthird\r");
    assert_eq!(cleaned, "first\nsecond\nthird");
}

#[test]
fn last_lines_keeps_the_tail() {
    let text = (0..10)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(last_lines(&text, 3), "7\n8\n9");
    assert_eq!(last_lines(&text, 50), text);
}

const SURVEY_SCREEN: &str = "6\n\n● How is Claude doing this session? (optional)\n  1: Bad  2: Fine  3: Good  0: Dismiss\n  Update installed · Restart to update";

/// Like `fake_host`, but `agent send-keys` appends its arguments to a log file. The screen
/// gains a `tick N` line per key received, as a pane that reacted to the key would.
fn keylogging_host(dir: &Path, name: &str, status: &str, screen: &str) -> (ScriptedHost, PathBuf) {
    keylogging_host_with(dir, name, status, screen, true)
}

fn keylogging_host_with(
    dir: &Path,
    name: &str,
    status: &str,
    screen: &str,
    reacts: bool,
) -> (ScriptedHost, PathBuf) {
    let log = dir.join("keys.log");
    let tick = u8::from(reacts);
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"agent list\"*) n=$(wc -l < '{log}' 2>/dev/null || echo 0); printf '{{\"id\":\"x\",\"result\":{{\"agents\":[{{\"agent\":\"claude\",\"agent_status\":\"{status}\",\"cwd\":\"/tmp\",\"name\":\"{name}\",\"pane_id\":\"w1:p1\",\"workspace_id\":\"w1\",\"state_change_seq\":%d}}]}}}}' \"$((3 + n))\" ;;\n  *\"agent read\"*) n=$(wc -l < '{log}' 2>/dev/null || echo 0); if [ {tick} = 1 ]; then printf '%s\\ntick %s' '{screen}' \"$n\"; else printf '%s' '{screen}'; fi ;;\n  *\"send-keys\"*) echo \"$*\" >> '{log}'; printf '%s' '{{\"id\":\"x\",\"result\":{{}}}}' ;;\n  *) exit 2 ;;\nesac\n",
        screen = screen.replace('\'', ""),
        log = log.display()
    );
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    (ScriptedHost::new(path), log)
}

fn drive_on(db: &Database, id: &str) {
    let id = id.to_string();
    db.with_conn(move |c| {
        registry::set_owner(c, &id, Some("th-1"))?;
        registry::set_drive(c, &id, true)?;
        Ok(())
    })
    .unwrap();
}

fn keys_logged(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn a_driven_session_has_the_survey_dismissed_without_spending_allowances() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-s");
    drive_on(&db, "hs-s");
    let (host, log) = keylogging_host(tmp.path(), "hs-s", "done", SURVEY_SCREEN);

    sweep(&db, &host, None).await;
    sweep(&db, &host, None).await;

    let keys = keys_logged(&log);
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys.iter().all(|k| k.ends_with("hs-s 0")), "{keys:?}");
    let row = db.with_conn(|c| registry::get(c, "hs-s")).unwrap().unwrap();
    assert_eq!((row.dismissals, row.nudges_sent, row.keys_sent), (2, 0, 0));
    let survey_comments = db
        .with_conn(|c| hq_db::tasks::list_comments(c, &task))
        .unwrap()
        .iter()
        .filter(|c| c.body.contains("feedback survey"))
        .count();
    assert_eq!(survey_comments, 1, "one comment per session");
    assert_eq!(alert_count(&db), 0);
}

#[tokio::test]
async fn an_observe_only_session_is_never_typed_into() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-o");
    let (host, log) = keylogging_host(tmp.path(), "hs-o", "done", SURVEY_SCREEN);
    sweep(&db, &host, None).await;
    assert!(keys_logged(&log).is_empty());
}

#[tokio::test]
async fn a_trust_dialog_is_reported_not_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-t");
    drive_on(&db, "hs-t");
    let screen = format!(
        "Do you trust the files in this folder?\n 1. Yes, proceed\n 2. No, exit\n{SURVEY_SCREEN}"
    );
    let (host, log) = keylogging_host(tmp.path(), "hs-t", "blocked", &screen);
    sweep(&db, &host, None).await;
    assert!(keys_logged(&log).is_empty());
    assert_eq!(alert_count(&db), 1);
}

#[tokio::test]
async fn dismissals_stop_at_the_cap_and_notify_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-c");
    drive_on(&db, "hs-c");
    let (host, log) = keylogging_host(tmp.path(), "hs-c", "done", SURVEY_SCREEN);
    for _ in 0..registry::DISMISSAL_CAP + 3 {
        sweep(&db, &host, None).await;
    }
    assert_eq!(keys_logged(&log).len() as i64, registry::DISMISSAL_CAP);
    let notices: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE dedup_key = 'session-dismiss-cap-hs-c'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(notices, 1, "one cap notice");
}

#[tokio::test]
async fn a_finished_alert_and_wake_survive_a_state_change_after_the_keypress() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-f");
    drive_on(&db, "hs-f");
    let (host, log) = keylogging_host(tmp.path(), "hs-f", "done", SURVEY_SCREEN);
    let wake = |db: &Database| {
        db.with_conn(|c| registry::get(c, "hs-f"))
            .unwrap()
            .unwrap()
            .pm_wake
    };

    sweep(&db, &host, None).await;
    assert_eq!(keys_logged(&log).len(), 1);
    assert_eq!(
        wake(&db).as_deref(),
        Some(WAKE_FINISHED),
        "wake despite dismissal"
    );

    // The host bumped state_change_seq after the key; the next finished turn must wake again.
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET pm_wake = NULL WHERE id = 'hs-f'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    sweep(&db, &host, None).await;
    assert_eq!(
        wake(&db).as_deref(),
        Some(WAKE_FINISHED),
        "new seq, new wake"
    );
}

#[tokio::test]
async fn survey_text_on_a_working_agent_gets_no_key() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-w");
    drive_on(&db, "hs-w");
    let (host, log) = keylogging_host(tmp.path(), "hs-w", "working", SURVEY_SCREEN);
    sweep(&db, &host, None).await;
    assert!(keys_logged(&log).is_empty());
}

#[tokio::test]
async fn a_survey_beside_a_drafted_input_box_gets_no_key() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-x");
    drive_on(&db, "hs-x");
    let screen = format!("{SURVEY_SCREEN}\n│ > fix the login bug │");
    let (host, log) = keylogging_host(tmp.path(), "hs-x", "done", &screen);
    sweep(&db, &host, None).await;
    assert!(keys_logged(&log).is_empty());
}

#[tokio::test]
async fn a_survey_that_does_not_close_is_dismissed_once_then_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-u");
    drive_on(&db, "hs-u");
    let (host, log) = keylogging_host_with(tmp.path(), "hs-u", "done", SURVEY_SCREEN, false);
    for _ in 0..4 {
        sweep(&db, &host, None).await;
    }
    assert_eq!(
        keys_logged(&log).len(),
        1,
        "an unchanged tail means the key did nothing"
    );
    let notices: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE dedup_key = 'session-dismiss-cap-hs-u'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(notices, 1);
}

#[tokio::test]
async fn the_observed_draft_pane_gets_no_key() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-g");
    drive_on(&db, "hs-g");
    let screen = format!("{SURVEY_SCREEN}\n\n\n❯ 00000");
    let (host, log) = keylogging_host(tmp.path(), "hs-g", "done", &screen);
    sweep(&db, &host, None).await;
    assert!(keys_logged(&log).is_empty());
}

/// A host whose one agent's process has ended with code 0: the pane is still
/// listed, with `status: exited`, and its screen can be read. Every call is logged.
fn exited_host(dir: &Path, name: &str, screen: &str) -> ScriptedHost {
    exited_host_with_code(dir, name, screen, Some(0))
}

/// `exited_host` with the exit code the host reports; `None` is a host that
/// reports none.
fn exited_host_with_code(dir: &Path, name: &str, screen: &str, code: Option<u32>) -> ScriptedHost {
    let code = code
        .map(|c| format!(r#","exit_code":{c}"#))
        .unwrap_or_default();
    let agent = format!(
        r#"{{"agent":"hermes","agent_status":"unknown","status":"exited","cwd":"/tmp","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":3{code}}}"#
    );
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls.log\"\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"agents\":[{agent}]}}}}' ;;\n  *\"agent read\"*) printf '%s' '{}' ;;\n  *\"workspace close\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"type\":\"ok\"}}}}' ;;\n  *) exit 2 ;;\nesac\n",
        screen.replace('\'', "")
    );
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

#[tokio::test]
async fn a_stack_run_whose_process_ended_is_read_closed_and_put_into_review() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-run");
    db.with_conn(|c| {
        registry::set_origin(c, "hs-run", registry::ORIGIN_STACK)?;
        hq_db::tasks::open_for_session(c, "tk-1", "hs-run", "hs-run", "hermes", "local", "/tmp")
            .map(|_| ())
    })
    .unwrap();
    let host = exited_host(tmp.path(), "hs-run", "REPORT\nThree suppliers found.\n");

    sweep(&db, &host, None).await;

    assert_eq!(status_of(&db, "hs-run"), registry::STATUS_EXITED);
    let (status, _) = task_state(&db, &task);
    assert_eq!(
        status,
        hq_db::tasks::STATUS_READY_FOR_REVIEW,
        "a run with output is a finished turn"
    );
    let snap = db
        .with_conn(|c| registry::last_snapshot(c, "hs-run"))
        .unwrap()
        .unwrap();
    assert!(
        snap.contains("Three suppliers found"),
        "the final screen is kept: {snap}"
    );
    let calls = std::fs::read_to_string(tmp.path().join("calls.log")).unwrap();
    assert!(
        calls.contains("workspace close w1"),
        "the dead pane is closed: {calls}"
    );
    assert!(only_body(&db).contains("Three suppliers found"));
}

#[tokio::test]
async fn a_stack_run_that_exited_non_zero_blocks_its_task_whatever_is_on_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-crash");
    db.with_conn(|c| {
        registry::set_origin(c, "hs-crash", registry::ORIGIN_STACK)?;
        // An earlier sweep stored a snapshot while the run was alive.
        registry::set_last_snapshot(c, "hs-crash", "Starting up...\nFetching sources\n")
    })
    .unwrap();
    let host = exited_host_with_code(
        tmp.path(),
        "hs-crash",
        "Traceback (most recent call last)\n",
        Some(1),
    );

    sweep(&db, &host, None).await;

    assert_eq!(status_of(&db, "hs-crash"), registry::STATUS_EXITED);
    let (status, _) = task_state(&db, &task);
    assert_eq!(
        status,
        hq_db::tasks::STATUS_BLOCKED,
        "a non-zero exit is a crash, however much it printed before"
    );
    let notes: Vec<String> = db
        .with_conn(|c| {
            Ok(hq_db::tasks::list_comments(c, &task)?
                .into_iter()
                .map(|c| c.body)
                .collect())
        })
        .unwrap();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("without finishing") && n.contains("never resumed")),
        "{notes:?}"
    );
}

#[tokio::test]
async fn a_stack_run_on_a_host_that_reports_no_exit_code_is_judged_by_its_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-empty");
    db.with_conn(|c| registry::set_origin(c, "hs-empty", registry::ORIGIN_STACK))
        .unwrap();
    let host = exited_host_with_code(tmp.path(), "hs-empty", "   \n", None);

    sweep(&db, &host, None).await;

    assert_eq!(status_of(&db, "hs-empty"), registry::STATUS_EXITED);
    let (status, _) = task_state(&db, &task);
    assert_eq!(
        status,
        hq_db::tasks::STATUS_BLOCKED,
        "no code and no output means the run crashed"
    );
}

fn host_items(db: &Database) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT kind, title, state FROM value_items WHERE dedup_key LIKE 'host-%' ORDER BY created_at, rowid",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .unwrap()
}

fn poll(host: &str, answer: std::result::Result<(), &str>) -> hq_tools::harness_session::HostPoll {
    let mut polled = hq_tools::harness_session::HostPoll::new();
    polled.insert(
        host.into(),
        answer.map(|_| Vec::new()).map_err(String::from),
    );
    polled
}

#[test]
fn a_silent_host_alerts_once_after_the_wait_and_says_when_it_is_back() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-a");
    seed(&db, "hs-b");
    let rows = vec![row_of(&db, "hs-a"), row_of(&db, "hs-b")];
    let after = Some(Duration::from_secs(300));
    let silent = poll(
        "local",
        Err("ssh: connect to host laptop: Operation timed out\nmore"),
    );

    hosts::watch_hosts(&db, &silent, &rows, after, 10_000);
    hosts::watch_hosts(&db, &silent, &rows, after, 10_240);
    assert!(
        host_items(&db).is_empty(),
        "four minutes is not yet an outage worth a word"
    );

    hosts::watch_hosts(&db, &silent, &rows, after, 10_300);
    hosts::watch_hosts(&db, &silent, &rows, after, 10_360);
    let items = host_items(&db);
    assert_eq!(items.len(), 1, "one alert per outage: {items:?}");
    assert_eq!(items[0].0, "action_needed");
    let body: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body FROM value_items WHERE dedup_key LIKE 'host-unreachable-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(
        body.contains("5 minutes") && body.contains("2 sessions"),
        "{body}"
    );
    assert!(body.contains("hs-a") && body.contains("hs-b"), "{body}");
    assert!(
        body.contains("Operation timed out") && !body.contains("more"),
        "{body}"
    );

    hosts::watch_hosts(&db, &poll("local", Ok(())), &rows, after, 10_900);
    let items = host_items(&db);
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(
        items[0].2, "expired",
        "the alert leaves the inbox: {items:?}"
    );
    assert_eq!(items[1].0, "fyi");
    assert!(items[1].1.contains("answering again"), "{items:?}");

    hosts::watch_hosts(&db, &poll("local", Ok(())), &rows, after, 11_000);
    assert_eq!(host_items(&db).len(), 2, "back is said once");
}

#[test]
fn a_short_silence_or_an_alert_turned_off_says_nothing() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-a");
    let rows = vec![row_of(&db, "hs-a")];
    let silent = poll("local", Err("timed out"));
    let after = Some(Duration::from_secs(300));

    hosts::watch_hosts(&db, &silent, &rows, after, 1_000);
    hosts::watch_hosts(&db, &poll("local", Ok(())), &rows, after, 1_120);
    assert!(host_items(&db).is_empty(), "a blip is not news");
    assert!(hq_db::host_outages::list(&db).unwrap().is_empty());
    // The helper notes the gap, so one found missing after it is known to be lost with the computer.
    let kinds: Vec<String> = db
        .with_conn(|c| registry::list_events(c, "hs-a", 50))
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(kinds.contains(&"host_gap".to_string()), "{kinds:?}");

    hosts::watch_hosts(&db, &silent, &rows, None, 2_000);
    hosts::watch_hosts(&db, &silent, &rows, None, 9_000);
    assert!(host_items(&db).is_empty(), "the alert is off");
    assert_eq!(
        hq_db::host_outages::list(&db).unwrap().len(),
        1,
        "still tracked"
    );
}

#[test]
fn an_outage_whose_sessions_all_stopped_ends_quietly() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-a");
    let rows = vec![row_of(&db, "hs-a")];
    let after = Some(Duration::from_secs(60));
    let silent = poll("local", Err("timed out"));
    hosts::watch_hosts(&db, &silent, &rows, after, 1_000);
    hosts::watch_hosts(&db, &silent, &rows, after, 1_100);
    assert_eq!(host_items(&db).len(), 1);

    hosts::watch_hosts(&db, &Default::default(), &[], after, 1_200);
    let items = host_items(&db);
    assert_eq!(
        items.len(),
        1,
        "no back notice for a host nobody polls: {items:?}"
    );
    assert_eq!(items[0].2, "expired");
    assert!(hq_db::host_outages::list(&db).unwrap().is_empty());
}

#[tokio::test]
async fn a_sweep_records_a_silent_host_as_an_outage() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-away");
    let resolve: HostResolver = Arc::new(|name| bail!("host '{name}' unreachable: no route"));
    let sweep = Sweep {
        host_budget: HOST_SWEEP_BUDGET,
        unreachable_after: Some(Duration::ZERO),
        driver_grace: Duration::ZERO,
        stall_after: None,
        config: None,
        fleet: FleetQuiet::off(),
        link: network::Link::real(),
    };
    supervise(&db, None, resolve, sweep).await.unwrap();

    let open = hq_db::host_outages::list(&db).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].host, "local");
    assert!(
        open[0].alert_item_id.is_some(),
        "a zero wait alerts at once"
    );
    assert_eq!(status_of(&db, "hs-away"), registry::STATUS_RUNNING);
}

/// A host whose finished agent's folder is at `sha`.
fn host_at_commit(dir: &Path, name: &str, seq: u64, sha: &str) -> ScriptedHost {
    let list = format!(
        r#"{{"agent":"claude","agent_status":"done","cwd":"/tmp","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":{seq}}}"#
    );
    let head =
        format!(r#"{{"head":{{"sha":"{sha}","subject":"add the parser","branch":"feature"}}}}"#);
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"result\":{{\"agents\":[{list}]}}}}' ;;\n  *\"agent read\"*) printf '%s' 'done' ;;\n  *\"agent head\"*) printf '%s' '{head}' ;;\n  *) exit 2 ;;\nesac\n"
    );
    let path = dir.join(format!("host-{seq}"));
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

#[tokio::test]
async fn a_finished_turn_names_the_commit_it_made_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-w");
    db.with_conn(|c| {
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: "hs-w",
                folder: "/tmp",
                worktree: None,
                repo: None,
                branch: None,
                detached: None,
                owns: &[],
                head: Some("aaa111"),
            },
        )
    })
    .unwrap();

    sweep(&db, &host_at_commit(tmp.path(), "hs-w", 3, "bbb222"), None).await;
    let body = only_body(&db);
    assert!(
        body.contains("It committed bbb222 \"add the parser\" on branch feature."),
        "{body}"
    );
    let events = db
        .with_conn(|c| registry::list_events(c, "hs-w", 10))
        .unwrap();
    assert_eq!(events.iter().filter(|e| e.kind == "commit").count(), 1);

    // The next finished turn with nothing new committed says nothing about a commit.
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM value_items WHERE dedup_key LIKE 'session-finished-%'",
            [],
        )?)
    })
    .unwrap();
    sweep(&db, &host_at_commit(tmp.path(), "hs-w", 4, "bbb222"), None).await;
    let body = only_body(&db);
    assert!(!body.contains("committed"), "{body}");
}

/// A host whose agent waits at a command dialog for `command`; it logs every call, and an
/// answer makes the dialog go.
fn host_at_command(dir: &Path, name: &str, seq: u64, command: &str) -> ScriptedHost {
    let pending = format!(
        r#"{{"kind":"command","question":"Do you want to run this command?","command":"{command}","options":[{{"id":1,"label":"Yes"}},{{"id":2,"label":"Yes, and do not ask again for {command}","remember":true}},{{"id":3,"label":"No, and tell me what to do differently","typed":true}}]}}"#
    );
    let agent = format!(
        r#"{{"agent":"codex","agent_status":"blocked","cwd":"/tmp","name":"{name}","pane_id":"w1:p1","workspace_id":"w1","state_change_seq":{seq},"pending_seq":{seq},"pending":{pending}}}"#
    );
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls.log\"\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"result\":{{\"agents\":[{agent}]}}}}' ;;\n  *\"agent read\"*) printf '%s' 'Do you want to run this command?' ;;\n  *\"agent pending\"*) printf '%s' '{{\"result\":{{\"pending_seq\":{seq},\"rule\":\"codex-command\",\"pending\":{pending}}}}}' ;;\n  *\"agent answer\"*) printf '%s' '{{\"result\":{{\"registered\":true}}}}' ;;\n  *) exit 2 ;;\nesac\n"
    );
    let path = dir.join(format!("host-{seq}"));
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

fn with_builder(db: &Database, id: &str) {
    let builder = hq_core::command_policy::resolve("builder", &Default::default())
        .unwrap()
        .unwrap();
    db.with_conn(|c| hq_db::session_policies::record(c, id, &builder))
        .unwrap();
}

/// Waits for the background answer to record its decision.
async fn policy_outcome(db: &Database, id: &str) -> serde_json::Value {
    for _ in 0..100 {
        let events = db.with_conn(|c| registry::list_events(c, id, 10)).unwrap();
        if let Some(e) = events.iter().find(|e| e.kind == "policy_decision") {
            return serde_json::from_str(e.detail.as_deref().unwrap()).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the policy never decided");
}

fn answers(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("calls.log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("agent answer"))
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn a_command_the_policy_allows_is_answered_once_and_raises_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-ok");
    with_builder(&db, "hs-ok");
    let host = host_at_command(tmp.path(), "hs-ok", 5, "cargo test");

    sweep(&db, &host, None).await;
    let outcome = policy_outcome(&db, "hs-ok").await;
    assert_eq!(outcome["decision"], "allow");
    assert_eq!(outcome["outcome"], "allowed");
    let answered = answers(tmp.path());
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert!(
        answered[0].contains("--option 1"),
        "the one-time yes, never remember: {answered:?}"
    );
    assert_eq!(alert_count(&db), 0, "nothing for the owner");
}

#[tokio::test]
async fn a_command_the_policy_denies_is_declined_without_asking_anyone() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-push");
    with_builder(&db, "hs-push");
    let host = host_at_command(tmp.path(), "hs-push", 6, "git push origin main");

    sweep(&db, &host, None).await;
    let outcome = policy_outcome(&db, "hs-push").await;
    assert_eq!(outcome["decision"], "deny");
    assert_eq!(outcome["rule"], "git push");
    assert!(answers(tmp.path())[0].contains("--decline"));
    assert_eq!(alert_count(&db), 0);
}

#[tokio::test]
async fn a_command_the_policy_does_not_name_reaches_the_owner_with_the_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-curl");
    with_builder(&db, "hs-curl");
    let host = host_at_command(tmp.path(), "hs-curl", 7, "curl https://example.com");

    sweep(&db, &host, None).await;
    assert!(answers(tmp.path()).is_empty(), "nothing is pressed");
    assert_eq!(alert_count(&db), 1);
    let body: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body FROM value_items WHERE dedup_key = 'session-blocked-hs-curl-7'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(
        body.contains("'builder' command policy left this to you")
            && body.contains("does not name curl"),
        "{body}"
    );
    let outcome = policy_outcome(&db, "hs-curl").await;
    assert_eq!(outcome["outcome"], "escalated");
}

#[tokio::test]
async fn without_a_policy_every_dialog_still_goes_to_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-old");
    let host = host_at_command(tmp.path(), "hs-old", 8, "cargo test");
    sweep(&db, &host, None).await;
    assert!(answers(tmp.path()).is_empty());
    assert_eq!(alert_count(&db), 1);
}

fn event_kinds(db: &Database, id: &str) -> Vec<(String, Option<String>)> {
    db.with_conn(|c| registry::list_events(c, id, 20))
        .unwrap()
        .into_iter()
        .filter(|e| e.actor == "supervisor")
        .map(|e| (e.kind, e.detail))
        .collect()
}

#[tokio::test]
async fn a_session_s_life_is_written_as_events_for_the_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-life");

    sweep(&db, &host_with_dialog(tmp.path(), "hs-life", 4), None).await;
    let dir2 = tempfile::tempdir().unwrap();
    let working = fake_host(dir2.path(), &[("hs-life", "working", 5)], "compiling");
    sweep(&db, &working, None).await;
    let dir3 = tempfile::tempdir().unwrap();
    let done = fake_host(dir3.path(), &[("hs-life", "done", 6)], "All done.");
    sweep(&db, &done, None).await;
    let dir4 = tempfile::tempdir().unwrap();
    sweep(&db, &gone_host(dir4.path()), None).await;

    let events = event_kinds(&db, "hs-life");
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, ["blocked", "unblocked", "finished", "exited"]);
    let blocked: serde_json::Value = serde_json::from_str(events[0].1.as_deref().unwrap()).unwrap();
    assert_eq!(blocked["seq"], 4);
    assert_eq!(blocked["dialog"]["kind"], "path");
    assert_eq!(blocked["dialog"]["options"][1]["remember"], true);
    let unblocked: serde_json::Value =
        serde_json::from_str(events[1].1.as_deref().unwrap()).unwrap();
    assert!(unblocked["blocked_ms"].as_i64().is_some(), "{unblocked}");
    assert_eq!(unblocked["status"], "working");
}

#[test]
fn a_silent_host_is_an_event_on_each_of_its_sessions() {
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-a");
    seed(&db, "hs-b");
    let rows = vec![row_of(&db, "hs-a"), row_of(&db, "hs-b")];
    let silent = poll("local", Err("timed out"));
    hosts::watch_hosts(&db, &silent, &rows, Some(Duration::ZERO), 100);
    hosts::watch_hosts(
        &db,
        &poll("local", Ok(())),
        &rows,
        Some(Duration::ZERO),
        400,
    );
    for id in ["hs-a", "hs-b"] {
        let kinds: Vec<String> = event_kinds(&db, id).into_iter().map(|(k, _)| k).collect();
        assert_eq!(kinds, ["host_unreachable", "host_back"], "{id}");
    }
}

#[tokio::test]
async fn a_finished_turn_posts_what_the_policy_decided_on_the_task() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_with_task(&db, "hs-pol");
    for outcome in ["allowed", "allowed", "denied"] {
        let detail =
            serde_json::json!({ "policy": "builder", "outcome": outcome, "rule": "git push" });
        db.with_conn(|c| {
            registry::record_event(
                c,
                "hs-pol",
                "policy_decision",
                "supervisor",
                Some(&detail.to_string()),
            )
        })
        .unwrap();
    }
    let done = fake_host(tmp.path(), &[("hs-pol", "done", 3)], "Done.");
    sweep(&db, &done, None).await;
    let comments = db
        .with_conn(|c| hq_db::tasks::list_comments(c, &task))
        .unwrap();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains("Command policy 'builder'")
                && c.body.contains("2 allowed, 1 declined")),
        "{:?}",
        comments.iter().map(|c| &c.body).collect::<Vec<_>>()
    );
}

#[test]
fn a_session_alert_opens_the_helper_page() {
    assert_eq!(alerts::session_page("hs-1"), "/helpers/hs-1");
}

const GRACE: Duration = Duration::from_secs(300);

/// A sweep that gives a driving chat `GRACE` to clear a prompt before the owner hears of it.
async fn sweep_with_grace(db: &Database, host: &ScriptedHost) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let sweep = Sweep {
        host_budget: TEST_HOST_BUDGET,
        unreachable_after: None,
        driver_grace: GRACE,
        stall_after: None,
        config: None,
        fleet: FleetQuiet::off(),
        link: network::Link::real(),
    };
    supervise(db, None, resolve, sweep).await.unwrap();
}

/// Moves every recorded block of `id` ten minutes into the past, as if the grace had run out.
fn age_block(db: &Database, id: &str) {
    let id = id.to_string();
    db.with_conn(move |c| {
        c.execute(
            "UPDATE harness_session_events SET created_at = datetime('now', '-10 minutes') \
             WHERE session_id = ?1 AND kind IN ('blocked', 'question')",
            [&id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn waiting_alerts(db: &Database) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'session-blocked-%' \
             AND state IN ('pending', 'routed', 'delivered')",
            [],
            |r| r.get::<_, i64>(0),
        )?)
    })
    .unwrap()
}

#[tokio::test]
async fn a_prompt_in_a_driven_session_goes_to_its_chat_and_not_to_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-driven");
    drive_on(&db, "hs-driven");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-driven", "blocked", 3)],
        "Approve the edit?",
    );

    sweep_with_grace(&db, &blocked).await;
    sweep_with_grace(&db, &blocked).await;

    assert_eq!(
        row_of(&db, "hs-driven").pm_wake.as_deref(),
        Some(WAKE_BLOCKED)
    );
    assert_eq!(
        value_item_count(&db),
        0,
        "HQ drives it: the owner is not asked"
    );
}

#[tokio::test]
async fn a_prompt_the_driver_left_standing_reaches_the_owner_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-stuck");
    drive_on(&db, "hs-stuck");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-stuck", "blocked", 3)],
        "Approve the edit?",
    );

    sweep_with_grace(&db, &blocked).await;
    age_block(&db, "hs-stuck");
    sweep_with_grace(&db, &blocked).await;
    assert_eq!(
        alert_count(&db),
        1,
        "still blocked after the grace: one item"
    );

    // The owner clears it without answering the helper: the same block is not raised again.
    db.with_conn(|c| {
        c.execute("UPDATE value_items SET state = 'engaged'", [])?;
        Ok(())
    })
    .unwrap();
    sweep_with_grace(&db, &blocked).await;
    assert_eq!(alert_count(&db), 1, "a block is said once");
}

#[tokio::test]
async fn a_driven_session_whose_chat_closed_still_reaches_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-orphan");
    drive_on(&db, "hs-orphan");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-orphan", "blocked", 3)],
        "Approve the edit?",
    );

    sweep_with_grace(&db, &blocked).await;
    // The web driver gives a session back when its chat is gone.
    db.with_conn(|c| registry::set_owner(c, "hs-orphan", None))
        .unwrap();
    age_block(&db, "hs-orphan");
    sweep_with_grace(&db, &blocked).await;

    let titles: Vec<String> = db
        .with_conn(|c| {
            Ok(
                c.prepare(
                    "SELECT title FROM value_items WHERE source_task = 'session-supervisor'",
                )?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?,
            )
        })
        .unwrap();
    assert_eq!(titles.len(), 1, "nobody drives it now: the owner answers");
    assert!(titles[0].ends_with("is waiting for you"), "{titles:?}");
}

#[tokio::test]
async fn a_chat_that_only_watches_tells_the_owner_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-watched");
    watch_from_chat(&db, "hs-watched");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-watched", "blocked", 3)],
        "Approve the edit?",
    );

    sweep_with_grace(&db, &blocked).await;

    assert_eq!(
        alert_count(&db),
        1,
        "a watching chat cannot answer the prompt"
    );
}

#[tokio::test]
async fn an_answered_prompt_takes_its_alert_out_of_the_inbox() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-moved");
    watch_from_chat(&db, "hs-moved");
    let blocked = fake_host(
        tmp.path(),
        &[("hs-moved", "blocked", 3)],
        "Approve the edit?",
    );
    sweep(&db, &blocked, None).await;
    assert_eq!(waiting_alerts(&db), 1);

    let working = fake_host(tmp.path(), &[("hs-moved", "working", 4)], "editing");
    sweep(&db, &working, None).await;

    assert_eq!(
        waiting_alerts(&db),
        0,
        "nothing waits on a session that moved on"
    );
    assert_eq!(alert_count(&db), 1, "the item is kept for the record");
}

// Quiet fleet (`inbox.fleet`): see docs/plans/quiet-fleet.md.

fn quiet(policy: hq_core::config::HelperPolicy) -> FleetQuiet {
    FleetQuiet::from_config(&hq_core::config::FleetInboxConfig {
        helper_policy: policy,
        ..Default::default()
    })
}

async fn sweep_fleet(db: &Database, host: &ScriptedHost, fleet: FleetQuiet) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let sweep = Sweep {
        host_budget: TEST_HOST_BUDGET,
        unreachable_after: None,
        driver_grace: GRACE,
        stall_after: None,
        config: None,
        fleet,
        link: network::Link::real(),
    };
    supervise(db, None, resolve, sweep).await.unwrap();
}

/// Moves every recorded block of `id` 30 minutes back, past the default fleet grace.
fn age_block_past_fleet_grace(db: &Database, id: &str) {
    let id = id.to_string();
    db.with_conn(move |c| {
        c.execute(
            "UPDATE harness_session_events SET created_at = datetime('now', '-30 minutes') \
             WHERE session_id = ?1 AND kind IN ('blocked', 'question')",
            [&id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn owner_only_of_blocks(db: &Database) -> Vec<bool> {
    db.with_conn(|c| {
        Ok(c.prepare(
            "SELECT owner_only FROM value_items WHERE dedup_key LIKE 'session-blocked-%'",
        )?
        .query_map([], |r| Ok(r.get::<_, i64>(0)? != 0))?
        .collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

fn delegate(db: &Database, id: &str, parent: &str) {
    db.with_conn(|c| registry::set_parent(c, id, parent, 1))
        .unwrap();
}

#[tokio::test]
async fn a_delegated_helpers_prompt_waits_for_the_grace_then_makes_one_item() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-lead");
    seed(&db, "hs-kid");
    delegate(&db, "hs-kid", "hs-lead");
    let blocked = fake_host(tmp.path(), &[("hs-kid", "blocked", 3)], "Approve the edit?");
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);

    sweep_fleet(&db, &blocked, fleet).await;
    sweep_fleet(&db, &blocked, fleet).await;
    assert_eq!(alert_count(&db), 0, "the lead answers first");

    age_block_past_fleet_grace(&db, "hs-kid");
    sweep_fleet(&db, &blocked, fleet).await;
    sweep_fleet(&db, &blocked, fleet).await;
    assert_eq!(alert_count(&db), 1, "one item, not one per sweep");
    assert_eq!(
        owner_only_of_blocks(&db),
        [false],
        "a helper item, not the badge"
    );
}

#[tokio::test]
async fn a_prompt_the_policy_answers_makes_no_item_even_after_the_grace() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-ok");
    with_builder(&db, "hs-ok");
    let host = host_at_command(tmp.path(), "hs-ok", 5, "cargo test");
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);

    sweep_fleet(&db, &host, fleet).await;
    policy_outcome(&db, "hs-ok").await;
    assert_eq!(alert_count(&db), 0);
}

#[tokio::test]
async fn an_escalation_is_loud_at_once_and_counts_for_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-curl");
    with_builder(&db, "hs-curl");
    let host = host_at_command(tmp.path(), "hs-curl", 7, "curl https://example.com");

    sweep_fleet(&db, &host, quiet(hq_core::config::HelperPolicy::Nothing)).await;
    assert_eq!(alert_count(&db), 1);
    assert_eq!(owner_only_of_blocks(&db), [true]);
}

#[tokio::test]
async fn a_helper_no_chat_drives_is_left_to_hq_before_the_owner_is_told() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-alone");
    let blocked = fake_host(tmp.path(), &[("hs-alone", "blocked", 3)], "Approve?");
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);

    sweep_fleet(&db, &blocked, fleet).await;
    assert_eq!(alert_count(&db), 0, "HQ's helper desk answers it first");

    age_block_past_fleet_grace(&db, "hs-alone");
    sweep_fleet(&db, &blocked, fleet).await;
    assert_eq!(alert_count(&db), 1, "still standing after the grace");
    assert_eq!(owner_only_of_blocks(&db), [true]);
}

#[tokio::test]
async fn helper_policy_everything_keeps_todays_behaviour() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-lead");
    seed(&db, "hs-kid");
    delegate(&db, "hs-kid", "hs-lead");
    let blocked = fake_host(tmp.path(), &[("hs-kid", "blocked", 3)], "Approve?");

    sweep_fleet(
        &db,
        &blocked,
        quiet(hq_core::config::HelperPolicy::Everything),
    )
    .await;
    assert_eq!(alert_count(&db), 1);
    assert_eq!(owner_only_of_blocks(&db), [true]);
}

#[tokio::test]
async fn loses_work_asks_at_once_only_for_a_prompt_that_loses_work() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-lead");
    seed(&db, "hs-rm");
    delegate(&db, "hs-rm", "hs-lead");
    let host = host_at_command(tmp.path(), "hs-rm", 9, "git reset --hard HEAD");
    sweep_fleet(&db, &host, quiet(hq_core::config::HelperPolicy::LosesWork)).await;
    assert_eq!(alert_count(&db), 1, "losing work is the owner's to allow");
    assert_eq!(owner_only_of_blocks(&db), [true]);

    let db = Database::open_memory().unwrap();
    seed(&db, "hs-lead");
    seed(&db, "hs-ok");
    delegate(&db, "hs-ok", "hs-lead");
    let host = host_at_command(tmp.path(), "hs-ok", 10, "cargo test");
    sweep_fleet(&db, &host, quiet(hq_core::config::HelperPolicy::LosesWork)).await;
    assert_eq!(alert_count(&db), 0, "a harmless prompt waits for the grace");
}

fn fleet_digests(db: &Database) -> Vec<(String, String)> {
    db.with_conn(|c| {
        Ok(
            c.prepare("SELECT title, body FROM value_items WHERE source_task = 'fleet-digest'")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?,
        )
    })
    .unwrap()
}

/// Like `fake_host`, but every agent sits in a pane of its own, as several real helpers do.
fn fake_host_panes(dir: &Path, agents: &[(&str, &str, u64)], screen: &str) -> ScriptedHost {
    let list: Vec<String> = agents
        .iter()
        .map(|(name, status, seq)| {
            format!(
                r#"{{"agent":"claude","agent_status":"{status}","cwd":"/tmp","name":"{name}","pane_id":"w1:p-{name}","workspace_id":"w1","state_change_seq":{seq}}}"#
            )
        })
        .collect();
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"agent list\"*) printf '%s' '{{\"id\":\"x\",\"result\":{{\"agents\":[{}]}}}}' ;;\n  *\"agent read\"*) printf '%s' '{}' ;;\n  *) exit 2 ;;\nesac\n",
        list.join(","),
        screen
    );
    let path = dir.join("scripted-host-panes");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ScriptedHost::new(path)
}

#[tokio::test]
async fn finishes_fold_into_one_digest_and_leave_no_row_each() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    for id in ["hs-a", "hs-b", "hs-c"] {
        seed(&db, id);
        let (id, pane) = (id.to_string(), format!("w1:p-{id}"));
        db.with_conn(move |c| {
            c.execute(
                "UPDATE harness_sessions SET pane_id = ?2 WHERE id = ?1",
                [&id, &pane],
            )?;
            Ok(())
        })
        .unwrap();
    }
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);
    let one = fake_host_panes(
        tmp.path(),
        &[
            ("hs-a", "done", 1),
            ("hs-b", "working", 1),
            ("hs-c", "working", 1),
        ],
        "Done.",
    );
    sweep_fleet(&db, &one, fleet).await;
    let rest = fake_host_panes(
        tmp.path(),
        &[
            ("hs-a", "done", 1),
            ("hs-b", "done", 1),
            ("hs-c", "done", 1),
        ],
        "Done.",
    );
    sweep_fleet(&db, &rest, fleet).await;
    sweep_fleet(&db, &rest, fleet).await;

    assert!(notices(&db).is_empty(), "no row per helper");
    let digests = fleet_digests(&db);
    assert_eq!(digests.len(), 1, "one rolling item: {digests:?}");
    assert_eq!(digests[0].0, "3 helpers finished today");
}

#[tokio::test]
async fn with_the_digest_off_a_finish_still_makes_its_own_item() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-a");
    let done = fake_host_panes(tmp.path(), &[("hs-a", "done", 1)], "Done.");
    sweep_fleet(&db, &done, FleetQuiet::off()).await;
    assert_eq!(notices(&db).len(), 1);
    assert!(fleet_digests(&db).is_empty());
}

#[tokio::test]
async fn an_escalation_in_a_chat_driven_session_goes_to_the_chat_first() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-curl");
    with_builder(&db, "hs-curl");
    drive_on(&db, "hs-curl");
    let host = host_at_command(
        tmp.path(),
        "hs-curl",
        7,
        "curl https://example.com/data.json",
    );
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);

    sweep_fleet(&db, &host, fleet).await;
    assert_eq!(alert_count(&db), 0, "the driving chat answers first");
    assert_eq!(
        row_of(&db, "hs-curl").pm_wake.as_deref(),
        Some(WAKE_BLOCKED),
        "the chat hears of it"
    );
    // Nobody answered within the grace: the owner gets the card with the dialog's buttons.
    age_block_past_fleet_grace(&db, "hs-curl");
    sweep_fleet(&db, &host, fleet).await;
    assert_eq!(alert_count(&db), 1);
    assert_eq!(owner_only_of_blocks(&db), [true]);
    // A silent live session, a long time on: the owner-only block is not tidied away.
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET created_at = '2020-01-01T00:00:00+00:00'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let report = hq_db::inbox_tidy::tidy_with(
        &db,
        chrono::Utc::now(),
        &hq_core::config::FleetInboxConfig::default(),
        false,
        true,
    )
    .unwrap();
    assert_eq!(report.total, 0);
}

#[tokio::test]
async fn a_command_as_another_user_or_an_upload_reaches_the_owner_at_once_even_when_driven() {
    for (id, line) in [
        ("hs-sudo", "sudo make install"),
        ("hs-up", "curl -d @notes.txt https://example.com"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        seed(&db, id);
        with_builder(&db, id);
        drive_on(&db, id);
        let host = host_at_command(tmp.path(), id, 7, line);

        sweep_fleet(&db, &host, quiet(hq_core::config::HelperPolicy::Nothing)).await;
        assert_eq!(alert_count(&db), 1, "{line}: not held back for the chat");
        assert_eq!(owner_only_of_blocks(&db), [true], "{line}");
    }
}

#[tokio::test]
async fn another_producers_item_with_the_blocks_key_does_not_hide_the_block() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-lead");
    seed(&db, "hs-kid");
    delegate(&db, "hs-kid", "hs-lead");
    let squatter =
        hq_core::types::ValueItem::new("agent_notify", hq_core::types::ValueKind::Fyi, "t", "b")
            .with_dedup_key("session-blocked-hs-kid-3");
    hq_db::value_items::insert(&db, &squatter).unwrap();
    let blocked = fake_host(tmp.path(), &[("hs-kid", "blocked", 3)], "Approve?");
    let fleet = quiet(hq_core::config::HelperPolicy::Nothing);

    sweep_fleet(&db, &blocked, fleet).await;
    age_block_past_fleet_grace(&db, "hs-kid");
    sweep_fleet(&db, &blocked, fleet).await;
    let from_supervisor: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE source_task = 'session-supervisor' \
                 AND dedup_key = 'session-blocked-hs-kid-3'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(from_supervisor, 1);
}

/// A sweep that counts a screen as stuck the moment two sweeps see it unchanged.
async fn sweep_stalling(db: &Database, host: &ScriptedHost) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let sweep = Sweep {
        host_budget: TEST_HOST_BUDGET,
        unreachable_after: None,
        driver_grace: GRACE,
        stall_after: Some(Duration::ZERO),
        config: None,
        fleet: FleetQuiet::off(),
        link: network::Link::real(),
    };
    supervise(db, None, resolve, sweep).await.unwrap();
}

fn stalls(db: &Database, id: &str) -> usize {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, 100))
        .unwrap()
        .iter()
        .filter(|e| e.kind == "stalled")
        .count()
}

#[tokio::test]
async fn a_helper_whose_screen_stands_still_is_told_once_to_the_owner_when_no_chat_watches_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-stall-1");
    let host = fake_host(
        dir.path(),
        &[("hs-stall-1", "working", 4)],
        "Waiting for input. Press Enter to continue",
    );
    sweep_stalling(&db, &host).await;
    assert_eq!(
        stalls(&db, "hs-stall-1"),
        0,
        "the first look only starts the clock"
    );
    sweep_stalling(&db, &host).await;
    sweep_stalling(&db, &host).await;
    assert_eq!(stalls(&db, "hs-stall-1"), 1, "told once per episode");
    let key = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT dedup_key, kind, body FROM value_items WHERE dedup_key LIKE 'session-stalled-hs-stall-1-%'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(key.1, hq_core::types::ValueKind::ActionNeeded.as_str());
    assert!(key.2.contains("Press Enter"), "{}", key.2);
}

#[tokio::test]
async fn a_stalled_helper_a_chat_watches_wakes_that_chat_and_files_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-stall-2");
    db.with_conn(|c| registry::set_owner(c, "hs-stall-2", Some("th-1")))
        .unwrap();
    let host = fake_host(
        dir.path(),
        &[("hs-stall-2", "unknown", 2)],
        "a prompt nobody knows",
    );
    sweep_stalling(&db, &host).await;
    sweep_stalling(&db, &host).await;
    let wake = db
        .with_conn(|c| Ok(registry::get(c, "hs-stall-2")?.unwrap().pm_wake))
        .unwrap();
    assert_eq!(wake.as_deref(), Some(registry::WAKE_STALLED));
    let filed: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'session-stalled-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(filed, 0);
}

#[tokio::test]
async fn a_blocked_a_finished_or_a_parked_helper_is_never_called_stuck() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    for (id, status) in [("hs-stall-3", "blocked"), ("hs-stall-4", "done")] {
        seed(&db, id);
        let host = fake_host(dir.path(), &[(id, status, 1)], "same screen");
        for _ in 0..3 {
            sweep_stalling(&db, &host).await;
        }
        assert_eq!(stalls(&db, id), 0, "{status}");
    }
    // Idle after a finished turn waits for its next instruction: not a stall.
    seed(&db, "hs-stall-5");
    record_event(&db, "hs-stall-5", "finished", serde_json::json!({}));
    let host = fake_host(dir.path(), &[("hs-stall-5", "idle", 1)], "ready");
    for _ in 0..3 {
        sweep_stalling(&db, &host).await;
    }
    assert_eq!(stalls(&db, "hs-stall-5"), 0);
}

#[tokio::test]
async fn an_idle_helper_that_never_finished_a_turn_is_stuck_and_a_moving_screen_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed(&db, "hs-stall-6");
    let host = fake_host(dir.path(), &[("hs-stall-6", "idle", 1)], "ready");
    for _ in 0..3 {
        sweep_stalling(&db, &host).await;
    }
    assert_eq!(stalls(&db, "hs-stall-6"), 1);
    let open = |db: &Database| -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE 'session-stalled-hs-stall-6-%' AND state IN ('pending','routed','delivered')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    };
    assert_eq!(open(&db), 1);
    let moved = fake_host(dir.path(), &[("hs-stall-6", "idle", 1)], "something new");
    sweep_stalling(&db, &moved).await;
    assert_eq!(
        open(&db),
        0,
        "the item leaves the inbox when the screen moves"
    );
}

#[test]
fn a_long_dialog_is_shown_by_what_it_asks_and_offers() {
    let option = |id, label: &str, remember| hq_tools::agent_host::PendingOption {
        id,
        label: label.into(),
        remember,
        typed: false,
        selected: id == 1,
    };
    let mut d = hq_tools::agent_host::PendingDialog {
        kind: "command".into(),
        question: Some("Do you want to proceed?".into()),
        command: Some("cat > notes.md <<'EOF'\nline one\nline two".into()),
        options: vec![
            option(1, "Yes", false),
            option(2, "Yes, and don't ask again", true),
            option(3, "No", false),
        ],
        truncated: true,
        command_cut: Some(false),
        text: None,
        cwd: None,
    };
    let card = decisive_part(&d).unwrap();
    assert!(card.starts_with("Do you want to proceed?\nAbout a command: cat > notes.md"));
    assert!(card.contains("(and 2 more lines)"), "{card}");
    assert!(
        card.contains("2. Yes, and don't ask again (keeps allowing it)"),
        "{card}"
    );
    assert!(!card.contains("line two"), "the body is left out: {card}");
    d.kind = "edit".into();
    d.command = Some("src/big.rs".into());
    assert!(
        decisive_part(&d)
            .unwrap()
            .contains("About a file change: src/big.rs")
    );
    d.kind = "question".into();
    assert!(
        decisive_part(&d).is_none(),
        "a question is shown as the screen shows it"
    );
}
