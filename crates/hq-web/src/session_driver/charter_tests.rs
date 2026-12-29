use super::super::charter::{
    ended_line, is_clean_finish, lane_move_note, no_progress_ends, scope, section,
};
use super::*;
use hq_core::charter::{Charter, Class, Fields, Scope};
use hq_db::charters::Row;

fn charter_for(
    state: &WsState,
    thread: &str,
    classes: Option<Vec<Class>>,
    no_progress: i64,
) -> Row {
    let charter = Charter::from_fields(Fields {
        goal: "Build the launcher",
        done: vec!["tests pass".into()],
        scope: Scope {
            hosts: vec!["laptop".into()],
            folders: vec!["/work/app".into()],
            repos: vec!["acme/app".into()],
            tasks: vec!["FR-1".into()],
        },
        classes,
        no_progress_turns: Some(no_progress),
        ..Fields::default()
    })
    .unwrap();
    hq_db::charters::create(
        &state.db,
        &scope(thread),
        &charter,
        chrono::Utc::now().timestamp(),
    )
    .unwrap()
}

#[test]
fn a_charter_that_covers_driver_limits_lifts_the_depth_cap_and_no_charter_does_not() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));

    charter_for(&state, &thread, None, 3);
    let facts = expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    assert_eq!(facts.depth, chain::MAX_CHAIN_DEPTH + 1);
    assert!(chain::section(&facts).contains("because a charter is in force"));
}

#[test]
fn a_charter_that_leaves_driver_limits_out_keeps_the_cap() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);
    charter_for(&state, &thread, Some(vec![Class::Publish]), 3);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));
}

#[test]
fn an_ended_charter_gives_the_cap_back_at_once() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);
    let row = charter_for(&state, &thread, None, 3);
    expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    hq_db::charters::end(
        &state.db,
        &row.id,
        hq_core::charter::EndWhy::Stopped,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));
}

#[test]
fn another_chats_charter_lifts_nothing() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);
    charter_for(&state, "some-other-chat", None, 3);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));
}

#[test]
fn turns_that_change_nothing_end_the_charter_and_a_change_starts_the_count_again() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    let row = charter_for(&state, &thread, None, 2);
    // The first look has nothing to compare with, the second sees the same state once, the third
    // twice: that is the charter's limit.
    assert!(!no_progress_ends(&state, &thread, &row));
    assert!(!no_progress_ends(&state, &thread, &row));
    // A new commit is progress: the count starts again.
    state
        .db
        .with_conn(|c| hq_db::session_checkouts::note_head(c, "hs-w", "ccc333"))
        .unwrap();
    assert!(!no_progress_ends(&state, &thread, &row));
    assert!(!no_progress_ends(&state, &thread, &row));
    assert!(no_progress_ends(&state, &thread, &row));
    let now = chrono::Utc::now().timestamp();
    assert!(
        hq_db::charters::active_for_scope(&state.db, &scope(&thread), now)
            .unwrap()
            .is_none(),
        "the charter is over"
    );
    // Over, the depth cap is back.
    chain_turns(&state, &thread, chain::MAX_CHAIN_DEPTH);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Capped
    ));
    assert!(ended_line(&row).contains("2 turns in a row"));
}

#[test]
fn only_a_helper_with_nothing_unsure_and_a_task_at_review_is_a_clean_finish() {
    let state = test_state();
    let (_, task_id) = driven(
        &state,
        registry::settle::WAKE_REPORTED_DONE,
        Some(t::STATUS_READY_FOR_REVIEW),
    );
    let task = state
        .db
        .with_conn(|c| t::get_task(c, &task_id.unwrap()))
        .unwrap();
    let clean = registry::settle::DoneReport {
        summary: "Added the limiter".into(),
        ..Default::default()
    };
    let unsure = registry::settle::DoneReport {
        unsure: vec!["Used a 5 minute window".into()],
        ..clean.clone()
    };
    assert!(is_clean_finish(Some(&clean), task.as_ref()));
    assert!(!is_clean_finish(Some(&unsure), task.as_ref()));
    let untried = registry::settle::DoneReport {
        untried: true,
        ..clean.clone()
    };
    assert!(!is_clean_finish(Some(&untried), task.as_ref()));
    assert!(!is_clean_finish(None, task.as_ref()));
    assert!(!is_clean_finish(Some(&clean), None));
    let mut working = task.unwrap();
    working.status = t::STATUS_IN_PROGRESS.into();
    assert!(!is_clean_finish(Some(&clean), Some(&working)));
}

