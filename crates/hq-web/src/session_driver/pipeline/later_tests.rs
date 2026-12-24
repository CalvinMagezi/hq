//! A step that finds no agent or no computer waits, and only a wait past its day parks the task.

use super::tests::*;
use super::*;

const NO_AGENT: &str = "no agent can take review work right now: claude-code (its week is spent).";
const ASLEEP: &str = "host 'laptop' unreachable: timed out";

fn refuse(ops: &FakeOps, with: Option<&str>) {
    *ops.spawn_error.lock().unwrap() = with.map(String::from);
}

fn world_with(refusal: Option<&str>) -> (Arc<hq_db::Database>, FakeOps, Task) {
    let db = bare_world();
    grant_repo(&db);
    let ops = granted_ops(&db);
    refuse(&ops, refusal);
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    (db, ops, task)
}

#[tokio::test]
async fn a_review_nobody_can_run_now_waits_and_starts_by_itself() {
    for refusal in [NO_AGENT, ASLEEP] {
        let (db, ops, task) = world_with(Some(refusal));
        let step = |now: i64, reason: &'static str| {
            let (db, ops, task) = (db.clone(), &ops, &task);
            async move {
                route(
                    &ctx_at(&db, ops, now),
                    &row(&db, "hs-b"),
                    Some(task),
                    reason,
                )
                .await
                .unwrap()
            }
        };
        let out = step(NOW, settle::WAKE_REPORTED_DONE).await;
        assert!(out.deferred && out.notices.is_empty(), "{out:?}");
        assert!(
            out.digest.len() == 1 && out.digest[0].contains("waits"),
            "{out:?}"
        );
        assert_ne!(status_of(&db, &task), t::STATUS_BLOCKED);
        assert_eq!(
            row(&db, "hs-b").pm_wake.as_deref(),
            Some(later::WAKE_STEP_RETRY)
        );
        assert!(ops.stopped().is_empty(), "the builder is left as it is");
        // Still nobody: tried again, not said again.
        let again = step(NOW + 400, later::WAKE_STEP_RETRY).await;
        assert!(again.deferred && again.digest.is_empty(), "{again:?}");
        assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 2);
        // Somebody at last: the review starts once.
        refuse(&ops, None);
        let last = step(NOW + 450, later::WAKE_STEP_RETRY).await;
        assert!(
            !last.deferred && last.digest[0].contains("review started"),
            "{last:?}"
        );
        assert!(has_event(&db, "hs-b", EVENT_REVIEW_STARTED));
    }
}

#[tokio::test]
async fn a_wait_that_outlasts_its_day_parks_the_task_and_a_real_fault_parks_at_once() {
    let (db, ops, task) = world_with(Some(NO_AGENT));
    let r = row(&db, "hs-b");
    route(
        &ctx(&db, &ops, 3),
        &r,
        Some(&task),
        settle::WAKE_REPORTED_DONE,
    )
    .await;
    // The repository grant of these tests is short: give the late look one that still holds.
    let late = NOW + later::WAIT_SECS + 1;
    let allowed = [ORIGIN.to_string()];
    let at = Ctx {
        allowed_repos: &allowed,
        ..ctx_at(&db, &ops, late)
    };
    let out = route(&at, &r, Some(&task), later::WAKE_STEP_RETRY)
        .await
        .unwrap();
    assert!(
        !out.deferred && out.notices[0].contains("could not start"),
        "{out:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);

    let (db, ops, task) = world_with(Some("no such folder"));
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        settle::WAKE_REPORTED_DONE,
    )
    .await
    .unwrap();
    assert!(
        !out.deferred && out.notices[0].contains("no such folder"),
        "{out:?}"
    );
    assert_eq!(status_of(&db, &task), t::STATUS_BLOCKED);
}

