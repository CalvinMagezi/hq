//! What counts as giving up, and that a refusal or a waiting card is left alone.

use std::sync::Arc;

use serde_json::json;

use super::{Attempt, gives_up};
use crate::scripted_turn::{Step, TurnLog, run_owner_turn};

#[test]
fn a_reply_that_opens_on_what_could_not_be_done_gives_up() {
    for reply in [
        "I couldn’t ask that session to help. It was an idle shell.",
        "I couldn't unlock the MacBook Pro.",
        "I tried again on **air**, but still couldn't view its screen.",
        "Not right now. The laptop is reachable, so I can’t see the screen without access.",
        "I checked the laptop.\n\nI couldn't complete the live checks from this pass:",
        "I wasn't able to open the file.",
        "I'm unable to reach that computer.",
        "I could not sign in.",
    ] {
        assert!(gives_up(reply), "{reply}");
    }
}

#[test]
fn a_reply_about_something_else_does_not() {
    for reply in [
        "Done. The page that couldn't load now opens.",
        "I fixed the screen that can't scroll.",
        "You can't undo that, so I left it.",
        "I can not only read it but also edit it.",
        "The report is ready and saved.",
        // Far down a long answer: a caveat, not the end of the road.
        &format!(
            "{}\nI couldn't verify the last figure.",
            "A finding. ".repeat(60)
        ),
    ] {
        assert!(!gives_up(reply), "{reply}");
    }
}

#[test]
fn nothing_is_asked_of_a_run_that_tried_nothing_or_already_asked_the_owner() {
    let mut untried = Attempt::default();
    assert!(untried.ask_again("I can't help with that.", &[]).is_none());

    let mut asked = Attempt::default();
    asked.ran(&[hq_core::types::ToolCall {
        id: "1".into(),
        name: "ask_owner".into(),
        arguments: json!({}),
    }]);
    assert!(asked.ask_again("I couldn't decide.", &[]).is_none());
}

async fn turn(steps: Vec<Step>) -> TurnLog {
    let db = Arc::new(hq_db::Database::open_memory().unwrap());
    run_owner_turn(db, "web:t", "find the session", steps).await
}

#[tokio::test]
async fn a_dead_end_is_taken_further() {
    let log = turn(vec![
        Step::Call("task_list", json!({})),
        Step::Say("I couldn't find the session."),
        Step::Call("task_list", json!({"host": "laptop"})),
        Step::Say("Found it on the laptop."),
    ])
    .await;
    assert_eq!(log.ran_tool("task_list"), 2);
    assert_eq!(log.answer, "Found it on the laptop.");
}

#[tokio::test]
async fn a_call_waiting_for_the_owner_is_not_routed_around() {
    let log = turn(vec![
        Step::Call("bash", json!({"command": "rm -r build"})),
        Step::Say("I couldn't run it yet: it waits for your OK."),
        Step::Call("task_list", json!({})),
    ])
    .await;
    assert_eq!(log.ran_tool("bash"), 0);
    assert_eq!(log.ran_tool("task_list"), 0);
    assert!(!log.transcript.contains("Before that answer is final"));
}

#[tokio::test]
async fn an_empty_second_answer_leaves_the_first() {
    let log = turn(vec![
        Step::Call("task_list", json!({})),
        Step::Say("I couldn't find the session."),
        Step::Say(""),
        Step::Say(""),
        Step::Say(""),
    ])
    .await;
    assert_eq!(log.answer, "I couldn't find the session.");
}
