use super::orphans::{EVENT_ORPHAN, take};
use super::tests::*;
use super::*;
use hq_db::Database;

const TIP: &str = "tip999";

/// A builder the chat stopped after it committed: stopped, worktree removed, drive ended by the
/// guard, as the Mac ledger showed it.
fn closed(db: &Database, id: &str, task: &Task) {
    builder(db, id, task);
    db.with_conn(|c| {
        registry::record_event(c, id, registry::EVENT_DRIVE_ON, registry::ACTOR_HQ, None)?;
        registry::stop_drive(c, id, registry::ACTOR_GUARD, registry::SESSION_ENDED)?;
        registry::set_status(c, id, registry::STATUS_STOPPED)?;
        session_checkouts::mark_removed(c, id)
    })
    .unwrap();
}

fn ops(db: &Arc<Database>, ahead: u32) -> FakeOps {
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    *ops.unpushed.lock().unwrap() = Some((TIP.to_string(), ahead));
    ops
}

#[tokio::test]
async fn a_closed_builder_with_unpublished_commits_gets_its_review() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    closed(&db, "hs-b", &task);
    let ops = ops(&db, 1);
    let out = take(&ctx(&db, &ops, 3), &row(&db, "hs-b")).await.unwrap();
    assert!(out.notices.is_empty(), "{out:?}");
    assert!(out.digest[0].contains("unpublished"), "{out:?}");
    let spawns = ops.calls_to(SPAWN_TOOL);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["purpose"], "review");
    // The branch's own tip is reviewed, not whatever HQ last saw.
    assert_eq!(spawns[0]["worktree"]["detached"], TIP);
    assert!(has_event(&db, "hs-b", EVENT_REVIEW_STARTED));
    // Taken once: the next pass finds nothing to do.
    assert!(take(&ctx(&db, &ops, 3), &row(&db, "hs-b")).await.is_none());
    assert_eq!(ops.calls_to(SPAWN_TOOL).len(), 1);
}

#[tokio::test]
async fn work_already_on_the_remote_or_already_in_a_pull_request_is_left_alone() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    closed(&db, "hs-b", &task);
    let pushed = ops(&db, 0);
    assert!(
        take(&ctx(&db, &pushed, 3), &row(&db, "hs-b"))
            .await
            .is_none()
    );
    assert!(pushed.calls_to(SPAWN_TOOL).is_empty());

    let task2 = new_task(&db, "tk-2", "Other");
    closed(&db, "hs-c", &task2);
    db.with_conn(|c| {
        t::add_task_link(
            c,
            &task2.id,
            t::LINK_PR,
            PR_URL,
            "branch hq/feature",
            Some(t::DIRECTION_PRODUCED),
            "test",
        )
    })
    .unwrap();
    let ops2 = ops(&db, 3);
    assert!(take(&ctx(&db, &ops2, 3), &row(&db, "hs-c")).await.is_none());
    assert!(ops2.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_builder_the_owner_stopped_driving_or_a_finished_task_is_not_taken() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    closed(&db, "hs-b", &task);
    db.with_conn(|c| {
        registry::record_event(
            c,
            "hs-b",
            registry::EVENT_DRIVE_OFF,
            registry::ACTOR_USER,
            None,
        )
    })
    .unwrap();
    let ops = ops(&db, 1);
    assert!(take(&ctx(&db, &ops, 3), &row(&db, "hs-b")).await.is_none());

    let done = new_task(&db, "tk-2", "Done already");
    closed(&db, "hs-c", &done);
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
    assert!(take(&ctx(&db, &ops, 3), &row(&db, "hs-c")).await.is_none());
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[tokio::test]
async fn a_computer_that_cannot_say_is_asked_again_later_not_decided_about() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    closed(&db, "hs-b", &task);
    let ops = FakeOps {
        db: Some(db.clone()),
        ..FakeOps::default()
    };
    assert!(take(&ctx(&db, &ops, 3), &row(&db, "hs-b")).await.is_none());
    assert_eq!(event_detail(&db, "hs-b", EVENT_ORPHAN), None);
    assert!(ops.calls_to(SPAWN_TOOL).is_empty());
}

#[test]
fn only_the_newest_closed_builder_on_a_branch_is_a_candidate() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    closed(&db, "hs-old", &task);
    closed(&db, "hs-new", &task);
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET updated_at = datetime('now', '-1 hour'), \
             created_at = CASE id WHEN 'hs-old' THEN datetime('now', '-3 hours') \
             ELSE datetime('now', '-2 hours') END",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let found = db
        .with_conn(|c| registry::closed_builders(c, 180, 72, 10))
        .unwrap();
    assert_eq!(
        found.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["hs-new"]
    );
    // Too recent for the grace period: left to the ordinary wake.
    db.with_conn(|c| {
        c.execute(
            "UPDATE harness_sessions SET updated_at = datetime('now')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(
        db.with_conn(|c| registry::closed_builders(c, 180, 72, 10))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn what_the_builder_could_not_verify_goes_to_the_reviewer() {
    let (db, _card) = world();
    let task = new_task(&db, "tk-1", "Add thing");
    builder(&db, "hs-b", &task);
    assert_eq!(review_note(&db, "hs-b"), "");
    db.with_conn(|c| {
        settle::store_done_report(
            c,
            "hs-b",
            &settle::DoneReport {
                summary: "done".into(),
                unsure: vec!["live Chrome run".into(), "full workspace nextest".into()],
                ..Default::default()
            },
        )
    })
    .unwrap();
    let note = review_note(&db, "hs-b");
    assert!(
        note.contains("live Chrome run | full workspace nextest"),
        "{note}"
    );
}
