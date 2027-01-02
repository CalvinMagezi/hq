use super::*;

#[test]
fn a_refused_sign_in_a_limit_and_a_dead_sandbox_are_told_apart() {
    for (screen, kind) in [
        (
            "working\nInvalid API key · Please run /login\n> ",
            Kind::Auth,
        ),
        (
            "Error: You've hit your usage limit. Try again later\n",
            Kind::Quota,
        ),
        (
            "API Error: 429 {\"error\":{\"type\":\"rate_limit_error\"}}\n",
            Kind::Quota,
        ),
        (
            "sandbox-exec: sandbox_apply: Operation not permitted\n",
            Kind::Sandbox,
        ),
        (
            "bwrap: No permissions to create new namespace\n",
            Kind::Sandbox,
        ),
    ] {
        let got = classify(screen).unwrap_or_else(|| panic!("no failure in {screen:?}"));
        assert_eq!(got.kind, kind, "{screen:?}");
        assert!(!got.line.is_empty());
    }
}

/// Claude Code's Keychain refresh failure as the terminal draws it, at several widths.
const KEYCHAIN_WIDE: &str = "> /status\n\n  Could not refresh your login: can't save to the Keychain (security: SecKeychainItemModify: Operation not permitted). Quit and start claude again, then /login\n\n> ";
const KEYCHAIN_WRAPPED: &str = "> /status\n\n  Could not refresh your login: can't save to the\n  Keychain (security: SecKeychainItemModify: Operation\n  not permitted). Quit and start claude again, then\n  /login\n\n> ";
const KEYCHAIN_SPLIT_MID_WORD: &str = "  Could not refresh your login: can't save to the Keych\n  ain. Quit and start claude again, then /login\n";

#[test]
fn every_verified_login_and_limit_phrase_is_a_failure_of_the_right_kind() {
    for (screen, kind) in [
        (
            "Failed to refresh OAuth token. Run /login to sign in again.\n",
            Kind::Auth,
        ),
        ("Please sign in again.\n> ", Kind::Auth),
        ("Session expired. Sign in again with /login\n", Kind::Auth),
        ("Not signed in. Run `grok login` to continue.\n", Kind::Auth),
        ("Run `codex login` to authenticate\n", Kind::Auth),
        ("Your OAuth session expired or revoked.\n", Kind::Auth),
        ("Your session has expired. Please wait.\n", Kind::Auth),
        (
            "Error: refresh token was rejected by the server\n",
            Kind::Auth,
        ),
        ("Authentication required\n", Kind::Auth),
        (
            "You\u{2019}ve hit your usage limit. Try again at 9pm.\n",
            Kind::Quota,
        ),
        ("Usage limit reached. Resets at 9pm.\n", Kind::Quota),
        ("RESOURCE_EXHAUSTED: quota check failed\n", Kind::Quota),
    ] {
        let got = classify(screen).unwrap_or_else(|| panic!("no failure in {screen:?}"));
        assert_eq!(got.kind, kind, "{screen:?}");
    }
}

#[test]
fn a_phrase_wrapped_over_several_rows_is_still_found() {
    for (screen, kind) in [
        (
            "  Failed to refresh OAuth\n  token. Run /login to\n  continue.\n",
            Kind::Auth,
        ),
        ("  Your session has\n  expired.\n", Kind::Auth),
        ("  Run `codex\n  login` to sign in\n", Kind::Auth),
        (
            "  Error: You've hit your\n  usage limit. Try later.\n",
            Kind::Quota,
        ),
        ("  Error: Refresh token was\n  rejected\n", Kind::Auth),
    ] {
        let got = classify(screen).unwrap_or_else(|| panic!("no failure in {screen:?}"));
        assert_eq!(got.kind, kind, "{screen:?}");
    }
}

#[test]
fn claudes_keychain_refresh_failure_is_a_sign_in_problem_never_a_sandbox_one() {
    for screen in [KEYCHAIN_WIDE, KEYCHAIN_WRAPPED, KEYCHAIN_SPLIT_MID_WORD] {
        let got = classify(screen).unwrap_or_else(|| panic!("no failure in {screen:?}"));
        assert_eq!(got.kind, Kind::Auth, "{screen:?}");
        assert!(got.keychain, "{screen:?}");
        assert!(!got.broad);
        assert!(got.line.contains("Could not refresh"), "{}", got.line);
        assert!(
            got.words().contains("Keychain") && !got.words().contains("refused"),
            "{}",
            got.words()
        );
    }
    // A sandbox phrase on the same screen does not turn it into a sandbox startup failure.
    let both = format!("sandbox-exec: sandbox_apply: Operation not permitted\n{KEYCHAIN_WIDE}");
    let got = classify(&both).unwrap();
    assert_eq!((got.kind, got.keychain), (Kind::Auth, true));
    // An ordinary refused login keeps its own words.
    let plain = classify("Invalid API key · Please run /login\n").unwrap();
    assert!(!plain.keychain);
    assert_eq!(plain.words(), Kind::Auth.words());
}

#[test]
fn broad_phrases_are_marked_so_only_a_session_that_did_nothing_acts_on_them() {
    for screen in ["Authentication required\n", "RESOURCE_EXHAUSTED\n"] {
        assert!(classify(screen).unwrap().broad, "{screen:?}");
    }
    assert!(!classify("Invalid API key\n").unwrap().broad);
    // A specific phrase on the same screen wins over a broad one.
    let both = classify("Authentication required\nPlease run /login\n").unwrap();
    assert!(!both.broad);
}

#[test]
fn failover_cap_defaults_to_two_moves() {
    assert_eq!(HqConfig::default().agent_host.failover.max_moves(), 2);
}

