use super::*;
use hq_db::Database;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use std::sync::Mutex as StdMutex;

const THREAD: &str = "thread-1";
const FOLDER: &str = "/Users/example/repo";
const BRANCH: &str = "hq/feature";
const HEAD: &str = "abc123";
const PR_URL: &str = "https://github.com/example/repo/pull/7";
const NOW: i64 = 1_000;

fn pass() -> String {
    r#"{"criteria":[{"text":"works","result":"pass"}],"summary":"ok"}"#.to_string()
}

fn fail() -> String {
    r#"{"criteria":[{"text":"has tests","result":"fail","note":"none added"}]}"#.to_string()
}

#[derive(Default)]
struct FakeOps {
    calls: StdMutex<Vec<(String, Value)>>,
    stops: StdMutex<Vec<String>>,
    next_id: StdMutex<u32>,
    /// What `harness_session_publish` answers.
    publish: StdMutex<Option<Value>>,
    fail_spawn: bool,
    db: Option<Arc<Database>>,
}

impl FakeOps {
    fn calls_to(&self, tool: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _)| t == tool)
            .map(|(_, a)| a.clone())
            .collect()
    }
    fn stopped(&self) -> Vec<String> {
        self.stops.lock().unwrap().clone()
    }
}

#[async_trait]
impl Ops for FakeOps {
    async fn call(&self, tool: &str, args: Value) -> anyhow::Result<Value> {
        self.calls
            .lock()
            .unwrap()
            .push((tool.to_string(), args.clone()));
        if tool == PUBLISH_TOOL {
            return Ok(self
                .publish
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| json!({"status": "published", "url": PR_URL})));
        }
        if self.fail_spawn {
            anyhow::bail!("no host");
        }
        let id = {
            let mut n = self.next_id.lock().unwrap();
            *n += 1;
            format!("hs-new{n}")
        };
        if let Some(db) = &self.db {
            let purpose = args["purpose"].as_str().unwrap_or("code").to_string();
            insert_session(db, &id, &purpose, args["task_id"].as_str());
        }
        Ok(json!({"session_id": id}))
    }
    async fn stop(&self, session: &str) -> anyhow::Result<()> {
        self.stops.lock().unwrap().push(session.to_string());
        Ok(())
    }
}

fn insert_session(db: &Database, id: &str, purpose: &str, mission: Option<&str>) {
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id,
                harness: "claude-code",
                label: "",
                cwd: FOLDER,
                mission_id: mission,
                placement: Placement {
                    host: "laptop",
                    agent_name: id,
                    workspace_id: id,
                    pane_id: id,
                },
                purpose: Some(purpose),
            },
        )
    })
    .unwrap();
}

fn new_task(db: &Database, id: &str, title: &str) -> Task {
    db.with_conn(|c| {
        t::create_task(
            c,
            id,
            "in-1",
            &t::NewTask {
                title,
                description: "criteria",
                priority: None,
                due_date: None,
                start_date: None,
                parent_task_id: None,
                tags: &[],
                assignees: &[],
                created_by: "test",
                external_id: None,
                estimate_minutes: None,
                long_horizon: false,
            },
        )
    })
    .unwrap()
}

fn world() -> (Arc<Database>, CardRow) {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        t::create_space(c, "sp-1", "Space", "space")?;
        t::create_initiative(c, "in-1", "sp-1", None, "Init", "init", "T")?;
        Ok(())
    })
    .unwrap();
    let card = job_cards::create(
        &db,
        &format!("web:{THREAD}"),
        (FOLDER, "laptop", "example/repo", BRANCH),
        (3600, 4),
        NOW,
    )
    .unwrap();
    (db, card)
}

fn grant_repo(db: &Database) {
    hq_db::sandbox_grants::add_rule(
        db,
        &format!("{}example/repo", hq_db::sandbox_grants::REPO_SCOPE),
        "egress",
        "registry.npmjs.org:443",
        "standing grant",
        NOW,
        Some(NOW + 500),
    )
    .unwrap();
}

fn ctx<'a>(db: &'a Database, ops: &'a FakeOps, cap: i64) -> Ctx<'a> {
    Ctx {
        db,
        ops,
        thread: THREAD,
        now: NOW,
        cap,
    }
}

fn row(db: &Database, id: &str) -> HarnessSessionRow {
    db.with_conn(|c| registry::get(c, id)).unwrap().unwrap()
}

