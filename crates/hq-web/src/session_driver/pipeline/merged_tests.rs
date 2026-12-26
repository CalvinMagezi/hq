use super::merged::{settle, take};
use super::tests::*;
use super::*;
use hq_db::Database;
use hq_db::pr_tasks::OpenPrTask;

fn with_pr(db: &Database, task: &Task) -> OpenPrTask {
    db.with_conn(|c| {
        t::add_task_link(
            c,
            &task.id,
            t::LINK_PR,
            PR_URL,
            "branch hq/feature",
            Some(t::DIRECTION_PRODUCED),
            "hq-finish-record",
        )
    })
    .unwrap();
    OpenPrTask {
        task_id: task.id.clone(),
        pr_url: PR_URL.to_string(),
    }
}

fn ops(db: &Arc<Database>, state: &str) -> FakeOps {
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    *ops.pr_state.lock().unwrap() = Some(state.to_string());
    ops
}

fn ready_task(db: &Database, id: &str, title: &str) -> Task {
    let task = new_task(db, id, title);
    db.with_conn(|c| {
        t::update_task(
            c,
            &task.id,
            &t::TaskPatch {
                status: Some(t::STATUS_READY_FOR_REVIEW.to_string()),
                ..t::TaskPatch::default()
            },
            None,
        )
    })
    .unwrap();
    task
}

#[tokio::test]
async fn a_merged_pull_request_completes_its_slice_and_starts_the_next_under_the_card() {
    let (db, _card) = world();
    grant_repo(&db);
    let first = ready_task(&db, "tk-1", "First slice");
    let next = new_task(&db, "tk-2", "Second slice");
    let candidate = with_pr(&db, &first);
    let ops = ops(&db, "MERGED");
    let out = take(&ctx(&db, &ops, 3), &candidate).await.unwrap();
    assert_eq!(status_of(&db, &first), t::STATUS_COMPLETE);
    assert!(out.notices.is_empty(), "no ping for a merge: {out:?}");
    assert!(out.digest[0].contains("complete"), "{out:?}");
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1, "{out:?}");
    assert_eq!(spawns[0]["purpose"], "code");
    assert_eq!(spawns[0]["task_id"], next.display_id);
}

#[tokio::test]
async fn an_open_or_closed_pull_request_changes_nothing() {
    let (db, _card) = world();
    let task = ready_task(&db, "tk-1", "First slice");
    let candidate = with_pr(&db, &task);
    for state in ["OPEN", "CLOSED"] {
        let ops = ops(&db, state);
        assert!(take(&ctx(&db, &ops, 3), &candidate).await.is_none());
        assert_eq!(status_of(&db, &task), t::STATUS_READY_FOR_REVIEW);
        assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    }
    // A computer that cannot say is not a merge either.
    let silent = FakeOps::default();
    assert!(take(&ctx(&db, &silent, 3), &candidate).await.is_none());
}

#[tokio::test]
async fn without_a_job_card_the_next_slice_is_named_but_not_started() {
    let (db, _card) = world();
    job_cards::end_scope(&db, &format!("web:{THREAD}"), "test", NOW).unwrap();
    let first = ready_task(&db, "tk-1", "First slice");
    new_task(&db, "tk-2", "Second slice");
    let candidate = with_pr(&db, &first);
    let ops = ops(&db, "MERGED");
    let out = take(&ctx(&db, &ops, 3), &candidate).await.unwrap();
    assert_eq!(status_of(&db, &first), t::STATUS_COMPLETE);
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
    assert!(
        out.digest
            .iter()
            .any(|l| l.contains("no job card is active")),
        "{out:?}"
    );
}

