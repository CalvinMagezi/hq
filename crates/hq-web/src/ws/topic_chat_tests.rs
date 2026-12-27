//! A topic's chat replies while the main chat is busy, and its frames name the topic.

use super::*;

fn chat(state: &WsState, thread: &str, text: &str) -> ChatRequest {
    let _ = state;
    ChatRequest {
        text: text.into(),
        thread_id: Some(thread.into()),
        files: Vec::new(),
        client_id: None,
        replace_from: None,
        source: None,
        device: None,
        via: "web",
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

#[tokio::test]
async fn a_topic_chat_starts_its_reply_while_the_main_chat_is_still_replying() {
    let vault = std::env::temp_dir().join(format!("hq-ws-topic-{}", uuid::Uuid::new_v4()));
    let state = Arc::new(WsState::new(vault, None));
    let (main, topic_chat) = state
        .db
        .with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let t = hq_db::topics::store::create(
                c,
                &main,
                "Website",
                hq_db::topics::store::NameSource::Owner,
                None,
            )?;
            let chat = hq_db::topics::chat::open(c, &t.id)?.expect("the topic exists");
            Ok((main, chat.thread_id))
        })
        .unwrap();
    // The main chat's reply is running and stays running.
    let busy = tokio::spawn(std::future::pending::<()>());
    state.active_chat_turns.write().await.insert(
        main.clone(),
        ChatTurnSlot {
            abort: busy.abort_handle(),
            record: Arc::new(std::sync::Mutex::new(TurnRecord::default())),
            ask_id: None,
        },
    );
    let mut rx = state.tx.subscribe();

    handle_chat(&state, chat(&state, &topic_chat, "fix the contact form")).await;

    let ev: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(ev["type"], "turn_start", "{ev}");
    assert_eq!(ev["thread_id"], topic_chat.as_str());
    assert_eq!(ev["topic_chat"]["tag"], "website");
    let turns = state.active_chat_turns.read().await;
    assert!(turns.contains_key(&main) && turns.contains_key(&topic_chat));
    busy.abort();
}
