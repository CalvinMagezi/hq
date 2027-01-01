use super::super::tests::*;
use super::*;
use hq_db::Database;
use hq_tools::agent_host::WorktreeStatus;

const ASK: &str = "Add a CSV export, review it, push it and open the pull request";

#[test]
fn only_words_about_the_work_ask_for_a_review() {
    for yes in [
        ASK,
        "build the export and have it reviewed",
        "fix the login bug then review it before you push",
        "get the change reviewed by another agent",
        "do the migration, with a code review",
        "build it and review",
        "review and push the PR",
        "I want a reviewer on this",
        "please get a review first",
    ] {
        assert_eq!(wants_review(yes), Some(true), "{yes}");
    }
    for no in [
        "add the export, no review needed",
        "don\u{2019}t review it, just push",
        "push it without a review",
        "skip the review this time",
        "I'll review it myself",
        "let me review the diff",
    ] {
        assert_eq!(wants_review(no), Some(false), "{no}");
    }
    for silent in [
        "review my inbox",
        "review the emails from Monday",
        "have you reviewed my calendar?",
        "leave it ready for my review",
        "mark it ready for review",
        "add the export",
    ] {
        assert_eq!(wants_review(silent), None, "{silent}");
    }
}

/// A chat, and a helper with its work committed on a branch no card or grant covers.
fn setup(said: &[&str]) -> (Arc<Database>, Task) {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        t::create_space(c, "sp-1", "Space", "space")?;
        t::create_initiative(c, "in-1", "sp-1", None, "Init", "init", "T")?;
        c.execute(
            "INSERT INTO chat_threads (thread_id, title, created_at, updated_at)
             VALUES (?1, 'chat', datetime('now'), datetime('now'))",
            [THREAD],
        )?;
        Ok(())
    })
    .unwrap();
    for words in said {
        say(&db, words);
    }
    let task = new_task(&db, "tk-1", "Add the export");
    builder(&db, "hs-b", &task);
    (db, task)
}

fn say(db: &Database, words: &str) {
    db.with_conn(|c| hq_db::chat::add_message_with_meta(c, THREAD, "user", words, None))
        .unwrap();
}

fn ops(db: &Arc<Database>) -> FakeOps {
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    clean(&ops, HEAD);
    ops
}

fn clean(ops: &FakeOps, head: &str) {
    worktree(ops, head, 0);
}

fn worktree(ops: &FakeOps, head: &str, changed: usize) {
    *ops.worktree.lock().unwrap() = Some(WorktreeStatus {
        branch: Some(BRANCH.into()),
        head: head.into(),
        changed,
        ahead: Some(1),
        behind: Some(0),
    });
}

async fn wake(db: &Arc<Database>, ops: &FakeOps, task: &Task, reason: &str) -> Option<Outcome> {
    route(&ctx(db, ops, 3), &row(db, "hs-b"), Some(task), reason).await
}

const DONE: &str = settle::WAKE_REPORTED_DONE;

#[tokio::test]
async fn an_asked_for_review_starts_once_and_publishes_nothing() {
    let (db, task) = setup(&[ASK]);
    let ops = ops(&db);

    let out = wake(&db, &ops, &task, DONE)
        .await
        .expect("HQ took the wake");
    assert!(out.said[0].contains("You asked for a review"), "{out:?}");
    let starts = ops.calls_to(SPAWN_TOOL);
    assert_eq!(starts.len(), 1);
    let args = &starts[0];
    assert_eq!(args["purpose"], "review");
    assert_eq!(args["worktree"]["detached"], HEAD);
    assert_eq!(args["cwd"], FOLDER);
    assert!(args["prompt"].as_str().unwrap().contains(ASK), "{args}");
    assert!(args.get("job_card").is_none() && args.get("sandbox").is_none());

    // The same work again, however the wake arrives, starts nothing.
    for reason in [DONE, settle::WAKE_FINISH_PING, WAKE_FINISHED] {
        assert!(wake(&db, &ops, &task, reason).await.is_none(), "{reason}");
    }
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);

    // The verdict goes to the chat: HQ publishes and fixes nothing by itself.
    let reviewer = "hs-new1";
    assert_eq!(reviews_for(&db, reviewer).as_deref(), Some("hs-b"));
    file_verdict(&db, reviewer, &pass());
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, reviewer),
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await;
    assert!(out.is_none(), "left for the chat: {out:?}");
    assert!(ops.calls_to(PUBLISH_TOOL).is_empty());
    assert!(advisory_due(&db, reviewer));
}