#[test]
fn a_normal_screen_and_an_old_error_are_not_failures() {
    assert!(classify("Done. I edited 3 files and ran the tests.\n> ").is_none());
    let mut screen = String::from("429 too many requests, retrying\n");
    for n in 0..40 {
        screen.push_str(&format!("step {n} finished\n"));
    }
    assert!(classify(&screen).is_none(), "scrolled out of the tail");
}

#[test]
fn a_key_in_the_error_line_is_redacted() {
    let key = format!("sk-{}", "abcdefghijklmnopqrstuvwxyz0123456789");
    let got = classify(&format!("quota exceeded for key {key}\n")).unwrap();
    assert!(!got.line.contains("abcdefghijklmnop"), "{}", got.line);
}

use crate::agent_host::scripted::ScriptedHost;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use std::os::unix::fs::PermissionsExt;

const CREATED: &str = r#"{"id":"x","result":{"type":"workspace_created","workspace":{"workspace_id":"w9"},"root_pane":{"pane_id":"w9:p1"}}}"#;
const OK: &str = r#"{"id":"x","result":{"type":"ok"}}"#;

fn agent(name: &str) -> String {
    format!(
        r#"{{"id":"x","result":{{"type":"agent_info","agent":{{"agent":"claude","agent_status":"idle","cwd":"/t","name":"{name}","pane_id":"w9:p1","workspace_id":"w9","tab_id":"w9:t1","state_change_seq":1}}}}}}"#
    )
}

fn status(changed: usize, ahead: u32) -> String {
    format!(
        r#"{{"id":"x","result":{{"branch":null,"head":"abc","changed":{changed},"ahead":{ahead},"behind":0}}}}"#
    )
}

/// A host that answers a start, a stop and a look at the folder, and logs every call.
fn scripted(changed: usize, ahead: u32) -> (tempfile::TempDir, ScriptedHost) {
    scripted_failing(changed, ahead, 0)
}

/// Like [`scripted`], but the first `fails` workspace creations die with a sign-in error, so the
/// lanes tried first cannot start.
fn scripted_failing(changed: usize, ahead: u32, fails: u32) -> (tempfile::TempDir, ScriptedHost) {
    let dir = tempfile::tempdir().unwrap();
    let replies = [
        ("worktree status", status(changed, ahead)),
        ("workspace close", OK.to_string()),
        ("agent start", OK.to_string()),
        (
            "agent list",
            r#"{"id":"x","result":{"agents":[]}}"#.to_string(),
        ),
        ("agent get", agent("hs-x")),
        ("agent prompt", OK.to_string()),
    ];
    let mut script =
        String::from("#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls.log\"\ncase \"$*\" in\n");
    script.push_str(&format!(
        "  *\"workspace create\"*) n=$(cat \"$(dirname \"$0\")/n\" 2>/dev/null || echo 0); echo $((n+1)) > \"$(dirname \"$0\")/n\"; if [ \"$n\" -lt {fails} ]; then echo 'Authentication required' >&2; exit 1; fi; printf '%s' '{CREATED}'; exit 0 ;;\n"
    ));
    for (needle, out) in replies {
        script.push_str(&format!(
            "  *\"{needle}\"*) printf '%s' '{out}'; exit 0 ;;\n"
        ));
    }
    script.push_str("  *) echo unexpected >&2; exit 2 ;;\nesac\n");
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, ScriptedHost::new(path).without_binary_preflight())
}

fn calls(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("calls.log")).unwrap_or_default()
}

fn config() -> HqConfig {
    let mut cfg = HqConfig::default();
    cfg.agent_host.routing.code = vec!["claude-code".into(), "codex".into(), "cursor".into()];
    cfg
}

/// A running, driven, chat-watched code session on `claude-code` that has a brief and a record of
/// where it writes.
fn failed_session(db: &Arc<Database>, id: &str) -> HarnessSessionRow {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id,
                harness: "claude-code",
                label: "auth refactor",
                cwd: "/t",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )?;
        registry::set_goal(
            c,
            id,
            Some("Add rate limiting to the login endpoint"),
            Some("Login returns 429 after five failed attempts and cargo test passes"),
            registry::ACTOR_HQ,
        )?;
        registry::watch_from_chat(c, id, "th-1", true)?;
        hq_db::session_briefs::record(
            c,
            id,
            "Add rate limiting to the login endpoint, in src/login.rs",
        )?;
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: id,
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
    db.with_conn(|c| registry::get(c, id)).unwrap().unwrap()
}

fn auth_failure() -> Failure {
    classify("Invalid API key · Please run /login\n").unwrap()
}

fn driver_chat() -> super::super::WatchingChat {
    super::super::WatchingChat {
        thread: "th-1".into(),
        driver_turn: true,
        from_ask: false,
    }
}

#[tokio::test]
async fn a_driver_can_fail_over_a_zero_commit_auth_failure_and_cool_down_the_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-driver");
    let (_dir, host) = scripted(0, 0);
    let result = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = result else {
        panic!("driver failover did not move: {result:?}");
    };
    assert_eq!(moved.harness, "codex");
    let cooldown =
        hq_db::lane_health::active_for(&db, "local", "claude-code", chrono::Utc::now().timestamp())
            .unwrap()
            .expect("failed lane is cooled down");
    assert_eq!(cooldown.kind, "auth");

    let replacement = db
        .with_conn(|c| registry::get(c, &moved.session))
        .unwrap()
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let retry = attempt_from_driver(
        &db,
        &config(),
        &replacement,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(retry) = retry else {
        panic!("retry did not move: {retry:?}");
    };
    assert_eq!(retry.harness, "cursor", "the failed harness is not retried");
}

#[tokio::test]
async fn driver_failover_refuses_a_session_not_owned_by_that_drive_turn() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-driver");
    let mut other = driver_chat();
    other.thread = "different-thread".into();
    let (_dir, host) = scripted(0, 0);
    let result = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &other,
        Arc::new(host),
        &[],
    )
    .await;
    assert!(
        matches!(result, Outcome::Declined(reason) if reason.contains("not the running session"))
    );
}