/// A driven builder on `task` that committed `HEAD` on the branch and has a done report.
fn builder(db: &Database, id: &str, task: &Task) {
    if db.with_conn(|c| registry::get(c, id)).unwrap().is_none() {
        insert_session(db, id, "code", Some(&task.display_id));
    }
    db.with_conn(|c| {
        registry::set_owner(c, id, Some(THREAD))?;
        registry::set_drive(c, id, true)?;
        session_checkouts::record(
            c,
            &session_checkouts::NewCheckout {
                session_id: id,
                folder: FOLDER,
                worktree: Some("/Users/example/wt"),
                repo: Some(FOLDER),
                branch: Some(BRANCH),
                detached: None,
                owns: &[],
                head: Some(HEAD),
            },
        )?;
        settle::store_done_report(
            c,
            id,
            &settle::DoneReport {
                summary: "added the thing".into(),
                artifacts: vec![],
            },
        )?;
        Ok(())
    })
    .unwrap();
}

fn status_of(db: &Database, task: &Task) -> String {
    db.with_conn(|c| t::get_task(c, &task.id))
        .unwrap()
        .unwrap()
        .status
}

/// Builder -> reviewer, as `builder_done` leaves them.
async fn reviewing(db: &Arc<Database>, card: &CardRow, ops: &FakeOps) -> (Task, String) {
    let task = new_task(db, "tk-1", "Add thing");
    builder(db, "hs-b", &task);
    let out = builder_done(&ctx(db, ops, 3), &row(db, "hs-b"), &task, card).await;
    assert!(out.notices.is_empty(), "{out:?}");
    let reviewer = event_detail(db, "hs-b", EVENT_REVIEW_STARTED).unwrap();
    (task, reviewer)
}

fn file_verdict(db: &Database, reviewer: &str, verdict: &str) {
    db.with_conn(|c| {
        settle::store_review_verdict(c, reviewer, verdict)?;
        registry::set_wake(c, reviewer, settle::WAKE_REVIEW_REPORTED)
    })
    .unwrap();
}

#[test]
fn a_verdict_is_approved_only_when_every_criterion_passes() {
    assert_eq!(parse_verdict(&pass()), Verdict::Approved);
    assert!(
        matches!(parse_verdict(&fail()), Verdict::ChangesNeeded(f) if f.contains("none added"))
    );
    let unclear = r#"{"criteria":[{"text":"a","result":"pass"},{"text":"b","result":"unclear"}]}"#;
    assert!(matches!(parse_verdict(unclear), Verdict::ChangesNeeded(_)));
    let flag = r#"{"criteria":[{"text":"a","result":"pass"}],"flags_addressed":[{"kind":"x","justified":false}]}"#;
    assert!(matches!(parse_verdict(flag), Verdict::ChangesNeeded(_)));
    for bad in ["not json", r#"{"criteria":[]}"#, "{}"] {
        assert!(
            matches!(parse_verdict(bad), Verdict::ChangesNeeded(_)),
            "{bad}"
        );
    }
}

#[test]
fn the_state_machine_fixes_twice_then_parks() {
    let changes = Verdict::ChangesNeeded("x".into());
    assert_eq!(step(Some(&Verdict::Approved), 0), Action::Publish);
    assert_eq!(step(Some(&Verdict::Approved), 2), Action::Publish);
    assert_eq!(step(Some(&changes), 0), Action::Fix { round: 1 });
    assert_eq!(step(Some(&changes), 1), Action::Fix { round: 2 });
    assert_eq!(step(Some(&changes), 2), Action::Park);
    assert_eq!(step(None, 2), Action::Park);
}

#[test]
fn pr_addresses_are_read() {
    assert_eq!(parse_pr_url(PR_URL), Some(("example/repo".to_string(), 7)));
    assert_eq!(
        parse_pr_url("https://github.com/example/repo/issues/7"),
        None
    );
}

#[tokio::test]
async fn a_finished_builder_gets_one_detached_review_and_keeps_its_worktree() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["purpose"], "review");
    assert_eq!(spawns[0]["worktree"]["detached"], HEAD);
    assert_eq!(spawns[0]["task_id"], task.display_id);
    assert!(ops.stopped().is_empty(), "the builder keeps its worktree");
    assert!(has_event(&db, &reviewer, EVENT_REVIEWER));
    // A second pass over the same wake starts nothing.
    let again = builder_done(&ctx(&db, &ops, 3), &row(&db, "hs-b"), &task, &card).await;
    assert!(again.digest.is_empty());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn an_approved_review_publishes_watches_and_stops_at_ready_for_review() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &pass());
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&card),
    )
    .await;
    let published = ops.calls_to(PUBLISH_TOOL);
    assert_eq!(published.len(), 1);
    assert_eq!(published[0][CALLER_SESSION_ARG], "hs-b");
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
    let watches = pr_watches::watching(&db).unwrap();
    assert_eq!(watches.len(), 1);
    assert_eq!(watches[0].prs[0].number, 7);
    assert_eq!(watches[0].owner_thread.as_deref(), Some(THREAD));
    assert_eq!(ops.stopped(), ["hs-b"]);
    assert!(out.freed && out.notices.is_empty());
    assert!(out.digest[0].contains(PR_URL));
    // Settled once: the same wake again does nothing.
    let again = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&card),
    )
    .await;
    assert!(again.digest.is_empty() && !again.freed);
    assert_eq!(ops.calls_to(PUBLISH_TOOL).len(), 1);
}

