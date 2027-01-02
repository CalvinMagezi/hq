//! A message sent while the main chat is replying, done beside it, and its answer coming back.

use super::topic_dispatch::End;
use super::*;
use hq_db::streams;
use serde_json::{Value, json};

const FINISHED: End = End::Finished { waiting: false };

fn state() -> (Arc<WsState>, String) {
    let vault = std::env::temp_dir().join(format!("hq-ws-stream-{}", uuid::Uuid::new_v4()));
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
async fn busy(state: &WsState, thread: &str) {
    let task = tokio::spawn(std::future::pending::<()>());
    state.active_chat_turns.write().await.insert(
        thread.to_string(),
        ChatTurnSlot {
            abort: task.abort_handle(),
            record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
            ask_id: None,
        },
    );
}

fn send(thread: &str, text: &str, client_id: &str) -> ChatRequest {
    ChatRequest {
        text: text.to_string(),
        thread_id: Some(thread.to_string()),
        files: Vec::new(),
        client_id: Some(client_id.to_string()),
        replace_from: None,
        source: None,
        device: None,
        via: "web",
        reply_to: None,
        off_record: false,
        topic: Default::default(),
        screen: None,
        shared: None,
        new_stream: true,
        talk: None,
        adds_to: None,
    }
}

fn messages(state: &WsState, thread: &str) -> Vec<hq_db::chat::StoredMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, thread, 50, None))
        .unwrap()
}

fn open_streams(state: &WsState) -> Vec<streams::Stream> {
    state.db.with_conn(streams::unfinished).unwrap()
}

/// A stream as a send leaves it, with no reply running.
fn started(state: &WsState, main: &str) -> streams::Stream {
    state
        .db
        .with_conn(|c| {
            let thread = streams::create_chat(c, "Book the van")?;
            let mark =
                json!({ "stream": streams::mark(&thread, "Book the van", streams::RUNNING) });
            let asked =
                hq_db::chat::add_message_with_meta(c, main, "user", "Book the van", Some(&mark))?;
            let now = "2026-01-01T00:00:00Z";
            streams::add(c, &thread, main, &asked.message_id, "Book the van", now)?;
            Ok(streams::of(c, &thread)?.expect("just added"))
        })
        .unwrap()
}

fn answer(state: &WsState, thread: &str, text: &str, meta: Value) -> hq_db::chat::ChatMessage {
    state
        .db
        .with_conn(|c| {
            hq_db::chat::add_message_with_meta(c, thread, "assistant", text, Some(&meta))
        })
        .unwrap()
}

fn status(state: &WsState, thread: &str) -> String {
    state
        .db
        .with_conn(|c| Ok(streams::of(c, thread)?.expect("a stream").status))
        .unwrap()
}

fn frames(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|f| serde_json::from_str(&f).unwrap())
        .collect()
}

fn of_type<'a>(frames: &'a [Value], kind: &str) -> Vec<&'a Value> {
    frames.iter().filter(|f| f["type"] == kind).collect()
}

#[tokio::test]
async fn a_message_sent_while_the_main_chat_replies_runs_beside_it() {
    let (state, main) = state();
    busy(&state, &main).await;
    let mut rx = state.tx.subscribe();

    handle_chat(&state, send(&main, "Book the van\nfor Friday", "c-1")).await;

    let stream = open_streams(&state).pop().expect("a stream");
    assert_eq!(stream.title, "Book the van");
    assert_eq!(stream.home_thread, main);
    let asked = messages(&state, &main).pop().unwrap();
    assert_eq!(asked.message.content, "Book the van\nfor Friday");
    let mark = &asked.meta.as_ref().unwrap()["stream"];
    assert_eq!(mark["thread_id"], stream.thread_id.as_str());
    assert_eq!(mark["status"], streams::RUNNING);
    let copy = messages(&state, &stream.thread_id);
    assert_eq!(copy[0].message.content, "Book the van\nfor Friday");
    assert!(
        copy[0]
            .meta
            .as_ref()
            .is_none_or(|m| m.get("stream").is_none())
    );
    let turns = state.active_chat_turns.read().await;
    assert!(turns.contains_key(&main) && turns.contains_key(&stream.thread_id));

    let sent = frames(&mut rx);
    let update = of_type(&sent, "stream_update")[0];
    assert_eq!(update["client_id"], "c-1");
    assert_eq!(update["thread_id"], main.as_str());
    assert_eq!(
        update["user_message"]["message_id"],
        asked.message.message_id.as_str()
    );
    // Nothing restarts the reply that is running in the main chat.
    assert!(
        of_type(&sent, "turn_start")
            .iter()
            .all(|f| f["thread_id"] != main.as_str())
    );
}

#[tokio::test]
async fn a_message_that_does_not_ask_for_a_stream_is_added_to_the_running_reply() {
    let (state, main) = state();
    busy(&state, &main).await;
    let mut req = send(&main, "And book it early", "c-2");
    req.new_stream = false;
    handle_chat(&state, req).await;
    assert!(open_streams(&state).is_empty());
}