#[tokio::test]
async fn driver_failover_keeps_the_same_clean_worktree_for_the_replacement() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-worktree");
    db.with_conn(|c| {
        hq_db::session_checkouts::record(
            c,
            &hq_db::session_checkouts::NewCheckout {
                session_id: "hs-worktree",
                folder: "/t",
                worktree: Some("/t/worktree"),
                repo: Some("/t/repo"),
                branch: Some("hq/task"),
                detached: None,
                owns: &[],
                head: Some("abc"),
            },
        )
    })
    .unwrap();
    let (dir, host) = scripted(0, 0);
    let outcome = attempt_from_driver(
        &db,
        &config(),
        &row,
        "sandbox-exec: sandbox_apply: Operation not permitted\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = outcome else {
        panic!("the clean worktree should move: {outcome:?}");
    };
    let checkout = db
        .with_conn(|c| hq_db::session_checkouts::get(c, &moved.session))
        .unwrap()
        .unwrap();
    assert_eq!(checkout.worktree.as_deref(), Some("/t/worktree"));
    assert_eq!(checkout.branch.as_deref(), Some("hq/task"));
    let old_checkout = db
        .with_conn(|c| hq_db::session_checkouts::get(c, "hs-worktree"))
        .unwrap()
        .unwrap();
    assert!(old_checkout.worktree.is_none());
    assert!(!calls(&dir).contains("worktree remove"));
}

#[tokio::test]
async fn a_helper_that_failed_before_any_work_moves_to_the_next_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let goal = db
        .with_conn(|c| {
            let spec = hq_core::goal::Spec::parse(&json!({
                "title": "A faster login", "why": "Fewer people give up",
                "done": [{"text": "it is rate limited", "check": "judged"}], "ends_in_days": 30,
            }))
            .unwrap();
            let goal = hq_db::goals::insert(c, &spec, hq_core::goal::State::Ready, None, 1)?;
            hq_db::goals::add_helper(c, &goal.id, "tk-1", "hs-old", "work", 1)?;
            Ok(goal.id)
        })
        .unwrap();
    let (dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("not moved: {out:?}");
    };
    assert_eq!(moved.harness, "codex", "the next lane of the routing order");
    assert_eq!(moved.from_harness, "claude-code");

    let old = db
        .with_conn(|c| registry::get(c, "hs-old"))
        .unwrap()
        .unwrap();
    assert_eq!(old.status, registry::STATUS_STOPPED);
    let new = db
        .with_conn(|c| registry::get(c, &moved.session))
        .unwrap()
        .unwrap();
    assert_eq!(new.owner_thread.as_deref(), Some("th-1"));
    assert!(new.drive, "the new lane is driven as the old one was");
    assert_eq!(new.goal, old.goal);
    assert_eq!(new.pm_wake.as_deref(), Some(registry::WAKE_MOVED));
    let brief = db
        .with_conn(|c| hq_db::session_briefs::get(c, &moved.session))
        .unwrap();
    assert_eq!(
        brief.as_deref(),
        Some("Add rate limiting to the login endpoint, in src/login.rs"),
        "the same words, not a paraphrase"
    );
    let kinds = |id: &str| -> Vec<String> {
        db.with_conn(|c| registry::list_events(c, id, 100))
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect()
    };
    assert!(kinds("hs-old").contains(&EVENT_TO.to_string()));
    assert!(kinds(&moved.session).contains(&EVENT_FROM.to_string()));
    let helpers = db.with_conn(|c| hq_db::goals::helpers(c, &goal)).unwrap();
    assert_eq!(
        helpers.iter().map(|h| &h.session_id).collect::<Vec<_>>(),
        [&moved.session],
        "the goal goes on watching the work where it went"
    );
    assert!(calls(&dir).contains("workspace close"));
}

#[tokio::test]
async fn work_that_already_changed_a_file_is_never_moved() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let (dir, host) = scripted(2, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Worked(why) = out else {
        panic!("moved work that had changed files: {out:?}");
    };
    assert!(why.contains("already done work"), "{why}");
    let old = db
        .with_conn(|c| registry::get(c, "hs-old"))
        .unwrap()
        .unwrap();
    assert_eq!(
        old.status,
        registry::STATUS_RUNNING,
        "left alone for the owner"
    );
    assert!(!calls(&dir).contains("workspace close"));
}

#[tokio::test]
async fn a_commit_or_a_finished_turn_counts_as_work() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let (_dir, host) = scripted(0, 1);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(
        matches!(out, Outcome::Worked(_)),
        "a commit since the start: {out:?}"
    );

    let row = failed_session(&db, "hs-two");
    db.with_conn(|c| registry::record_event(c, "hs-two", "finished", "supervisor", None))
        .unwrap();
    let (_dir, host) = scripted(1, 0);
    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(
        matches!(out, Outcome::Worked(_)),
        "a finished turn that left a changed file: {out:?}"
    );

    let row = failed_session(&db, "hs-three");
    db.with_conn(|c| registry::record_event(c, "hs-three", "commit", "supervisor", None))
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(matches!(out, Outcome::Worked(_)), "a commit event: {out:?}");
}

#[tokio::test]
async fn a_bare_finished_event_on_a_clean_code_checkout_does_not_block_failover() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-bare");
    db.with_conn(|c| registry::record_event(c, "hs-bare", "finished", "supervisor", None))
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    assert_eq!(work_done(&db, &host, &row), Work::Nothing);
    // The same event on a folder HQ cannot read stays work: it cannot show otherwise.
    let broken = tempfile::tempdir().unwrap();
    let path = broken.path().join("scripted-host");
    std::fs::write(&path, "#!/bin/sh\nexit 2\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let unreadable = ScriptedHost::new(path).without_binary_preflight();
    assert!(matches!(work_done(&db, &unreadable, &row), Work::Some(_)));
    // A session that never made a checkout record keeps the old reading too.
    let row = failed_session(&db, "hs-nocheckout");
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM session_checkouts WHERE session_id = 'hs-nocheckout'",
            [],
        )?;
        registry::record_event(c, "hs-nocheckout", "finished", "supervisor", None)
    })
    .unwrap();
    assert!(matches!(work_done(&db, &host, &row), Work::Some(_)));
}

