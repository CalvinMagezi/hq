use hq_db::goals;
use hq_db::tasks as t;

use super::super::tests::{World, guests, world};
use super::*;

fn log(w: &World, id: &str, kind: &str, text: &str, at: i64) {
    w.db.with_conn(|c| goals::log(c, id, kind, text, at))
        .unwrap();
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Posts everything pending, as the server does, and returns the words.
fn say(w: &World, at: i64) -> Vec<String> {
    pending(&w.db, at)
        .unwrap()
        .into_iter()
        .map(|u| {
            said(&w.db, &u, at).unwrap();
            u.text
        })
        .collect()
}

fn step(w: &World, id: &str, title: &str) -> GoalTask {
    w.db.with_conn(|c| goals::tasks(c, id))
        .unwrap()
        .into_iter()
        .find(|t| t.title == title)
        .unwrap()
}

#[tokio::test]
async fn a_start_is_confirmed_once_with_its_steps() {
    let w = world();
    let id = w.started(guests(2)).await;
    let out = say(&w, now());
    assert_eq!(out.len(), 1);
    assert!(out[0].starts_with("I've started the goal \""), "{}", out[0]);
    assert!(out[0].contains(&format!("({id})")));
    assert!(out[0].contains("1. Find guests in farming\n2. Draft the invitation"));
    assert!(say(&w, now()).is_empty());
}

#[tokio::test]
async fn what_moves_is_said_in_titles_not_task_ids() {
    let w = world();
    let id = w.started(guests(2)).await;
    say(&w, now());
    let first = step(&w, &id, "Find guests in farming");
    let at = now();
    log(
        &w,
        &id,
        "another_way",
        &format!(
            "{}: the helper stopped at a sign-in screen.",
            first.display_id
        ),
        at,
    );
    log(&w, &id, "options", "|one|two", at);
    let out = say(&w, at);
    assert_eq!(out.len(), 1);
    assert!(
        out[0].contains(
            "- \"Find guests in farming\" got stuck: the helper stopped at a sign-in screen. I'm trying another way."
        ),
        "{}",
        out[0]
    );
    assert!(out[0].contains("0 of 1 done lines met. No helper is running right now."));
    assert!(!out[0].contains(&first.display_id), "{}", out[0]);
    assert!(!out[0].contains("one|two"));
}

#[tokio::test]
async fn trouble_logged_on_every_try_is_said_once() {
    let w = world();
    let id = w.started(guests(2)).await;
    say(&w, now());
    let first = step(&w, &id, "Find guests in farming");
    let why = format!("{}: that computer is not answering", first.display_id);
    let at = now();
    log(&w, &id, "not_started", &why, at);
    log(&w, &id, "not_started", &why, at);
    let out = say(&w, at);
    assert_eq!(out[0].matches("I couldn't start a helper").count(), 1);
    log(&w, &id, "not_started", &why, at + 60);
    assert!(say(&w, at + 60).is_empty());
}

#[tokio::test]
async fn a_quiet_active_goal_says_where_it_stands() {
    let w = world();
    let id = w.started(guests(2)).await;
    let at = now();
    say(&w, at);
    let first = step(&w, &id, "Find guests in farming");
    w.db.with_conn(|c| goals::add_helper(c, &id, &first.task_id, "helper-1", "work", at))
        .unwrap();
    assert!(say(&w, at + QUIET_SECS - 60).is_empty());
    let out = say(&w, at + QUIET_SECS);
    assert!(
        out[0].contains("nothing new to report")
            && out[0].contains("Working now on \"Find guests in farming\""),
        "{out:?}"
    );
    assert!(say(&w, at + QUIET_SECS + 60).is_empty());
    // Waiting on the owner is the card's to say, not a repeated line.
    w.db.with_conn(|c| {
        goals::transition(
            c,
            &id,
            &[State::Active],
            State::WaitingOnOwner,
            None,
            at + QUIET_SECS,
        )
    })
    .unwrap();
    assert!(say(&w, at + 3 * QUIET_SECS).is_empty());
}

#[tokio::test]
async fn a_report_that_was_not_posted_is_offered_again_and_old_history_is_not() {
    let w = world();
    let id = w.started(guests(2)).await;
    assert_eq!(pending(&w.db, now()).unwrap().len(), 1);
    assert_eq!(pending(&w.db, now()).unwrap().len(), 1);
    // A goal HQ never reported on, long after: where it stands, not its old history.
    let late = pending(&w.db, now() + 3 * FIRST_LOOK_SECS).unwrap();
    assert!(late[0].text.contains("nothing new to report"), "{late:?}");
    assert!(!late[0].text.contains("Since then"), "{late:?}");
    let first = step(&w, &id, "Find guests in farming");
    assert_eq!(first.status, t::STATUS_TO_DO);
}

#[tokio::test]
async fn a_draft_is_not_reported_on() {
    let w = world();
    w.owner(
        "goal_propose",
        serde_json::json!({"stage": "interview", "title": "Find guests for the show"}),
    )
    .await
    .unwrap();
    assert!(say(&w, now()).is_empty());
}

#[test]
fn reasons_are_one_short_clean_line() {
    assert_eq!(clip("first\nsecond.\u{200b}", 40), "first second");
    let long = clip(&"word ".repeat(100), 20);
    assert!(
        long.ends_with("...") && long.chars().count() <= 20,
        "{long}"
    );
}