#[tokio::test]
async fn a_wait_ends_quietly_when_drive_goes_off_or_the_task_is_done_meanwhile() {
    let (db, ops, task) = world_with(Some(NO_AGENT));
    let begin = || async {
        route(
            &ctx(&db, &ops, 3),
            &row(&db, "hs-b"),
            Some(&task),
            settle::WAKE_REPORTED_DONE,
        )
        .await
    };
    begin().await;
    refuse(&ops, None);
    db.with_conn(|c| registry::set_drive(c, "hs-b", false))
        .unwrap();
    let retry = |task: Task| {
        let (db, ops) = (db.clone(), &ops);
        async move {
            route(
                &ctx_at(&db, ops, NOW + 400),
                &row(&db, "hs-b"),
                Some(&task),
                later::WAKE_STEP_RETRY,
            )
            .await
            .unwrap()
        }
    };
    let out = retry(task.clone()).await;
    assert!(out.digest.is_empty() && !out.deferred, "{out:?}");
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1, "nothing was started");

    db.with_conn(|c| registry::set_drive(c, "hs-b", true))
        .unwrap();
    let done = Task {
        status: t::STATUS_COMPLETE.to_string(),
        ..task.clone()
    };
    let out = retry(done).await;
    assert!(out.digest.is_empty() && !out.deferred, "{out:?}");
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1, "nothing was started");
}

#[tokio::test]
async fn a_fix_nobody_can_run_now_waits_without_using_up_a_round() {
    let (db, ops, task) = world_with(None);
    route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        settle::WAKE_REPORTED_DONE,
    )
    .await;
    let reviewer = event_detail(&db, "hs-b", EVENT_REVIEW_STARTED).unwrap();
    file_verdict(&db, &reviewer, &fail());
    refuse(&ops, Some(NO_AGENT));
    let step = |now: i64, reason: &'static str| {
        let (db, ops, task, reviewer) = (db.clone(), &ops, &task, reviewer.clone());
        async move {
            route(
                &ctx_at(&db, ops, now),
                &row(&db, &reviewer),
                Some(task),
                reason,
            )
            .await
            .unwrap()
        }
    };
    for now in [NOW, NOW + 100, NOW + 200] {
        let out = step(now, settle::WAKE_REVIEW_REPORTED).await;
        assert!(out.deferred && out.notices.is_empty(), "{out:?}");
        assert_eq!(auto_fix_rounds::count(&db, &round_key(&task)).unwrap(), 0);
        assert!(!has_event(&db, &reviewer, EVENT_SETTLED));
    }
    refuse(&ops, None);
    let out = step(NOW + 400, later::WAKE_STEP_RETRY).await;
    assert!(out.digest[0].contains("fix round 1"), "{out:?}");
    assert_eq!(auto_fix_rounds::count(&db, &round_key(&task)).unwrap(), 1);
    assert!(has_event(&db, &reviewer, EVENT_SETTLED));
}

#[tokio::test]
async fn a_verdict_that_lands_while_the_computer_sleeps_is_acted_on_when_it_wakes() {
    let (db, mut ops, task) = world_with(None);
    route(
        &ctx(&db, &ops, 3),
        &row(&db, "hs-b"),
        Some(&task),
        settle::WAKE_REPORTED_DONE,
    )
    .await;
    let reviewer = event_detail(&db, "hs-b", EVENT_REVIEW_STARTED).unwrap();
    file_verdict(&db, &reviewer, &pass());
    let origin = ops.origin.take();
    let out = route(
        &ctx(&db, &ops, 3),
        &row(&db, &reviewer),
        Some(&task),
        settle::WAKE_REVIEW_REPORTED,
    )
    .await
    .unwrap();
    assert!(
        out.deferred && out.digest[0].contains("out of reach"),
        "{out:?}"
    );
    assert!(!has_event(&db, &reviewer, EVENT_SETTLED));
    ops.origin = origin;
    let out = route(
        &ctx_at(&db, &ops, NOW + 400),
        &row(&db, &reviewer),
        Some(&task),
        later::WAKE_STEP_RETRY,
    )
    .await
    .unwrap();
    assert!(out.digest[0].contains(PR_URL), "{out:?}");
    assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
}