#[tokio::test]
async fn a_host_that_cannot_look_at_the_folder_means_no_move() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, "#!/bin/sh\necho nope >&2\nexit 2\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = ScriptedHost::new(path).without_binary_preflight();
    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    let Outcome::Declined(why) = out else {
        panic!("moved without being able to show nothing ran");
    };
    assert!(
        why.contains("could not look at what the helper changed"),
        "{why}"
    );
}

#[tokio::test]
async fn a_narrowed_session_and_a_switched_off_setting_are_left_to_the_owner() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    db.with_conn(|c| hq_db::session_policies::hold_strict(c, "hs-old"))
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("narrowed")),
        "{out:?}"
    );

    let row = failed_session(&db, "hs-two");
    let mut off = config();
    off.agent_host.failover.enabled = false;
    let (_dir, host) = scripted(0, 0);
    let out = attempt(&db, &off, &row, &auth_failure(), Arc::new(host)).await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("switched off")),
        "{out:?}"
    );
}

#[tokio::test]
async fn a_lane_is_tried_once_and_the_moves_are_capped() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-0");
    let mut cfg = config();
    cfg.agent_host.failover.max_moves = 1;
    let (_dir, h) = scripted(0, 0);
    let Outcome::Moved(first) = attempt_from_driver(
        &db,
        &cfg,
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(h),
        &[],
    )
    .await
    else {
        panic!("the first move");
    };
    // The replacement fails the same way: the cap of one move is spent.
    let next = db
        .with_conn(|c| registry::get(c, &first.session))
        .unwrap()
        .unwrap();
    let (_dir, h) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &next,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(h),
        &[],
    )
    .await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("already moved")),
        "{out:?}"
    );

    // With room for more, it goes on to a lane it has not been on, never back to claude-code.
    cfg.agent_host.failover.max_moves = 3;
    let (_dir, h) = scripted(0, 0);
    let Outcome::Moved(second) = attempt_from_driver(
        &db,
        &cfg,
        &next,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(h),
        &[],
    )
    .await
    else {
        panic!("the second move");
    };
    assert_eq!(second.harness, "cursor");
    let (_dir, h) = scripted(0, 0);
    let last = db
        .with_conn(|c| registry::get(c, &second.session))
        .unwrap()
        .unwrap();
    let out = attempt_from_driver(
        &db,
        &cfg,
        &last,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(h),
        &[],
    )
    .await;
    assert!(
        matches!(out, Outcome::NoLane { ref why, .. } if why.contains("no other lane")),
        "every lane has failed once: {out:?}"
    );
}

#[tokio::test]
async fn a_lane_that_failed_before_any_work_rests_but_one_that_worked_does_not() {
    let now = chrono::Utc::now().timestamp();
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let (_dir, host) = scripted(2, 0);
    attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(
        hq_db::lane_health::active_for(&db, "local", "claude-code", now)
            .unwrap()
            .is_none(),
        "its screen may be the agent's own output"
    );

    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let (_dir, host) = scripted(0, 0);
    let limit = classify("You've hit your usage limit\n").unwrap();
    attempt(&db, &config(), &row, &limit, Arc::new(host)).await;
    let c = hq_db::lane_health::active_for(&db, "local", "claude-code", now)
        .unwrap()
        .expect("the failed lane rests");
    assert_eq!(c.kind, "quota");
    assert_eq!(c.reason, Kind::Quota.words());
}

#[tokio::test]
async fn a_session_already_moved_is_not_moved_again_from_a_stale_row() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-twice");
    let (_dir, host) = scripted(0, 0);
    let first = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(matches!(first, Outcome::Moved(_)), "{first:?}");
    let (_dir, host) = scripted(0, 0);
    let second = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;
    assert!(
        matches!(second, Outcome::Declined(why) if why.contains("already moved")),
        "a second move must be declined"
    );
}

#[tokio::test]
async fn driver_failover_refuses_when_the_screen_shows_no_lane_failure() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-fine");
    let (_dir, host) = scripted(0, 0);
    let result = attempt_from_driver(
        &db,
        &config(),
        &row,
        "working on the task...\n> ",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(result, Outcome::Declined(r) if r.contains("does not show")));
}

#[tokio::test]
async fn driver_failover_refuses_outside_a_driver_turn_and_after_work() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-work");
    let mut chat = driver_chat();
    chat.driver_turn = false;
    let (_dir, host) = scripted(0, 0);
    let r = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key\n",
        &chat,
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(r, Outcome::Declined(_)));
    let (_dir, host) = scripted(2, 0);
    let r = attempt_from_driver(
        &db,
        &config(),
        &row,
        "Invalid API key · Please run /login\n",
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(r, Outcome::Worked(_)), "{r:?}");
}

fn link_task(db: &Arc<Database>, session: &str) -> String {
    db.with_conn(|c| {
        let init = hq_db::tasks::create_initiative(c, "in-1", "personal", None, "HQ", "hq", "HQ")?;
        let t = hq_db::tasks::create_task(
            c,
            "tk-1",
            &init.id,
            &hq_db::tasks::NewTask {
                title: "t",
                description: "d",
                created_by: "test",
                ..Default::default()
            },
        )?;
        c.execute(
            "UPDATE harness_sessions SET mission_id = ?1 WHERE id = ?2",
            [&t.id, session],
        )?;
        Ok(t.id)
    })
    .unwrap()
}