#[tokio::test]
async fn changes_needed_starts_a_fix_on_the_card_branch_for_two_rounds_then_parks() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, mut reviewer) = reviewing(&db, &card, &ops).await;
    let mut builder_id = "hs-b".to_string();
    for round in 1..=MAX_FIX_ROUNDS {
        file_verdict(&db, &reviewer, &fail());
        let out = review_reported(
            &ctx(&db, &ops, 3),
            &row(&db, &reviewer),
            Some(&task),
            Some(&card),
        )
        .await;
        assert!(out.notices.is_empty(), "round {round}: {out:?}");
        let fixes = ops.calls_to(SPAWN_TOOL);
        let fix = fixes.last().unwrap();
        assert_eq!(fix["job_card"], true);
        assert_eq!(fix[SCOPE_ARG], format!("web:{THREAD}"));
        assert_eq!(fix["purpose"], "code");
        assert!(
            ops.stopped().contains(&builder_id),
            "the branch is released first"
        );
        // The fix reports done and gets reviewed again.
        builder_id = event_detail_of_fix(&db, round);
        builder(&db, &builder_id, &task);
        builder_done(&ctx(&db, &ops, 3), &row(&db, &builder_id), &task, &card).await;
        reviewer = event_detail(&db, &builder_id, EVENT_REVIEW_STARTED).unwrap();
    }
    assert_eq!(
        auto_fix_rounds::count(&db, &round_key(&task)).unwrap(),
        MAX_FIX_ROUNDS
    );
    file_verdict(&db, &reviewer, &fail());
    let spawns_before = ops.calls_to(SPAWN_TOOL).len();
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&card),
    )
    .await;
    assert_eq!(
        ops.calls_to(SPAWN_TOOL).len(),
        spawns_before,
        "round 3 starts nothing"
    );
    assert_eq!(out.notices.len(), 1);
    assert!(out.notices[0].contains("Needs you"));
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
}

/// The session a fix round started, found by its marker event.
fn event_detail_of_fix(db: &Database, round: u32) -> String {
    let rows = db
        .with_conn(|c| registry::list_for_thread(c, THREAD))
        .unwrap();
    rows.into_iter()
        .find(|r| event_detail(db, &r.id, EVENT_FIX).as_deref() == Some(&round.to_string()))
        .expect("a fix session")
        .id
}

#[tokio::test]
async fn a_push_waiting_for_the_owner_parks_instead_of_succeeding() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        publish: StdMutex::new(Some(
            json!({"status": "pending_owner_approval", "message": "Waiting on you."}),
        )),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &pass());
    let out = review_reported(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        Some(&card),
    )
    .await;
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
    assert!(out.notices[0].contains("Waiting on you"));
    assert!(pr_watches::watching(&db).unwrap().is_empty());
}

#[tokio::test]
async fn a_reviewer_is_closed_at_once_even_when_no_pipeline_owns_it() {
    let (db, _card) = world();
    let ops = FakeOps::default();
    insert_session(&db, "hs-r", "review", None);
    db.with_conn(|c| registry::set_owner(c, "hs-r", Some(THREAD)))
        .unwrap();
    file_verdict(&db, "hs-r", &pass());
    let handled = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-r"),
        None,
        settle::WAKE_REVIEW_REPORTED,
    )
    .await;
    assert!(
        handled.is_none(),
        "a plain reviewer's verdict still reaches HQ"
    );
    assert_eq!(ops.stopped(), ["hs-r"], "closed without the idle grace");
    // And the wake that report_review leaves is one the driver picks up.
    let due = db
        .with_conn(|c| registry::list_due_for_driver(c, 5))
        .unwrap();
    assert!(due.iter().any(|r| r.id == "hs-r"));
}

