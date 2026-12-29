//! HQ splitting its own reply into jobs beside it, and putting their results together.

use super::topic_dispatch::End;
use super::*;
use hq_db::streams;
use hq_tools::split_work::{Part, Split};
use serde_json::{Value, json};
use std::time::Duration;

const FINISHED: End = End::Finished { waiting: false };

fn state() -> (Arc<WsState>, String) {
    let vault = std::env::temp_dir().join(format!("hq-ws-split-{}", uuid::Uuid::new_v4()));
    let mut state = WsState::new(vault, None);
    state.hq_config = Some(Arc::new(hq_core::config::HqConfig::default()));
    let state = Arc::new(state);
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    (state, main)
}

/// Puts a reply in the main chat's slot that never ends by itself.
async fn busy(state: &WsState, thread: &str, record: TurnRecord) {
    let task = tokio::spawn(std::future::pending::<()>());
    state.active_chat_turns.write().await.insert(
        thread.to_string(),
        ChatTurnSlot {
            abort: task.abort_handle(),
            record: Arc::new(std::sync::Mutex::new(record)),
            ask_id: None,
        },
    );
}

fn split(titles: &[&str], then: Option<&str>) -> Split {
    Split {
        parts: titles
            .iter()
            .map(|t| Part {
                title: (*t).to_string(),
                prompt: format!("Do {t}"),
            })
            .collect(),
        then: then.map(str::to_string),
        taint: Some("web_fetch".into()),
    }
}

fn messages(state: &WsState, thread: &str) -> Vec<hq_db::chat::StoredMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, thread, 50, None))
        .unwrap()
}

/// Stops the jobs' replies before they run: these tests have no model.
async fn hush(state: &WsState, main: &str) {
    for (thread, slot) in state.active_chat_turns.write().await.iter() {
        if thread != main {
            slot.abort.abort();
        }
    }
}

fn answer(state: &WsState, thread: &str, text: &str) -> hq_db::chat::ChatMessage {
    state
        .db
        .with_conn(|c| hq_db::chat::add_message(c, thread, "assistant", text))
        .unwrap()
}

#[tokio::test]
async fn a_split_starts_its_parts_beside_the_reply_and_keeps_a_place_for_the_owner() {
    let (state, main) = state();
    busy(&state, &main, TurnRecord::default()).await;
    split::start(&state, &main, split(&["Prices", "Rooms"], None))
        .await
        .unwrap();
    hush(&state, &main).await;

    let running = state.db.with_conn(streams::unfinished).unwrap();
    assert_eq!(running.len(), 2);
    let lines = messages(&state, &main);
    assert_eq!(lines.len(), 2);
    for (line, job) in lines.iter().zip(&running) {
        assert_eq!(line.message.role, "assistant");
        let mark = &line.meta.as_ref().unwrap()["stream"];
        assert_eq!(mark["thread_id"], job.thread_id.as_str());
        assert_eq!(mark["started"], true);
        // The instructions are HQ's words, so they never count as the owner's.
        let asked = &messages(&state, &job.thread_id)[0];
        assert!(
            asked
                .message
                .content
                .ends_with(&format!("Do {}", job.title))
        );
        assert!(hq_agent::fold::owners_own_words(&asked.message.content).is_none());
    }
    let turns = state.active_chat_turns.read().await;
    let (dispatched, taint) = {
        let record = turns[&running[0].thread_id].record.lock().unwrap();
        (record.is_dispatched(), record.screen_taint())
    };
    drop(turns);
    assert!(dispatched);
    assert_eq!(taint.as_deref(), Some("web_fetch"));

    // HQ takes two places at most; the third stays the owner's.
    let more = split::start(&state, &main, split(&["Third"], None)).await;
    assert!(more.unwrap_err().contains("only 0 more"));
    let count = state.db.with_conn(streams::running_count).unwrap();
    assert_eq!(count, 2);
    assert!(count < streams::MAX_RUNNING);
}