const SIGN_IN: &str = "Invalid API key · Please run /login\n";

fn plain_session(db: &Arc<Database>, id: &str, harness: &str) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id,
                harness,
                label: "other",
                cwd: "/t",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w2",
                    pane_id: "w2:p1",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
}

fn status_of(db: &Arc<Database>, id: &str) -> String {
    db.with_conn(|c| registry::get(c, id))
        .unwrap()
        .unwrap()
        .status
}

fn kinds(db: &Arc<Database>, id: &str) -> Vec<String> {
    db.with_conn(|c| registry::list_events(c, id, 100))
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

#[tokio::test]
async fn a_replacement_that_will_not_start_falls_through_to_the_next_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    // codex fails to start; cursor takes the work.
    let (_dir, host) = scripted_failing(0, 0, 1);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("not moved: {out:?}");
    };
    assert_eq!(moved.harness, "cursor");
    assert_eq!(status_of(&db, "hs-old"), registry::STATUS_STOPPED);
}

#[tokio::test]
async fn when_every_lane_fails_the_failure_is_left_for_the_owner() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let task = link_task(&db, "hs-old");
    let row = HarnessSessionRow {
        mission_id: Some(task.clone()),
        ..row
    };
    let (_dir, host) = scripted_failing(0, 0, 9);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::NoLane { why, routing } = out else {
        panic!("expected a refusal: {out:?}");
    };
    assert_eq!(routing["skipped"].as_array().map(Vec::len), Some(3));
    assert!(why.contains("codex") && why.contains("cursor"), "{why}");
    assert!(kinds(&db, "hs-old").contains(&"failover_failed".to_string()));
    let comments = db
        .with_conn(|c| hq_db::tasks::list_comments(c, &task))
        .unwrap();
    assert!(
        comments
            .iter()
            .any(|c| c.body.contains("no other lane could take it over")),
        "{comments:?}"
    );
}

#[tokio::test]
async fn limits_are_checked_before_the_old_session_is_stopped() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    plain_session(&db, "hs-other", "pi");
    let mut cfg = config();
    // Two live sessions outside a team; the replacement would make a third.
    cfg.agent_host.spawn_limits.max_live_sessions = 1;
    let (dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(out, Outcome::NoLane { .. }), "{out:?}");
    assert_eq!(status_of(&db, "hs-old"), registry::STATUS_RUNNING);
    assert!(!calls(&dir).contains("workspace close"), "{}", calls(&dir));
}

#[tokio::test]
async fn the_replacement_takes_the_slot_of_the_session_it_replaces() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    let mut cfg = config();
    // The failed session is the only live one: its replacement is not a second.
    cfg.agent_host.spawn_limits.max_live_sessions = 1;
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(out, Outcome::Moved(_)), "{out:?}");
}

#[tokio::test]
async fn a_large_piece_of_work_moves_to_a_lane_trusted_with_it() {
    // The next lane in the owner's order is cursor, which is trusted with standard work.
    for (brief, lane) in [
        ("Fix the login", "cursor"),
        (&"detail ".repeat(500), "codex"),
    ] {
        let db = Arc::new(Database::open_memory().unwrap());
        let row = failed_session(&db, "hs-old");
        db.with_conn(|c| {
            c.execute("DELETE FROM session_briefs WHERE session_id = 'hs-old'", [])?;
            hq_db::session_briefs::record(c, "hs-old", brief)
        })
        .unwrap();
        let mut cfg = config();
        cfg.agent_host.routing.code = vec!["claude-code".into(), "cursor".into(), "codex".into()];
        let (_dir, host) = scripted(0, 0);
        let out = attempt_from_driver(
            &db,
            &cfg,
            &row,
            SIGN_IN,
            &driver_chat(),
            Arc::new(host),
            &[],
        )
        .await;
        let Outcome::Moved(moved) = out else {
            panic!("not moved: {out:?}");
        };
        assert_eq!(moved.harness, lane);
    }
}

#[tokio::test]
async fn a_delegated_worker_stays_inside_the_lanes_its_team_allows() {
    let db = Arc::new(Database::open_memory().unwrap());
    plain_session(&db, "hs-lead", "codex");
    let row = failed_session(&db, "hs-old");
    db.with_conn(|c| registry::set_parent(c, "hs-old", "hs-lead", 1))
        .unwrap();
    let row = db
        .with_conn(|c| registry::get(c, &row.id))
        .unwrap()
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    // The routing order is claude-code, codex, cursor: only codex (the delegator's) is allowed.
    let Outcome::Moved(moved) = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await
    else {
        panic!("not moved");
    };
    assert_eq!(moved.harness, "codex");

    // The only allowed lane is the one that just failed: nothing else may take it.
    let db = Arc::new(Database::open_memory().unwrap());
    plain_session(&db, "hs-lead", "claude-code");
    let row = failed_session(&db, "hs-old");
    db.with_conn(|c| registry::set_parent(c, "hs-old", "hs-lead", 1))
        .unwrap();
    let row = db
        .with_conn(|c| registry::get(c, &row.id))
        .unwrap()
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    assert!(matches!(out, Outcome::NoLane { .. }), "{out:?}");
    assert_eq!(status_of(&db, "hs-old"), registry::STATUS_RUNNING);
}

#[tokio::test]
async fn a_reviewer_still_avoids_the_agent_that_wrote_the_work_it_reviews() {
    let db = Arc::new(Database::open_memory().unwrap());
    plain_session(&db, "hs-writer", "codex");
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET cwd = '/elsewhere' WHERE id = 'hs-writer'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    failed_session(&db, "hs-old");
    link_task(&db, "hs-old");
    let row = db
        .with_conn(|c| registry::get(c, "hs-old"))
        .unwrap()
        .unwrap();
    db.with_conn(|c| registry::add_observed(c, "hs-old", &["hs-writer".to_string()], None))
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("not moved: {out:?}");
    };
    assert_eq!(moved.harness, "cursor", "codex wrote the work");
    let watched = db
        .with_conn(|c| registry::observed_by(c, &moved.session))
        .unwrap();
    assert_eq!(watched, vec!["hs-writer".to_string()]);
}