#[test]
fn the_wake_prompt_inside_a_charter_names_the_goal_and_the_time_left_and_keeps_the_floor() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    let row = charter_for(&state, &thread, None, 3);
    let text = section(&row, row.created_at + 3600);
    assert!(text.contains("7 h 0 min left"), "{text}");
    assert!(text.contains("Build the launcher"));
    assert!(text.contains("FR-1"));
    assert!(text.contains("Merging, spending, sending as the owner"));
}

#[test]
fn a_helper_that_reported_done_and_went_idle_is_listed_for_the_charter_close() {
    let state = test_state();
    closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    let listed = |state: &WsState| {
        state
            .db
            .with_conn(|c| registry::settle::reported_idle(c, 8))
            .unwrap()
            .len()
    };
    // Reported done but still working: not listed.
    assert_eq!(listed(&state), 0);
    state
        .db
        .with_conn(|c| registry::set_seen(c, "hs-w", "idle"))
        .unwrap();
    assert_eq!(listed(&state), 1);
    // Marked to keep: left to its owner.
    state
        .db
        .with_conn(|c| registry::settle::keep(c, "hs-w"))
        .unwrap();
    assert_eq!(listed(&state), 0);
}

#[test]
fn a_charter_that_covers_follow_ups_wakes_hq_for_a_helper_that_finished_with_its_task_in_progress()
{
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_IN_PROGRESS);
    let reason = registry::settle::WAKE_REPORTED_DONE;
    // Without a charter the status is left to surface as it always did.
    assert!(matches!(assess_now(&state, reason), chain::Close::Ignore));
    // A charter that leaves the row out changes nothing.
    let row = charter_for(&state, &thread, Some(vec![Class::DriverLimits]), 3);
    assert!(matches!(assess_now(&state, reason), chain::Close::Ignore));
    hq_db::charters::end(
        &state.db,
        &row.id,
        hq_core::charter::EndWhy::Stopped,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    // With the row in, HQ is woken, and the prompt says what is covered and what to do.
    charter_for(&state, &thread, None, 3);
    let facts = expect_wake(assess_now(&state, reason));
    assert!(facts.follow_up);
    let text = chain::section(&facts);
    assert!(text.contains("still in progress") && text.contains("harness_session_resume"));
    assert!(text.contains("do not ask the owner") && !text.contains("freed task"));
    assert!(text.contains("Do not mark a task complete yourself"));
}

#[test]
fn a_helper_whose_task_is_at_review_is_a_close_not_a_follow_up() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_READY_FOR_REVIEW);
    charter_for(&state, &thread, None, 3);
    let facts = expect_wake(assess_now(&state, registry::settle::WAKE_REPORTED_DONE));
    assert!(!facts.follow_up);
    assert!(chain::section(&facts).contains("freed task"));
}

#[test]
fn a_task_that_is_not_in_progress_is_never_a_follow_up() {
    let state = test_state();
    let (thread, _) = closed_clean(&state, t::STATUS_BLOCKED);
    charter_for(&state, &thread, None, 3);
    assert!(matches!(
        assess_now(&state, registry::settle::WAKE_REPORTED_DONE),
        chain::Close::Ignore
    ));
}

#[test]
fn a_lane_move_inside_a_charter_is_explained_once_and_never_without_one() {
    let state = test_state();
    assert!(lane_move_note(&state.db, "thread-a").is_none());
    let first = charter_for(&state, "thread-a", None, 3);
    let note = lane_move_note(&state.db, "thread-a").expect("first move is explained");
    assert!(
        note.contains("charter carries on") && note.contains("once"),
        "{note}"
    );
    assert!(lane_move_note(&state.db, "thread-a").is_none());
    // Another chat has its own charter and its own first note.
    assert!(lane_move_note(&state.db, "thread-b").is_none());
    charter_for(&state, "thread-b", None, 3);
    assert!(lane_move_note(&state.db, "thread-b").is_some());
    // A new charter in the same chat (a second start replaces the first) is told once more.
    hq_db::charters::end(&state.db, &first.id, hq_core::charter::EndWhy::Done, 0).ok();
    charter_for(&state, "thread-a", None, 3);
    assert!(lane_move_note(&state.db, "thread-a").is_some());
}
