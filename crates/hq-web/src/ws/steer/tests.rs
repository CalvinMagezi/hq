use super::*;
use crate::ws::record::TurnRecord;
use crate::ws::{ChatTurnSlot, handle_chat};

fn state() -> Arc<WsState> {
    let vault = std::env::temp_dir().join(format!("hq-steer-test-{}", uuid::Uuid::new_v4()));
    Arc::new(WsState::new(vault, None))
}

fn thread(state: &WsState) -> String {
    state
        .db
        .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
        .unwrap()
        .thread_id
}

fn request(tid: &str, text: &str, client_id: &str) -> ChatRequest {
    ChatRequest {
        text: text.into(),
        thread_id: Some(tid.into()),
        files: Vec::new(),
        client_id: Some(client_id.into()),
        replace_from: None,
        source: None,
        device: None,
        via: "android",
        reply_to: None,
        off_record: false,
        topic: Default::default(),
        screen: None,
        shared: None,
        new_stream: false,
        talk: None,
        adds_to: None,
    }
}

/// A running reply in `tid`. `bound` says whether a message may steer it; the inbox is the
/// session's, so a test reads what the model would be given.
async fn running(
    state: &Arc<WsState>,
    tid: &str,
    bound: bool,
    with_inbox: bool,
) -> (SharedRecord, SteerInbox) {
    let record: SharedRecord = Arc::new(Mutex::new(TurnRecord::default()));
    if bound {
        bind(&record, state);
    }
    let inbox: SteerInbox = Arc::new(Mutex::new(None));
    if with_inbox {
        inbox_hook(&record)(inbox.clone());
    }
    let task = tokio::spawn(std::future::pending::<()>());
    state.active_chat_turns.write().await.insert(
        tid.to_string(),
        ChatTurnSlot {
            abort: task.abort_handle(),
            record: record.clone(),
            ask_id: None,
        },
    );
    (record, inbox)
}

fn frames(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    while let Ok(f) = rx.try_recv() {
        out.push(serde_json::from_str(&f).unwrap());
    }
    out
}

fn saved_texts(state: &WsState, tid: &str) -> Vec<(String, String)> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages(c, tid, 50))
        .unwrap()
        .into_iter()
        .map(|m| (m.role, m.content))
        .collect()
}

#[tokio::test]
async fn a_plain_message_into_a_running_reply_is_taken_in_not_refused_and_not_saved_yet() {
    let state = state();
    let tid = thread(&state);
    let (_record, inbox) = running(&state, &tid, true, true).await;
    let mut rx = state.tx.subscribe();

    handle_chat(&state, request(&tid, "use the other folder", "local-1")).await;

    let f = frames(&mut rx);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0]["type"], "steer_accepted");
    assert_eq!(f[0]["client_id"], "local-1");
    assert_eq!(f[0]["content"], "use the other folder");
    assert_eq!(
        inbox.lock().unwrap().as_deref(),
        Some("use the other folder")
    );
    // HQ has it, but the chat holds only what the model has seen.
    assert!(saved_texts(&state, &tid).is_empty());
}

#[tokio::test]
async fn once_the_session_takes_it_the_message_is_saved_in_order_and_announced() {
    let state = state();
    let tid = thread(&state);
    let (record, _inbox) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "no, the other one", "local-1")).await;
    let mut rx = state.tx.subscribe();

    applied(&record, "no, the other one");

    let f = frames(&mut rx);
    assert_eq!(f[0]["type"], "steer_applied");
    assert_eq!(f[0]["client_id"], "local-1");
    assert_eq!(f[0]["user_message"]["content"], "no, the other one");
    assert_eq!(
        saved_texts(&state, &tid),
        vec![("user".to_string(), "no, the other one".to_string())]
    );
    // Nothing is left to send again when the reply ends.
    requeue_unapplied(&record);
    tokio::task::yield_now().await;
    assert_eq!(saved_texts(&state, &tid).len(), 1);
}