#[tokio::test]
async fn an_explicit_model_goes_with_the_work() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-old");
    db.with_conn(|c| registry::set_model(c, "hs-old", "gpt-5"))
        .unwrap();
    let row = db
        .with_conn(|c| registry::get(c, &row.id))
        .unwrap()
        .unwrap();
    let (dir, host) = scripted(0, 0);
    let Outcome::Moved(moved) = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await
    else {
        panic!("not moved");
    };
    let new = db
        .with_conn(|c| registry::get(c, &moved.session))
        .unwrap()
        .unwrap();
    assert_eq!(new.model.as_deref(), Some("gpt-5"));
    assert!(calls(&dir).contains("gpt-5"), "{}", calls(&dir));
}

/// Puts `hook` (shell `case` arms) ahead of the scripted host's own answers.
fn prepend_arms(dir: &tempfile::TempDir, hook: &str) {
    let path = dir.path().join("scripted-host");
    let script = std::fs::read_to_string(&path).unwrap();
    let marker = "case \"$*\" in\n";
    let (first, rest) = script.split_once(marker).unwrap();
    std::fs::write(&path, format!("{first}{marker}{hook}{rest}")).unwrap();
}

/// The host lists a live agent called `name` (and nothing else).
fn lists_live_agent(dir: &tempfile::TempDir, name: &str) {
    let listed = format!(
        r#"{{"id":"x","result":{{"agents":[{{"agent":"codex","agent_status":"working","cwd":"/t","name":"{name}","pane_id":"w7:p1","workspace_id":"w7","tab_id":"w7:t1","state_change_seq":1}}]}}}}"#
    );
    prepend_arms(
        dir,
        &format!("  *\"agent list\"*) printf '%s' '{listed}'; exit 0 ;;\n"),
    );
}

fn reopen_attempt(db: &Arc<Database>, id: &str, tries: i64) {
    db.with_conn(|c| {
        for _ in 0..tries {
            failover_attempts::begin(c, id, &auth_failure().to_json(), 1)?;
        }
        Ok(())
    })
    .unwrap();
}

fn attempt_status(db: &Arc<Database>, id: &str) -> failover_attempts::Attempt {
    db.with_conn(|c| failover_attempts::get(c, id))
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_retry_waits_for_a_launch_still_starting_on_another_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-cross");
    let nonce = failover_attempts::nonce_for("hs-cross");
    // The first try was cut off; its launch on cursor is live on the host and has no row yet.
    reopen_attempt(&db, "hs-cross", 1);
    let (dir, host) = scripted(0, 0);
    lists_live_agent(&dir, &format!("hs-cursor-{nonce}"));
    let host: Host = Arc::new(host);

    let out = attempt(&db, &config(), &row, &auth_failure(), host.clone()).await;
    assert!(matches!(out, Outcome::Pending(_)), "{out:?}");
    assert!(
        !calls(&dir).contains("workspace create"),
        "no second replacement beside the live one: {}",
        calls(&dir)
    );
    let a = attempt_status(&db, "hs-cross");
    assert_eq!(
        (a.status.as_str(), a.tries),
        (failover_attempts::STARTED, 1)
    );
    assert_eq!(status_of(&db, "hs-cross"), registry::STATUS_RUNNING);

    // Once that launch has its row, the move is that session.
    plain_session(&db, &format!("hs-cursor-{nonce}"), "cursor");
    let out = attempt(&db, &config(), &row, &auth_failure(), host).await;
    let Outcome::Moved(moved) = out else {
        panic!("not moved: {out:?}");
    };
    assert_eq!(moved.session, format!("hs-cursor-{nonce}"));
    assert!(!calls(&dir).contains("workspace create"));
    assert_eq!(
        attempt_status(&db, "hs-cross").status,
        failover_attempts::MOVED
    );
}

#[tokio::test]
async fn a_retry_that_cannot_list_the_host_waits_instead_of_guessing() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-blind");
    reopen_attempt(&db, "hs-blind", 1);
    let (dir, host) = scripted(0, 0);
    prepend_arms(&dir, "  *\"agent list\"*) echo down >&2; exit 1 ;;\n");

    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;

    assert!(matches!(out, Outcome::Pending(_)), "{out:?}");
    assert!(!calls(&dir).contains("workspace create"));
    assert_eq!(
        attempt_status(&db, "hs-blind").status,
        failover_attempts::STARTED
    );
}

#[tokio::test]
async fn a_retry_on_an_already_stopped_source_goes_ahead_when_its_folder_is_gone() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-gone");
    // The first try looked, found nothing changed, stopped the session and was cut off.
    reopen_attempt(&db, "hs-gone", 1);
    db.with_conn(|c| registry::set_status(c, "hs-gone", registry::STATUS_STOPPED))
        .unwrap();
    let row = HarnessSessionRow {
        status: registry::STATUS_STOPPED.into(),
        ..row
    };
    let (dir, host) = scripted(0, 0);
    prepend_arms(
        &dir,
        "  *\"worktree status\"*) echo 'no such folder' >&2; exit 1 ;;\n",
    );

    let out = attempt(&db, &config(), &row, &auth_failure(), Arc::new(host)).await;

    let Outcome::Moved(moved) = out else {
        panic!("a stopped source is not left because it cannot be read: {out:?}");
    };
    assert_eq!(moved.harness, "codex");
    let a = attempt_status(&db, "hs-gone");
    assert_eq!(
        (a.status.as_str(), a.tries),
        (failover_attempts::MOVED, 2),
        "{a:?}"
    );
}

