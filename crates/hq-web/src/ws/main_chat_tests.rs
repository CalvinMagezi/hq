//! A chat message that names no chat goes to the one main chat.

use super::*;

#[tokio::test]
async fn a_message_with_no_chat_named_goes_to_the_main_chat_and_opens_no_other() {
    let vault = std::env::temp_dir().join(format!("hq-ws-main-{}", uuid::Uuid::new_v4()));
    let state = Arc::new(WsState::new(vault, None));
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    let mut rx = state.tx.subscribe();
    let req = ChatRequest {
        text: "hello".into(),
        thread_id: None,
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
    };
    handle_chat(&state, req).await;
    let ev: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(ev["type"], "turn_start");
    assert_eq!(ev["thread_id"], main.as_str());
    let others: i64 = state
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM chat_threads WHERE thread_type <> 'main'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(others, 0, "no chat of its own was opened");
}
