//! Helpers a main chat reply started move to a job, and the job reports like one.

use super::topic_dispatch::End;
use super::*;
use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
use hq_db::streams;
use rusqlite::params;

const FINISHED: End = End::Finished { waiting: false };

fn state() -> (Arc<WsState>, String) {
    let vault = std::env::temp_dir().join(format!("hq-ws-worker-{}", uuid::Uuid::new_v4()));
    let mut state = WsState::new(vault, None);
    state.hq_config = Some(Arc::new(hq_core::config::HqConfig::default()));
    let state = Arc::new(state);
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    (state, main)
}

fn record() -> SharedRecord {
    Arc::new(std::sync::Mutex::new(TurnRecord::default()))
}

fn say(state: &WsState, thread: &str, role: &str, text: &str) -> hq_db::chat::ChatMessage {
    state
        .db
        .with_conn(|c| hq_db::chat::add_message(c, thread, role, text))
        .unwrap()
}

/// A helper the chat `thread` drives, working on `task`.
fn helper(state: &WsState, thread: &str, id: &str, task: Option<&str>, purpose: Option<&str>) {
    state
        .db
        .with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "claude",
                    label: id,
                    cwd: "/tmp/example",
                    mission_id: task,
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: id,
                    },
                    purpose,
                },
            )?;
            registry::watch_from_chat(c, id, thread, true)
        })
        .unwrap();
}

fn owner_of(state: &WsState, id: &str) -> Option<String> {
    state
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT owner_thread FROM harness_sessions WHERE id = ?1",
                [id],
                |r| r.get(0),
            )?)
        })
        .unwrap()
}

fn messages(state: &WsState, thread: &str) -> Vec<hq_db::chat::StoredMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, thread, 50, None))
        .unwrap()
}

fn jobs(state: &WsState) -> Vec<streams::Stream> {
    state.db.with_conn(streams::unfinished).unwrap()
}

fn move_helpers(state: &WsState, thread: &str, record: &SharedRecord) {
    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    worker::hand_off(&state.db, &tx, thread, record);
}

#[tokio::test]
async fn the_helpers_a_reply_started_move_to_a_job_and_older_ones_stay() {
    let (state, main) = state();
    helper(&state, &main, "older", None, None);
    state
        .db
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE harness_sessions SET created_at = datetime('now', '-1 hour')",
                params![],
            )?)
        })
        .unwrap();
    say(&state, &main, "user", "Compare the two garden centres");
    let reply = record();
    helper(&state, &main, "first", None, None);
    helper(&state, &main, "second", None, None);
    move_helpers(&state, &main, &reply);

    let [job] = &jobs(&state)[..] else {
        panic!("one job");
    };
    assert_eq!(job.title, "Compare the two garden centres");
    assert_eq!(owner_of(&state, "first"), Some(job.thread_id.clone()));
    assert_eq!(owner_of(&state, "second"), Some(job.thread_id.clone()));
    assert_eq!(owner_of(&state, "older"), Some(main.clone()));
    let lines = messages(&state, &main);
    let line = lines.last().unwrap();
    assert_eq!(
        line.meta.as_ref().unwrap()["stream"]["thread_id"],
        job.thread_id
    );
    assert!(
        messages(&state, &job.thread_id)[0]
            .message
            .content
            .contains("claude on local")
    );

    // What those helpers report now goes to the job, until it has ended.
    let heard = |state: &WsState| {
        state
            .db
            .with_conn(|c| hq_db::topics::chat::report_thread(c, Some(&job.thread_id)))
            .unwrap()
    };
    assert_eq!(heard(&state), job.thread_id);
    state
        .db
        .with_conn(|c| streams::settle(c, job, streams::DONE, "2030-01-01T00:00:00Z"))
        .unwrap();
    assert_eq!(heard(&state), main);
}