#[tokio::test]
async fn the_last_slice_says_the_initiative_is_complete() {
    let (db, _card) = world();
    let done = new_task(&db, "tk-1", "First slice");
    db.with_conn(|c| {
        t::update_task(
            c,
            &done.id,
            &t::TaskPatch {
                status: Some(t::STATUS_COMPLETE.to_string()),
                ..t::TaskPatch::default()
            },
            None,
        )
    })
    .unwrap();
    let last = ready_task(&db, "tk-2", "Second slice");
    let candidate = with_pr(&db, &last);
    let ops = ops(&db, "MERGED");
    let out = take(&ctx(&db, &ops, 3), &candidate).await.unwrap();
    assert_eq!(out.notices.len(), 1, "{out:?}");
    assert!(
        out.notices[0].contains("all 2 slices are merged"),
        "{out:?}"
    );
    assert!(out.notices[0].contains("First slice") && out.notices[0].contains("Second slice"));
    assert!(
        out.notices[0].contains("example/repo#7"),
        "the table names the pull request: {}",
        out.notices[0]
    );
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[test]
fn only_a_task_still_waiting_with_a_pull_request_hq_produced_is_a_candidate() {
    let (db, _card) = world();
    let waiting = ready_task(&db, "tk-1", "Waiting");
    let complete = new_task(&db, "tk-2", "Done");
    let by_hand = ready_task(&db, "tk-3", "Linked by hand");
    with_pr(&db, &waiting);
    with_pr(&db, &complete);
    db.with_conn(|c| {
        t::update_task(
            c,
            &complete.id,
            &t::TaskPatch {
                status: Some(t::STATUS_COMPLETE.to_string()),
                ..t::TaskPatch::default()
            },
            None,
        )?;
        t::add_task_link(
            c,
            &by_hand.id,
            t::LINK_PR,
            PR_URL,
            "x",
            Some(t::DIRECTION_RELATED),
            "me",
        )
    })
    .unwrap();
    let found = db
        .with_conn(|c| hq_db::pr_tasks::open_pr_tasks(c, 14, 10))
        .unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].task_id, waiting.id);
    let (open, total) = db
        .with_conn(|c| hq_db::pr_tasks::initiative_progress(c, "in-1"))
        .unwrap();
    assert_eq!((open, total), (2, 3));
}

/// The pipeline reads its candidates from the stored links, which are kept as `owner/repo#n`.
/// Feeding `take` a hand-built address hid that it could not read the stored form at all.
#[tokio::test]
async fn a_stored_link_is_read_as_the_pull_request_it_names() {
    let (db, _card) = world();
    let task = ready_task(&db, "tk-1", "First slice");
    with_pr(&db, &task);
    let stored = db
        .with_conn(|c| hq_db::pr_tasks::open_pr_tasks(c, 14, 10))
        .unwrap();
    assert_eq!(stored[0].pr_url, "example/repo#7");
    let ops = ops(&db, "MERGED");
    assert!(take(&ctx(&db, &ops, 3), &stored[0]).await.is_some());
    assert_eq!(status_of(&db, &task), t::STATUS_COMPLETE);
}

#[tokio::test]
async fn a_merge_no_chat_follows_still_marks_the_task_done() {
    let (db, _card) = world();
    let task = ready_task(&db, "tk-1", "Fix the changelog order");
    new_task(&db, "tk-2", "Something else");
    let candidate = with_pr(&db, &task);
    let candidate = OpenPrTask {
        pr_url: "example/repo#7".into(),
        ..candidate
    };
    let open = ops(&db, "OPEN");
    assert!(!settle(&db, &open, &candidate).await);
    let merged = ops(&db, "MERGED");
    assert!(settle(&db, &merged, &candidate).await);
    assert_eq!(status_of(&db, &task), t::STATUS_COMPLETE);
    assert!(merged.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_merge_does_not_settle_a_task_with_newer_work_or_a_link_added_by_hand() {
    let (db, _card) = world();
    let link = |task: &Task, kind: &str, reference: &str, label: &str, by: &str| {
        db.with_conn(|c| {
            t::add_task_link(
                c,
                &task.id,
                kind,
                reference,
                label,
                Some(t::DIRECTION_PRODUCED),
                by,
            )
        })
        .unwrap();
    };
    let moved_on = ready_task(&db, "tk-1", "Has a second branch");
    link(
        &moved_on,
        t::LINK_PR,
        PR_URL,
        "branch hq/first",
        "hq-finish-record",
    );
    link(
        &moved_on,
        t::LINK_COMMIT,
        "6f8570189029a7e47577b9fa1334b6c2bdc6048d",
        "branch hq/second",
        "hq-finish-record",
    );
    let by_hand = ready_task(&db, "tk-2", "Linked by a helper");
    link(&by_hand, t::LINK_PR, PR_URL, "branch hq/first", "a-helper");

    let merged = ops(&db, "MERGED");
    for task in [&moved_on, &by_hand] {
        let candidate = OpenPrTask {
            task_id: task.id.clone(),
            pr_url: "example/repo#7".into(),
        };
        assert!(!settle(&db, &merged, &candidate).await);
        assert_eq!(status_of(&db, task), t::STATUS_READY_FOR_REVIEW);
    }
}