fn advisory_due(db: &Database, reviewer: &str) -> bool {
    !has_event(db, reviewer, EVENT_REVIEWER) && !has_event(db, reviewer, EVENT_ADVISORY)
}

#[tokio::test]
async fn nothing_starts_without_the_ask() {
    for said in [
        &["Add a CSV export and open the pull request"][..],
        &[ASK, "actually don't review it"][..],
        &["review my inbox"][..],
        &[][..],
    ] {
        let (db, task) = setup(said);
        let ops = ops(&db);
        assert!(wake(&db, &ops, &task, DONE).await.is_none(), "{said:?}");
        assert!(ops.calls_to(SPAWN_TOOL).is_empty(), "{said:?}");
    }
}

#[tokio::test]
async fn words_hq_wrote_never_count_as_the_ask() {
    let (db, task) = setup(&[]);
    db.with_conn(|c| {
        hq_db::chat::add_message_with_meta(
            c,
            THREAD,
            "user",
            ASK,
            Some(&json!({"source": {"kind": "hq"}})),
        )
    })
    .unwrap();
    let ops = ops(&db);
    assert!(wake(&db, &ops, &task, DONE).await.is_none());
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_short_yes_keeps_the_ask_before_it() {
    let (db, task) = setup(&[ASK, "yes go ahead"]);
    let ops = ops(&db);
    assert!(wake(&db, &ops, &task, DONE).await.is_some());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn an_earlier_ask_about_other_work_does_not_carry_over() {
    let (db, task) = setup(&[ASK, "now make a poster for the market day on Friday"]);
    let ops = ops(&db);
    assert!(wake(&db, &ops, &task, DONE).await.is_none());
}

#[tokio::test]
async fn a_helper_still_working_a_worker_or_one_the_owner_stopped_gets_none() {
    let (db, task) = setup(&[ASK]);
    let ops = ops(&db);
    db.with_conn(|c| {
        c.execute("DELETE FROM harness_session_events", [])?;
        c.execute(
            "UPDATE harness_sessions SET status = 'stopped', drive = 0",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(wake(&db, &ops, &task, DONE).await.is_none());

    let (db, task) = setup(&[ASK]);
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET parent_session_id = 'hs-lead'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(wake(&db, &ops, &task, DONE).await.is_none());

    // A blocked report or a screen to answer is not finished work.
    let (db, task) = setup(&[ASK]);
    for reason in [registry::WAKE_REPORTED_BLOCKED, "blocked", "check-in"] {
        assert!(wake(&db, &ops, &task, reason).await.is_none(), "{reason}");
    }
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_fix_is_reviewed_again_twice_and_then_left() {
    let (db, task) = setup(&[ASK]);
    let ops = ops(&db);
    for head in ["c1", "c2", "c3", "c4", "c5"] {
        clean(&ops, head);
        wake(&db, &ops, &task, DONE).await;
    }
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), MAX_ASKED_REVIEWS);
    let said = note(&db, THREAD, &row(&db, "hs-b")).unwrap();
    assert!(said.contains("as many times"), "{said}");
}

#[tokio::test]
async fn uncommitted_work_is_reviewed_where_it_is() {
    let (db, task) = setup(&[ASK]);
    let ops = ops(&db);
    worktree(&ops, HEAD, 3);
    wake(&db, &ops, &task, DONE).await.unwrap();
    let args = &ops.calls_to(SPAWN_TOOL)[0];
    assert_eq!(args["cwd"], "/Users/example/wt");
    assert!(args.get("worktree").is_none());
}

#[tokio::test]
async fn a_review_already_started_by_the_chat_is_not_doubled() {
    let (db, task) = setup(&[ASK]);
    insert_session(&db, "hs-r", "review", Some(&task.display_id));
    db.with_conn(|c| registry::set_owner(c, "hs-r", Some(THREAD)))
        .unwrap();
    let ops = ops(&db);
    assert!(wake(&db, &ops, &task, DONE).await.is_none());
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_start_that_cannot_happen_is_said_and_one_that_can_later_is_retried() {
    let (db, task) = setup(&[ASK]);
    let ops = ops(&db);
    *ops.spawn_error.lock().unwrap() = Some("the folder is refused".into());
    let out = wake(&db, &ops, &task, DONE).await.unwrap();
    assert!(out.said[0].starts_with("**Needs you:"), "{out:?}");
    assert!(
        wake(&db, &ops, &task, settle::WAKE_FINISH_PING)
            .await
            .is_none()
    );
    let said = note(&db, THREAD, &row(&db, "hs-b")).unwrap();
    assert!(said.contains("could not start one"), "{said}");

    let (db, task) = setup(&[ASK]);
    let ops = self::ops(&db);
    *ops.spawn_error.lock().unwrap() = Some("host unreachable".into());
    let out = wake(&db, &ops, &task, DONE).await.unwrap();
    assert!(out.deferred && out.said[0].contains("waits"), "{out:?}");
    *ops.spawn_error.lock().unwrap() = None;
    let out = wake(&db, &ops, &task, later::WAKE_STEP_RETRY)
        .await
        .unwrap();
    assert!(out.said[0].contains("You asked for a review"), "{out:?}");
}

#[tokio::test]
async fn a_goal_step_is_left_to_the_goals_own_check() {
    let (db, task) = setup(&[ASK]);
    db.with_conn(|c| {
        use hq_core::goal::State;
        let spec: hq_core::goal::Spec = serde_json::from_value(json!({
            "title": "Ship the export",
            "why": "People ask for it",
            "area": "experiment",
            "done": [{"text": "it exports", "check": {"kind": "count"}, "target": 1}],
            "first_steps": [{"title": "Build it", "line": 1, "skill": "code"}],
            "ends_in_days": 30,
            "review_every_days": 14,
            "helpers_at_once": 1,
            "owner_reserve_percent": 30.0,
        }))?;
        let goal = hq_db::goals::insert(c, &spec, State::Ready, None, NOW)?;
        hq_db::goals::transition(c, &goal.id, &[State::Ready], State::Active, None, NOW)?;
        hq_db::goals::add_task(c, &goal.id, &task.id, 1, "code", false, "test", NOW)?;
        Ok(())
    })
    .unwrap();
    let ops = ops(&db);
    assert!(wake(&db, &ops, &task, DONE).await.is_none());
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

/// A helper the chat started from a prompt has no task.
#[tokio::test]
async fn a_helper_with_no_task_is_reviewed_too() {
    let (db, _) = setup(&[ASK]);
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET mission_id = NULL, goal = 'add a CSV export'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let ops = ops(&db);
    let out = route(&ctx(&db, &ops, 3), &row(&db, "hs-b"), None, DONE)
        .await
        .expect("HQ took the wake");
    assert!(
        out.said[0].starts_with("add a CSV export is done"),
        "{out:?}"
    );
    let args = &ops.calls_to(SPAWN_TOOL)[0];
    assert!(args.get("task_id").is_none(), "{args}");
    assert!(
        args["prompt"]
            .as_str()
            .unwrap()
            .contains("add a CSV export")
    );
}