#[tokio::test]
async fn a_failure_after_the_replacement_started_is_never_settled_as_declined() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-late");
    let task = link_task(&db, "hs-late");
    let row = HarnessSessionRow {
        mission_id: Some(task),
        ..row
    };
    // Only the move's own task comment fails, after the replacement is up.
    db.with_conn(|c| {
        c.execute_batch(
            "CREATE TRIGGER no_move_comment BEFORE INSERT ON task_comments
             WHEN NEW.body LIKE 'HQ moved this work%'
             BEGIN SELECT RAISE(ABORT, 'comments are down'); END",
        )?;
        Ok(())
    })
    .unwrap();
    let (_dir, host) = scripted(0, 0);
    let host: Host = Arc::new(host);

    let out = attempt(&db, &config(), &row, &auth_failure(), host.clone()).await;

    assert!(matches!(out, Outcome::Pending(_)), "{out:?}");
    let nonce = failover_attempts::nonce_for("hs-late");
    let replacement = db
        .with_conn(|c| failover_attempts::landed_replacement(c, &nonce))
        .unwrap()
        .expect("the replacement exists");
    assert_eq!(
        attempt_status(&db, "hs-late").status,
        failover_attempts::STARTED,
        "not declined: the next pass can still finish it"
    );
    assert!(
        !kinds(&db, "hs-late").contains(&EVENT_TO.to_string())
            && !kinds(&db, &replacement).contains(&EVENT_FROM.to_string()),
        "nothing of the move is half written"
    );

    db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER no_move_comment")?))
        .unwrap();
    let out = attempt(&db, &config(), &row, &auth_failure(), host).await;
    let Outcome::Moved(moved) = out else {
        panic!("not finished: {out:?}");
    };
    assert_eq!(moved.session, replacement, "the same session, not a second");
    assert_eq!(
        attempt_status(&db, "hs-late").status,
        failover_attempts::MOVED
    );
}

const AUTH: &str = "Invalid API key · Please run /login\n";

#[tokio::test]
async fn a_move_stores_the_whole_routing_choice_on_both_sessions() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-route");
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("{out:?}");
    };
    assert_eq!(moved.routing["harness"], "codex");
    assert!(
        moved.routing["reason"]
            .as_str()
            .is_some_and(|r| !r.is_empty())
    );
    let skipped = moved.routing["skipped"].as_array().unwrap();
    assert!(
        skipped
            .iter()
            .any(|s| s["harness"] == "claude-code" && s["why"].as_str().is_some()),
        "{skipped:?}"
    );
    let detail = |id: &str, kind: &str| -> Value {
        let id = id.to_string();
        let events = db
            .with_conn(move |c| registry::list_events(c, &id, 500))
            .unwrap();
        let e = events.iter().find(|e| e.kind == kind).unwrap();
        serde_json::from_str(e.detail.as_deref().unwrap()).unwrap()
    };
    assert_eq!(detail(&moved.session, EVENT_FROM)["routing"], moved.routing);
    assert_eq!(detail("hs-route", EVENT_TO)["routing"], moved.routing);
}

#[tokio::test]
async fn the_task_comment_names_the_choice_and_what_was_passed_over() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-comment");
    let task = db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'W')",
                [],
            )?;
            let t = hq_db::tasks::create_task(
                c,
                "tk-1",
                "in-1",
                &hq_db::tasks::NewTask {
                    title: "t",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            c.execute(
                "UPDATE harness_sessions SET mission_id = ?1 WHERE id = 'hs-comment'",
                [&t.id],
            )?;
            Ok(t.id)
        })
        .unwrap();
    let row = db
        .with_conn(|c| registry::get(c, &row.id))
        .unwrap()
        .unwrap();
    let mut cfg = config();
    cfg.agent_host.routing.code.push("antigravity".into());
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["cursor".to_string()],
    )
    .await;
    assert!(matches!(out, Outcome::Moved(_)), "{out:?}");
    let comments = db
        .with_conn(|c| hq_db::tasks::list_comments(c, &task))
        .unwrap();
    let text = comments.iter().map(|c| c.body.clone()).collect::<String>();
    assert!(text.contains("Routing: codex"), "{text}");
    assert!(text.contains("cursor (left out by the caller)"), "{text}");
}

#[tokio::test]
async fn exclude_only_narrows_the_choice() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-excl");
    let mut cfg = config();
    cfg.agent_host.routing.code.push("antigravity".into());
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["codex".to_string()],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("{out:?}");
    };
    assert_eq!(moved.harness, "cursor", "codex is left out, not preferred");
    assert!(
        moved.routing["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["harness"] == "codex" && s["why"] == "left out by the caller")
    );
}

#[tokio::test]
async fn exclude_cannot_pin_a_single_remaining_healthy_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-pin");
    let (_dir, host) = scripted(0, 0);
    // Routing has claude-code (failed), codex, cursor. Excluding codex leaves only cursor forced.
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["codex".to_string()],
    )
    .await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("single forced lane")),
        "{out:?}"
    );
    assert_eq!(status_of(&db, "hs-pin"), registry::STATUS_RUNNING);

    // Same guard with 4 lanes when 2 of 3 healthy lanes are excluded.
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-pin4");
    let mut cfg = config();
    cfg.agent_host.routing.code.push("antigravity".into());
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["codex".to_string(), "antigravity".to_string()],
    )
    .await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("single forced lane")),
        "{out:?}"
    );
}

