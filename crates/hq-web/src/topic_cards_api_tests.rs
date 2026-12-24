use super::*;
use hq_db::topics::filing;

fn state() -> Arc<WsState> {
    let vault = std::env::temp_dir().join(format!("hq-topic-cards-{}", uuid::Uuid::new_v4()));
    let mut state = WsState::new(vault, None);
    state.hq_config = Some(Arc::new(hq_core::config::HqConfig::default()));
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
    Arc::new(state)
}

/// A question and a reply under it that offers to go on in the topic "Laptop".
fn offered(state: &WsState) -> (String, String) {
    state
        .db
        .with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let asked = hq_db::chat::add_message(c, &main, "user", "which laptop?")?;
            let meta = json!({ cards::META_KEY: [
                {"kind": "offer", "name": "Laptop", "prompt": "Compare three laptops"}
            ]});
            let reply =
                hq_db::chat::add_message_with_meta(c, &main, "assistant", "Three.", Some(&meta))?;
            Ok((asked.message_id, reply.message_id))
        })
        .unwrap()
}

fn topics(state: &WsState) -> usize {
    state
        .db
        .with_conn(|c| Ok(store::list(c, None, None, 50)?.len()))
        .unwrap()
}

fn req(take: bool) -> AnswerRequest {
    AnswerRequest { index: 0, take }
}

#[tokio::test]
async fn a_tap_makes_the_topic_sends_the_saved_words_and_files_what_led_to_it() {
    let state = state();
    let (asked, reply) = offered(&state);
    let out = answer(&state, &reply, &req(true)).await.unwrap();
    assert_eq!(out["topic"]["tag"], "laptop");
    let thread = out["thread_id"].as_str().unwrap().to_string();
    let topic = out["topic"]["id"].as_str().unwrap().to_string();
    state
        .db
        .with_conn(|c| {
            let said = hq_db::chat::get_messages(c, &thread, 5)?;
            assert_eq!(said[0].content, "Compare three laptops");
            for id in [&asked, &reply] {
                assert_eq!(filing::topic_id_of(c, id)?.as_ref(), Some(&topic));
            }
            let card = cards::read(c, &reply, 0)?.unwrap();
            assert_eq!(card.answer, Some(Answer::Taken));
            assert_eq!(card.topic.unwrap().id, topic);
            // The owner went there, so the main chat gets no line when it ends.
            assert!(!hq_db::topics::dispatch::is_open(c, &thread)?);
            Ok(())
        })
        .unwrap();
    // The second device's tap starts nothing.
    let again = answer(&state, &reply, &req(true)).await;
    assert!(matches!(again, Err(ApiError::Conflict(ref c)) if c == "answered_already"));
    assert_eq!(topics(&state), 1);
}

#[tokio::test]
async fn not_now_starts_nothing_and_stays_answered() {
    let state = state();
    let (_, reply) = offered(&state);
    assert_eq!(
        answer(&state, &reply, &req(false)).await.unwrap(),
        json!({"ok": true})
    );
    assert!(answer(&state, &reply, &req(true)).await.is_err());
    assert_eq!(topics(&state), 0);
}

#[tokio::test]
async fn a_tap_that_cannot_be_carried_out_leaves_the_offer_waiting() {
    let state = state();
    let (_, reply) = offered(&state);
    // A name no topic can have: nothing can be made from it.
    state
        .db
        .with_conn(|c| {
            c.execute(
                "UPDATE chat_messages SET meta = json_set(meta, '$.topic_cards[0].name', ?1)",
                ["x".repeat(200)],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(answer(&state, &reply, &req(true)).await.is_err());
    let card = state
        .db
        .with_conn(|c| cards::read(c, &reply, 0))
        .unwrap()
        .unwrap();
    assert_eq!(card.answer, None);
    assert!(
        answer(&state, "no-such-message", &req(true)).await.is_err(),
        "a message with no card"
    );
}