#[tokio::test]
async fn a_pipeline_reviewer_is_closed_and_acted_on_in_one_step() {
    let (db, card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let (task, reviewer) = reviewing(&db, &card, &ops).await;
    file_verdict(&db, &reviewer, &pass());
    let r = row(&db, &reviewer);
    let out = route(
        &ctx(&db, &ops, 3),
        &r,
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await;
    assert!(out.is_some());
    assert!(ops.stopped().contains(&reviewer));
    // A late "finished" wake on the closed reviewer is swallowed, not echoed to the chat.
    let late = route(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        "finished",
    )
    .await;
    assert!(late.is_some_and(|o| o.digest.is_empty()));
}

#[test]
fn a_freed_slot_respects_the_cap_and_skips_blocked_and_waiting_tasks() {
    let (db, _card) = world();
    let a = new_task(&db, "tk-a", "ready");
    let blocked = new_task(&db, "tk-b", "blocked");
    let waiting = new_task(&db, "tk-c", "waiting on a");
    db.with_conn(|c| {
        t::update_task(
            c,
            &blocked.id,
            &t::TaskPatch {
                status: Some(t::STATUS_BLOCKED.into()),
                blocked_reason: Some(Some("stuck".into())),
                ..t::TaskPatch::default()
            },
            None,
        )?;
        t::add_dependency(c, &waiting.id, &a.id, "test")
    })
    .unwrap();
    let ready: Vec<String> = slots::ready_tasks(&db, "in-1", 10)
        .into_iter()
        .map(|t| t.display_id)
        .collect();
    assert_eq!(ready, std::slice::from_ref(&a.display_id));
}

#[tokio::test]
async fn refill_starts_only_as_many_tasks_as_there_are_free_slots() {
    let (db, card) = world();
    for n in 0..3 {
        new_task(&db, &format!("tk-{n}"), &format!("task {n}"));
    }
    grant_repo(&db);
    insert_session(&db, "hs-busy", "code", None);
    db.with_conn(|c| {
        registry::set_owner(c, "hs-busy", Some(THREAD))?;
        registry::set_drive(c, "hs-busy", true)
    })
    .unwrap();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    // Cap 2 with one driven session running leaves one slot.
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 2), &card, "in-1").await;
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(lines.len(), 1);
    // The task gets a branch of its own, never the card's branch whose PR is under review.
    let branch = spawns[0]["worktree"]["branch"].as_str().unwrap();
    assert!(
        branch.starts_with("hq/") && branch != card.branch,
        "{branch}"
    );
    assert!(spawns[0].get("job_card").is_none());
    // At the cap nothing more starts.
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 2), &card, "in-1").await;
    assert!(lines.is_empty());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn refill_without_a_repository_grant_starts_nothing_and_says_so() {
    let (db, card) = world();
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps::default();
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    assert!(lines[0].contains("repository grant"), "{lines:?}");
}

#[tokio::test]
async fn a_finished_turn_after_report_done_starts_the_review_but_one_without_a_report_does_not() {
    let (db, _card) = world();
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    // No report: a finished turn is work in progress, left to the ordinary flow.
    insert_session(&db, "hs-w", "code", Some(&task.display_id));
    db.with_conn(|c| {
        registry::set_owner(c, "hs-w", Some(THREAD))?;
        registry::set_drive(c, "hs-w", true)
    })
    .unwrap();
    let working = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-w"),
        Some(&task),
        WAKE_FINISHED,
    )
    .await;
    assert!(working.is_none());
    for wake in [WAKE_FINISHED, settle::WAKE_FINISH_PING] {
        let out = route(&ctx(&db, &ops, 3), &row(&db, "hs-b"), Some(&task), wake).await;
        assert!(out.is_some(), "{wake}");
    }
    assert_eq!(
        ops.calls_to(SPAWN_TOOL).len(),
        1,
        "one review however many wakes"
    );
}

#[tokio::test]
async fn a_start_that_fails_is_named_and_skipped() {
    let (db, card) = world();
    grant_repo(&db);
    new_task(&db, "tk-0", "task 0");
    let ops = FakeOps {
        fail_spawn: true,
        ..FakeOps::default()
    };
    let lines = slots::refill_from_queue(&ctx(&db, &ops, 3), &card, "in-1").await;
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("Could not start"));
}

#[test]
fn the_digest_is_one_message_per_chat() {
    queue_digest("t-a", vec!["one".into(), "two".into()]);
    queue_digest("t-b", vec!["three".into()]);
    let queued = std::mem::take(&mut *DIGEST.lock().unwrap());
    assert_eq!(queued.iter().filter(|(t, _)| t == "t-a").count(), 2);
    assert_eq!(queued.len(), 3);
}