#[tokio::test]
async fn exclude_matching_is_case_insensitive_and_resolves_aliases() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-case");
    let mut cfg = HqConfig::default();
    cfg.agent_host.routing.code = vec![
        "claude-code".into(),
        "codex".into(),
        "cursor".into(),
        "antigravity".into(),
    ];
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["  CoDeX  ".to_string()],
    )
    .await;
    let Outcome::Moved(moved) = out else {
        panic!("{out:?}");
    };
    assert_eq!(moved.harness, "cursor");
    assert!(
        moved.routing["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["harness"] == "codex" && s["why"] == "left out by the caller"),
        "{:?}",
        moved.routing
    );

    // Mixed-case alias "AGY" resolves to "antigravity" and triggers the single-forced-lane guard.
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-alias");
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &cfg,
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["CODEX".to_string(), "AGY".to_string()],
    )
    .await;
    assert!(
        matches!(out, Outcome::Declined(ref w) if w.contains("single forced lane")),
        "{out:?}"
    );
}

#[tokio::test]
async fn raw_cli_error_mentioning_limit_is_never_persisted_or_echoed() {
    assert_eq!(
        limit_reason("stderr: secret_token=abc123 exceeded memory limit"),
        None
    );
    assert_eq!(
        limit_reason("cli error: budget flag missing for /Users/example/path"),
        None
    );
    assert!(
        limit_reason("2 sessions outside a team are already active (at most 1, agent_host.spawn_limits.max_live_sessions)")
            .is_some()
    );

    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-rawerr");
    let task = link_task(&db, "hs-rawerr");
    let row = HarnessSessionRow {
        mission_id: Some(task.clone()),
        ..row
    };
    let dir = tempfile::tempdir().unwrap();
    let sentinel = "SECRET_CLI_STDERR_TOKEN_999";
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *\"worktree status\"*) printf '%s' '{}' ;;\n  *\"workspace close\"*) printf '%s' '{OK}' ;;\n  *\"workspace create\"*) echo '{sentinel}: exceeded memory limit and budget' >&2; exit 1 ;;\n  *) exit 2 ;;\nesac\n",
        status(0, 0)
    );
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host = ScriptedHost::new(path).without_binary_preflight();

    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        SIGN_IN,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::NoLane { why, routing } = out else {
        panic!("expected NoLane: {out:?}");
    };
    assert!(!why.contains(sentinel), "raw stderr leaked in why: {why}");
    let routing_str = routing.to_string();
    assert!(
        !routing_str.contains(sentinel),
        "raw stderr leaked in routing: {routing_str}"
    );
    let events = db
        .with_conn(|c| registry::list_events(c, "hs-rawerr", 100))
        .unwrap();
    for ev in &events {
        let d = ev.detail.as_deref().unwrap_or_default();
        assert!(
            !d.contains(sentinel),
            "raw stderr leaked in event {}: {d}",
            ev.kind
        );
    }
    let comments = db
        .with_conn(|c| hq_db::tasks::list_comments(c, &task))
        .unwrap();
    for c in &comments {
        assert!(
            !c.body.contains(sentinel),
            "raw stderr leaked in task comment: {}",
            c.body
        );
    }
}

#[test]
fn already_moved_finds_move_behind_more_than_500_later_events() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-busy");
    db.with_conn(|c| {
        registry::record_event(
            c,
            "hs-busy",
            EVENT_TO,
            "hq",
            Some(
                &json!({"to": "hs-next", "harness_to": "codex", "routing": {"harness": "codex"}})
                    .to_string(),
            ),
        )?;
        for i in 0..520 {
            registry::record_event(c, "hs-busy", "heartbeat", "hq", Some(&format!("{i}")))?;
        }
        Ok(())
    })
    .unwrap();
    let moved =
        already_moved(&db, &row).expect("move event must not be hidden by 520 later events");
    assert_eq!(moved.session, "hs-next");
    assert_eq!(moved.harness, "codex");
}

#[tokio::test]
async fn an_unknown_exclude_name_changes_nothing() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-unk");
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["nope".to_string()],
    )
    .await;
    assert!(matches!(out, Outcome::Moved(m) if m.harness == "codex"));
}

#[tokio::test]
async fn a_decline_lists_every_rejected_lane() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-none");
    let (_dir, host) = scripted(0, 0);
    let out = attempt_from_driver(
        &db,
        &config(),
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &["codex".to_string(), "cursor".to_string()],
    )
    .await;
    let Outcome::NoLane { why, routing } = out else {
        panic!("{out:?}");
    };
    assert!(why.contains("codex") && why.contains("cursor"), "{why}");
    assert!(routing["harness"].is_null());
    let names: Vec<&str> = routing["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["harness"].as_str())
        .collect();
    for lane in ["claude-code", "codex", "cursor"] {
        assert!(names.contains(&lane), "{lane} missing from {names:?}");
    }
}

#[tokio::test]
async fn failing_over_an_already_moved_session_returns_its_replacement() {
    let db = Arc::new(Database::open_memory().unwrap());
    let row = failed_session(&db, "hs-twice");
    let (_dir, host) = scripted(0, 0);
    let Outcome::Moved(first) = attempt_from_driver(
        &db,
        &config(),
        &row,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await
    else {
        panic!("first move");
    };
    let old = db
        .with_conn(|c| registry::get(c, "hs-twice"))
        .unwrap()
        .unwrap();
    let (_dir, host) = scripted(0, 0);
    let again = attempt_from_driver(
        &db,
        &config(),
        &old,
        AUTH,
        &driver_chat(),
        Arc::new(host),
        &[],
    )
    .await;
    let Outcome::AlreadyMoved(m) = again else {
        panic!("{again:?}");
    };
    assert_eq!(m.session, first.session);
    assert_eq!(m.harness, first.harness);
    assert_eq!(m.routing, first.routing);
    // Another chat does not learn where a session went.
    let mut other = driver_chat();
    other.thread = "someone-else".into();
    let (_dir, host) = scripted(0, 0);
    let denied = attempt_from_driver(&db, &config(), &old, AUTH, &other, Arc::new(host), &[]).await;
    assert!(matches!(denied, Outcome::Declined(_)), "{denied:?}");
}