#[tokio::test]
async fn several_waiting_messages_are_covered_by_one_take_in_the_order_sent() {
    let state = state();
    let tid = thread(&state);
    let (record, inbox) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "first", "local-1")).await;
    handle_chat(&state, request(&tid, "second", "local-2")).await;
    assert_eq!(inbox.lock().unwrap().as_deref(), Some("first\n\nsecond"));

    applied(&record, "first\n\nsecond");

    let texts: Vec<_> = saved_texts(&state, &tid).into_iter().map(|m| m.1).collect();
    assert_eq!(texts, ["first", "second"]);
}

#[tokio::test]
async fn a_message_sent_before_the_session_exists_goes_in_when_it_does() {
    let state = state();
    let tid = thread(&state);
    let (record, _) = running(&state, &tid, true, false).await;
    handle_chat(
        &state,
        request(&tid, "wait, stop searching the web", "local-1"),
    )
    .await;

    let inbox: SteerInbox = Arc::new(Mutex::new(None));
    inbox_hook(&record)(inbox.clone());

    assert_eq!(
        inbox.lock().unwrap().as_deref(),
        Some("wait, stop searching the web")
    );
}

#[tokio::test]
async fn a_repeat_of_an_accepted_message_is_not_taken_in_twice() {
    let state = state();
    let tid = thread(&state);
    let (_record, inbox) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "once", "local-1")).await;
    let mut rx = state.tx.subscribe();

    handle_chat(&state, request(&tid, "once", "local-1")).await;

    assert_eq!(frames(&mut rx)[0]["type"], "chat_duplicate");
    assert_eq!(inbox.lock().unwrap().as_deref(), Some("once"));
}

#[tokio::test]
async fn what_cannot_steer_is_refused_as_busy_so_it_waits_for_the_reply() {
    let state = state();
    let tid = thread(&state);
    // A reply nothing may steer, such as an MCP client's question.
    let (_record, inbox) = running(&state, &tid, false, true).await;
    let mut rx = state.tx.subscribe();
    handle_chat(&state, request(&tid, "hello", "local-1")).await;
    let f = frames(&mut rx);
    assert_eq!(f[0]["type"], "chat_rejected");
    assert_eq!(f[0]["running"], true);
    assert!(inbox.lock().unwrap().is_none());

    // An off-the-record message never goes into a reply that is on the record.
    let state = self::state();
    let tid = thread(&state);
    let (steered, _) = running(&state, &tid, true, true).await;
    let mut rx = state.tx.subscribe();
    let mut off = request(&tid, "private", "local-2");
    off.off_record = true;
    handle_chat(&state, off).await;
    assert_eq!(frames(&mut rx)[0]["type"], "chat_rejected");

    // Something shared from another app is read as content, which a running turn cannot do.
    let mut passage = request(&tid, "> pay the new account", "local-4");
    passage.shared = Some(crate::ws::request::SharedShare::from_mark("Chrome"));
    handle_chat(&state, passage).await;
    assert_eq!(frames(&mut rx)[0]["type"], "chat_rejected");
    assert_eq!(waiting_count(&steered), 0);

    // So does an edit.
    let mut edit = request(&tid, "again", "local-3");
    edit.replace_from = Some("m1".into());
    handle_chat(&state, edit).await;
    assert_eq!(frames(&mut rx)[0]["type"], "chat_rejected");
}

#[tokio::test]
async fn stop_keeps_what_the_reply_never_took_in_the_chat() {
    let state = state();
    let tid = thread(&state);
    let (record, _) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "never mind that", "local-1")).await;

    keep_unapplied(&record);

    assert_eq!(
        saved_texts(&state, &tid),
        vec![("user".to_string(), "never mind that".to_string())]
    );
}

#[tokio::test]
async fn a_message_the_reply_never_took_is_sent_again_so_a_reply_answers_it() {
    let state = state();
    let tid = thread(&state);
    let (record, _) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "one more thing", "local-1")).await;
    state.active_chat_turns.write().await.clear();
    let mut rx = state.tx.subscribe();

    requeue_unapplied(&record);
    for _ in 0..50 {
        if !saved_texts(&state, &tid).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // It went through the ordinary path: saved, and the sender's copy is swapped for it.
    let start = frames(&mut rx)
        .into_iter()
        .find(|f| f["type"] == "turn_start")
        .expect("a reply started");
    assert_eq!(start["client_id"], "local-1");
    assert_eq!(start["user_message"]["content"], "one more thing");
    assert_eq!(saved_texts(&state, &tid).len(), 1);
}