#[tokio::test]
async fn a_fourth_job_waits_for_a_place() {
    let (state, main) = state();
    busy(&state, &main).await;
    for _ in 0..streams::MAX_RUNNING {
        let job = started(&state, &main);
        busy(&state, &job.thread_id).await;
    }
    let before = messages(&state, &main).len();
    let mut rx = state.tx.subscribe();

    handle_chat(&state, send(&main, "One more", "c-4")).await;

    assert_eq!(messages(&state, &main).len(), before);
    let sent = frames(&mut rx);
    let refused = of_type(&sent, "chat_rejected")[0];
    assert_eq!(refused["running"], true);
    assert_eq!(refused["client_id"], "c-4");
}

#[test]
fn the_answer_comes_back_to_the_main_chat_once_and_alerts_there() {
    let (state, main) = state();
    let stream = started(&state, &main);
    let done = answer(
        &state,
        &stream.thread_id,
        "The van is booked.",
        json!({ "taint": "web_fetch", "driver": { "session": "x" } }),
    );
    let mut rx = state.tx.subscribe();

    for _ in 0..2 {
        stream::report(
            &state.db,
            &state.tx,
            &stream.thread_id,
            Some(&done),
            FINISHED,
        );
    }

    let said = messages(&state, &main);
    assert_eq!(said.len(), 2, "{said:?}");
    let back = &said[1];
    assert_eq!(back.message.content, "The van is booked.");
    assert_eq!(
        back.marks.reply_to.as_deref(),
        Some(stream.fork_message_id.as_str())
    );
    let meta = back.meta.as_ref().unwrap();
    assert_eq!(
        meta["taint"], "web_fetch",
        "the main chat learns what was read"
    );
    assert!(meta.get("driver").is_none());
    assert_eq!(meta["stream"]["status"], streams::DONE);
    assert_eq!(
        said[0].meta.as_ref().unwrap()["stream"]["status"],
        streams::DONE
    );

    let sent: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert_eq!(sent.len(), 1);
    let notice = crate::reply_notice::reply_in(&sent[0]).expect("an alert");
    assert_eq!(notice.thread_id.as_deref(), Some(main.as_str()));
}

#[test]
fn a_stream_that_asks_for_an_ok_stays_open_until_it_finishes() {
    let (state, main) = state();
    let stream = started(&state, &main);
    let id = &stream.thread_id;
    let waiting = End::Finished { waiting: true };
    stream::report(&state.db, &state.tx, id, None, waiting);
    assert_eq!(status(&state, id), streams::WAITING);
    assert_eq!(messages(&state, &main).len(), 1);

    let done = answer(&state, id, "Sent.", json!({ "taint": null }));
    stream::report(&state.db, &state.tx, id, Some(&done), FINISHED);
    assert_eq!(status(&state, id), streams::DONE);
    assert_eq!(messages(&state, &main).len(), 2);
}

#[tokio::test]
async fn a_stopped_stream_says_so_on_its_card_and_nothing_else() {
    let (state, main) = state();
    let stream = started(&state, &main);
    busy(&state, &stream.thread_id).await;
    stop_chat_turn(&state, &stream.thread_id).await;
    assert_eq!(status(&state, &stream.thread_id), streams::STOPPED);
    assert_eq!(messages(&state, &main).len(), 1);
}

#[test]
fn a_restart_reports_the_stream_it_cut_off_with_what_it_had() {
    let (state, main) = state();
    let stream = started(&state, &main);
    answer(
        &state,
        &stream.thread_id,
        "Half of it.",
        json!({ "taint": null }),
    );
    stream::report_after_restart(&state);
    stream::report_after_restart(&state);
    let said = messages(&state, &main);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[1].message.content, "Half of it.");
    assert_eq!(
        said[1].meta.as_ref().unwrap()["stream"]["status"],
        streams::FAILED
    );
}

#[tokio::test]
async fn adding_to_a_finished_stream_puts_it_back_to_work() {
    let (state, main) = state();
    let stream = started(&state, &main);
    stream::report(&state.db, &state.tx, &stream.thread_id, None, FINISHED);
    assert_eq!(status(&state, &stream.thread_id), streams::DONE);

    let mut more = send(&stream.thread_id, "Make it two vans", "c-5");
    more.new_stream = false;
    handle_chat(&state, more).await;

    assert_eq!(status(&state, &stream.thread_id), streams::RUNNING);
}

#[tokio::test]
async fn the_work_list_names_each_job_and_what_it_is_doing() {
    let (state, main) = state();
    let job = started(&state, &main);

    let listed = crate::ws::at_work(&state).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], job.thread_id.as_str());
    assert_eq!(listed[0]["title"], "Book the van");
    assert_eq!(listed[0]["state"], "working");
    assert_eq!(listed[0]["now"], Value::Null);

    state
        .db
        .with_conn(|c| streams::settle(c, &job, streams::WAITING, "2026-01-01T00:00:00Z"))
        .unwrap();
    assert_eq!(
        crate::ws::at_work(&state).await.unwrap()[0]["state"],
        "waiting"
    );
    state
        .db
        .with_conn(|c| streams::settle(c, &job, streams::DONE, "2026-01-01T00:00:00Z"))
        .unwrap();
    assert!(crate::ws::at_work(&state).await.unwrap().is_empty());
}