#[tokio::test]
async fn nothing_is_split_off_without_a_reply_running_or_from_off_the_record() {
    let (state, main) = state();
    let none = split::start(&state, &main, split(&["Prices"], None)).await;
    assert!(none.is_err());
    let mut record = TurnRecord::default();
    record.set_off_record(true);
    busy(&state, &main, record).await;
    let quiet = split::start(&state, &main, split(&["Prices"], None)).await;
    assert!(quiet.unwrap_err().contains("off the record"));
    assert!(messages(&state, &main).is_empty());
}

#[tokio::test]
async fn the_last_part_to_end_asks_for_them_to_be_put_together_once() {
    let (state, main) = state();
    busy(&state, &main, TurnRecord::default()).await;
    split::start(
        &state,
        &main,
        split(&["Prices", "Rooms"], Some("Pick one.")),
    )
    .await
    .unwrap();
    hush(&state, &main).await;
    let jobs = state.db.with_conn(streams::unfinished).unwrap();
    let report = |thread: &str, text: &str, end: End| {
        let reply = answer(&state, thread, text);
        stream::report(&state.db, &state.tx, thread, Some(&reply), end)
    };

    assert_eq!(report(&jobs[0].thread_id, "Three prices.", FINISHED), None);
    let (home, joined) = report(&jobs[1].thread_id, "No rooms.", End::Failed).unwrap();
    assert_eq!(home, main);
    assert_eq!(joined.then, "Pick one.");
    assert_eq!(joined.taint.as_deref(), Some("web_fetch"));
    assert_eq!(
        joined.parts,
        [
            ("Prices".to_string(), "done".to_string()),
            ("Rooms".to_string(), "failed".to_string())
        ]
    );
    // The owner adds to a finished job and it ends again: the split is not put together twice.
    stream::owner_added(&state, &jobs[0].thread_id);
    assert_eq!(report(&jobs[0].thread_id, "Four prices.", FINISHED), None);
}

#[tokio::test]
async fn a_stop_or_parts_with_nothing_to_follow_start_no_further_reply() {
    let (state, main) = state();
    busy(&state, &main, TurnRecord::default()).await;
    split::start(
        &state,
        &main,
        split(&["Prices", "Rooms"], Some("Pick one.")),
    )
    .await
    .unwrap();
    hush(&state, &main).await;
    let jobs = state.db.with_conn(streams::unfinished).unwrap();
    let first = answer(&state, &jobs[0].thread_id, "Three prices.");
    let done = stream::report(
        &state.db,
        &state.tx,
        &jobs[0].thread_id,
        Some(&first),
        FINISHED,
    );
    assert_eq!(done, None);
    let stopped = stream::report(&state.db, &state.tx, &jobs[1].thread_id, None, End::Stopped);
    assert_eq!(stopped, None);

    split::start(&state, &main, split(&["Alone"], None))
        .await
        .unwrap();
    hush(&state, &main).await;
    let job = state.db.with_conn(streams::unfinished).unwrap().remove(0);
    let reply = answer(&state, &job.thread_id, "Done.");
    let after = stream::report(&state.db, &state.tx, &job.thread_id, Some(&reply), FINISHED);
    assert_eq!(after, None);
}

#[tokio::test]
async fn a_finished_split_gives_the_main_chat_one_more_turn() {
    let (state, main) = state();
    let mut heard = state.tx.subscribe();
    let joined = streams::Joined {
        then: "Pick one.".into(),
        taint: Some("web_fetch".into()),
        parts: vec![("Prices".into(), "done".into())],
    };
    split::join(state.clone(), main.clone(), joined);
    let frame = tokio::time::timeout(Duration::from_secs(5), heard.recv())
        .await
        .expect("a turn starts")
        .unwrap();
    let frame: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(frame["type"], "turn_start");
    assert_eq!(frame["thread_id"], json!(main));
    // Nothing the owner did not type is saved as theirs.
    assert!(
        messages(&state, &main)
            .iter()
            .all(|m| m.message.role != "user")
    );
}