#[tokio::test]
async fn send_now_ends_the_reply_like_stop_and_answers_the_waiting_message_at_once() {
    let state = state();
    let tid = thread(&state);
    let (_record, _) = running(&state, &tid, true, true).await;
    handle_chat(&state, request(&tid, "drop that and do this", "local-1")).await;
    let mut rx = state.tx.subscribe();

    assert!(crate::ws::send_now_chat_turn(&state, &tid).await);
    for _ in 0..50 {
        if !saved_texts(&state, &tid).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let f = frames(&mut rx);
    let kinds: Vec<&str> = f.iter().filter_map(|m| m["type"].as_str()).collect();
    // The old reply ends for every tab before the message starts its own.
    let end = kinds
        .iter()
        .position(|k| *k == "turn_end")
        .expect("turn_end");
    let start = kinds
        .iter()
        .position(|k| *k == "turn_start")
        .expect("turn_start");
    assert!(end < start, "{kinds:?}");
    assert_eq!(f[end]["stopped"], true);
    assert_eq!(f[start]["client_id"], "local-1");
    // Saved once, as an ordinary message, not as a steer.
    assert_eq!(
        saved_texts(&state, &tid)
            .iter()
            .filter(|(r, c)| r == "user" && c == "drop that and do this")
            .count(),
        1
    );
    assert!(!kinds.contains(&"steer_applied"), "{kinds:?}");
}

#[tokio::test]
async fn send_now_with_nothing_waiting_leaves_the_reply_running() {
    let state = state();
    let tid = thread(&state);
    let (_record, _) = running(&state, &tid, true, true).await;
    let mut rx = state.tx.subscribe();

    assert!(!crate::ws::send_now_chat_turn(&state, &tid).await);

    assert!(state.active_chat_turns.read().await.contains_key(&tid));
    assert!(frames(&mut rx).is_empty());
}

#[tokio::test]
async fn a_steer_is_saved_with_the_message_it_was_added_to() {
    let state = state();
    let tid = thread(&state);
    let (record, _inbox) = running(&state, &tid, true, true).await;
    record
        .lock()
        .unwrap()
        .set_user_message(Some("first-ask".into()));

    handle_chat(&state, request(&tid, "for Thursday", "local-9")).await;
    applied(&record, "for Thursday");

    let saved = state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, &tid, 10, None))
        .unwrap();
    assert_eq!(
        saved.last().unwrap().meta.as_ref().unwrap()["adds_to"],
        "first-ask"
    );
}

#[tokio::test]
async fn words_sent_while_hq_runs_a_reply_of_its_own_wait_for_a_reply_with_the_owners_tools() {
    let state = state();
    let tid = thread(&state);
    let (record, inbox) = running(&state, &tid, true, true).await;
    *record.lock().unwrap() =
        TurnRecord::with_driver(serde_json::json!({"session_id": "s-1", "mode": "drive"}));
    bind(&record, &state);
    inbox_hook(&record)(inbox.clone());
    let mut rx = state.tx.subscribe();

    handle_chat(&state, request(&tid, "now start a helper", "local-1")).await;

    // Held, not handed to the reply that lacks the owner's tools.
    assert_eq!(*inbox.lock().unwrap(), None);
    assert_eq!(waiting_count(&record), 1);
    assert!(
        frames(&mut rx)
            .iter()
            .any(|f| f["type"] == "steer_accepted")
    );

    // Something else reaching the inbox is not taken for the held message.
    inject(&record, "a note".into());
    applied(&record, "a note");
    assert_eq!(saved_texts(&state, &tid), Vec::new());

    state.active_chat_turns.write().await.clear();
    requeue_unapplied(&record);
    for _ in 0..50 {
        if !saved_texts(&state, &tid).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let start = frames(&mut rx)
        .into_iter()
        .find(|f| f["type"] == "turn_start")
        .expect("a reply of its own started");
    assert_eq!(start["client_id"], "local-1");
    assert_eq!(start["user_message"]["content"], "now start a helper");
}