#[tokio::test]
async fn off_the_record_and_a_lone_reviewer_move_nothing() {
    let (state, main) = state();
    let quiet = record();
    quiet.lock().unwrap().set_off_record(true);
    helper(&state, &main, "build", None, None);
    move_helpers(&state, &main, &quiet);
    assert!(jobs(&state).is_empty());

    state
        .db
        .with_conn(|c| registry::set_owner(c, "build", None))
        .unwrap();
    let reply = record();
    helper(&state, &main, "review", None, Some("review"));
    move_helpers(&state, &main, &reply);
    assert!(jobs(&state).is_empty());
    assert_eq!(owner_of(&state, "review"), Some(main));
}

#[tokio::test]
async fn more_work_on_the_same_task_goes_back_to_its_job() {
    let (state, main) = state();
    helper(&state, &main, "first", Some("task-1"), None);
    move_helpers(&state, &main, &record());
    let job = jobs(&state).remove(0);

    helper(&state, &main, "again", Some("task-1"), None);
    move_helpers(&state, &main, &record());
    assert_eq!(jobs(&state).len(), 1);
    assert_eq!(owner_of(&state, "again"), Some(job.thread_id));
    let cards = messages(&state, &main)
        .iter()
        .filter(|m| m.meta.as_ref().is_some_and(|m| m.get("stream").is_some()))
        .count();
    assert_eq!(cards, 1);
}

#[tokio::test]
async fn a_job_stays_open_while_its_helpers_work_and_shows_the_main_chat_a_question() {
    let (state, main) = state();
    helper(&state, &main, "build", None, None);
    move_helpers(&state, &main, &record());
    let job = jobs(&state).remove(0);
    let (tx, _rx) = tokio::sync::broadcast::channel(16);
    let report = |text: &str, end: End| {
        let reply = say(&state, &job.thread_id, "assistant", text);
        stream::report(&state.db, &tx, &job.thread_id, Some(&reply), end);
    };
    let before = messages(&state, &main).len();

    // A step in the middle, and a Stop, which does not stop the helper.
    report("The first page is drafted.", FINISHED);
    report("Stopped there.", End::Stopped);
    assert_eq!(messages(&state, &main).len(), before);
    assert_eq!(jobs(&state)[0].status, streams::RUNNING);

    let reply = state
        .db
        .with_conn(|c| {
            hq_db::chat::add_message_with_meta(
                c,
                &job.thread_id,
                "assistant",
                "The draft is ready. Should I send it to the printer?",
                Some(&serde_json::json!({ "quick_replies": ["Send it", "Not yet"] })),
            )
        })
        .unwrap();
    stream::report(&state.db, &tx, &job.thread_id, Some(&reply), FINISHED);

    // Answering in the main chat reaches the helper without taking it from the job.
    state
        .db
        .with_conn(|c| registry::watch_from_chat(c, "build", &main, true))
        .unwrap();
    assert_eq!(owner_of(&state, "build"), Some(job.thread_id.clone()));
    let lines = messages(&state, &main);
    assert_eq!(lines.len(), before + 1);
    let asked = lines.last().unwrap();
    assert!(asked.message.content.contains("send it to the printer"));
    assert_eq!(
        asked.meta.as_ref().unwrap()["stream"]["status"],
        streams::RUNNING
    );
    assert_eq!(jobs(&state)[0].status, streams::RUNNING);

    // Once the helper says it is done, the next reply is the job's answer.
    state
        .db
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE harness_sessions
                    SET done_reported_at = datetime('now'), last_agent_status = 'idle'",
                params![],
            )?)
        })
        .unwrap();
    report("All done.", FINISHED);
    assert!(jobs(&state).is_empty());
    assert_eq!(
        messages(&state, &main).last().unwrap().message.content,
        "All done."
    );
}

#[tokio::test]
async fn a_job_with_no_reply_running_takes_no_place() {
    let (state, main) = state();
    for task in ["task-1", "task-2", "task-3", "task-4"] {
        helper(&state, &main, task, Some(task), None);
        move_helpers(&state, &main, &record());
    }
    assert_eq!(jobs(&state).len(), 4);
    let turns = state.active_chat_turns.read().await;
    assert_eq!(stream::replying(&state.db, &turns), 0);
}
