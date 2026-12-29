//! Sending from a topic and the guard on edits, through the chat handler.

use super::*;
use hq_db::topics::actions::{self, Ctx};
use hq_db::topics::wire::Target;

fn state() -> Arc<WsState> {
    let vault = std::env::temp_dir().join(format!("hq-ws-topic-{}", uuid::Uuid::new_v4()));
    Arc::new(WsState::new(vault, None))
}

fn turn_on(state: &WsState) {
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
}

/// The main chat with six messages; the last two are filed in a topic. Returns the chat's id, the
/// message ids and the topic's id.
fn chat_with_topic(state: &WsState) -> (String, Vec<String>, String) {
    state
        .db
        .with_conn(|c| {
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            let ids: Vec<String> = (0..6)
                .map(|i| {
                    let m = hq_db::chat::add_message(c, &thread, "user", &format!("m{i}"))?;
                    c.execute(
                        "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                        rusqlite::params![format!("2026-12-01T10:{i:02}:00+00:00"), m.message_id],
                    )?;
                    Ok(m.message_id)
                })
                .collect::<anyhow::Result<_>>()?;
            let out = actions::fold(
                c,
                &ids[4..],
                &Target::New {
                    name: "Site".into(),
                },
                Ctx::owner(None),
            )
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
            Ok((thread, ids, out.topics[0].id.clone()))
        })
        .unwrap()
}

fn request(thread: &str, from: Option<&str>, topic: Option<&str>, confirm: bool) -> ChatRequest {
    ChatRequest {
        text: "edited".into(),
        thread_id: Some(thread.into()),
        files: Vec::new(),
        client_id: Some("local-1".into()),
        replace_from: from.map(Into::into),
        source: None,
        device: None,
        via: "web",
        reply_to: None,
        off_record: false,
        topic: crate::topic_send::TopicSend::new(topic.map(Into::into), confirm),
        screen: None,
        shared: None,
        new_stream: false,
        talk: None,
        adds_to: None,
    }
}

fn next(rx: &mut tokio::sync::broadcast::Receiver<String>) -> serde_json::Value {
    serde_json::from_str(&rx.try_recv().expect("an event was broadcast")).unwrap()
}

fn count(state: &WsState, thread: &str) -> usize {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages(c, thread, 100))
        .unwrap()
        .len()
}

#[tokio::test]
async fn an_edit_from_a_message_in_a_topic_is_refused_and_deletes_nothing() {
    let state = state();
    let (thread, ids, _) = chat_with_topic(&state);
    turn_on(&state);
    let mut rx = state.tx.subscribe();
    handle_chat(&state, request(&thread, Some(&ids[4]), None, true)).await;
    let ev = next(&mut rx);
    assert_eq!(ev["type"], "chat_rejected");
    assert_eq!(ev["reason"], "edit_blocked_by_topics");
    assert_eq!(count(&state, &thread), 6);
}

#[tokio::test]
async fn an_edit_that_drops_filed_messages_asks_first_and_goes_through_when_confirmed() {
    let state = state();
    let (thread, ids, _) = chat_with_topic(&state);
    turn_on(&state);
    let mut rx = state.tx.subscribe();
    handle_chat(&state, request(&thread, Some(&ids[1]), None, false)).await;
    let ev = next(&mut rx);
    assert_eq!(ev["reason"], "edit_drops_topic_messages");
    assert_eq!(ev["affected"]["messages"], 2);
    assert_eq!(ev["affected"]["topics"][0]["name"], "Site");
    assert_eq!(count(&state, &thread), 6);

    handle_chat(&state, request(&thread, Some(&ids[1]), None, true)).await;
    // The later messages went, the edited one was written again, and the empty topic is gone.
    assert!(count(&state, &thread) < 6);
    let topics = state
        .db
        .with_conn(|c| hq_db::topics::store::list(c, None, None, 10))
        .unwrap();
    assert!(topics.is_empty(), "{topics:?}");
}

#[tokio::test]
async fn with_topics_off_an_edit_behaves_as_before() {
    let state = state();
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
    let (thread, ids, _) = chat_with_topic(&state);
    let mut rx = state.tx.subscribe();
    handle_chat(&state, request(&thread, Some(&ids[4]), Some("site"), false)).await;
    let ev = next(&mut rx);
    assert_ne!(ev["type"], "chat_rejected", "{ev}");
}

#[tokio::test]
async fn a_message_sent_from_a_topic_is_filed_there_and_the_ack_says_so() {
    let state = state();
    let (thread, _, topic) = chat_with_topic(&state);
    turn_on(&state);
    let mut rx = state.tx.subscribe();
    handle_chat(&state, request(&thread, None, Some(&topic), false)).await;
    let ev = next(&mut rx);
    assert_eq!(ev["type"], "turn_start");
    assert_eq!(ev["topic"], topic);
    let message_id = ev["user_message"]["message_id"]
        .as_str()
        .unwrap()
        .to_string();
    let filed = state
        .db
        .with_conn(|c| hq_db::topics::filing::topic_id_of(c, &message_id))
        .unwrap();
    assert_eq!(filed.as_deref(), Some(topic.as_str()));
}

#[test]
fn the_chat_frame_takes_topic_and_confirm_drop_and_old_frames_still_parse() {
    let new: ClientMsg = serde_json::from_str(
        r#"{"type":"chat","content":"hi","thread_id":"t","topic":"site","confirm_drop":true}"#,
    )
    .unwrap();
    assert!(matches!(
        new,
        ClientMsg::Chat { topic: Some(t), confirm_drop: true, .. } if t == "site"
    ));
    let old: ClientMsg =
        serde_json::from_str(r#"{"type":"chat","content":"hi","thread_id":"t"}"#).unwrap();
    assert!(matches!(
        old,
        ClientMsg::Chat {
            topic: None,
            confirm_drop: false,
            ..
        }
    ));
}

#[tokio::test]
async fn hqs_reply_is_filed_in_the_topic_its_question_was() {
    let state = state();
    let (thread, _, topic) = chat_with_topic(&state);
    turn_on(&state);
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
    {
        let mut r = record.lock().unwrap();
        r.observe(&SessionEvent::TextDelta("an answer".into()));
        r.set_topic(Some(topic.clone()));
    }
    let id = save_reply(&state.db, &thread, &record, None, false).expect("saved");
    let filed = state
        .db
        .with_conn(|c| hq_db::topics::filing::topic_id_of(c, &id))
        .unwrap();
    assert_eq!(filed.as_deref(), Some(topic.as_str()));
}

#[tokio::test]
async fn a_reply_that_read_a_topic_carries_a_from_chip_and_a_link() {
    let state = state();
    let (thread, _, topic) = chat_with_topic(&state);
    turn_on(&state);
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
    {
        let mut r = record.lock().unwrap();
        r.observe(&SessionEvent::TextDelta("Site is on track.".into()));
        for (tool, result) in [
            (
                "topic_read",
                json!({"topic_id": topic, "summary": "x"}).to_string(),
            ),
            // The same topic twice, and a tool that is not a topic read, add nothing more.
            ("history_restore", json!({"topic_id": topic}).to_string()),
            ("web_fetch", json!({"topic_id": "t-forged"}).to_string()),
        ] {
            r.observe(&SessionEvent::ToolEnd {
                tool_name: tool.into(),
                tool_call_id: tool.into(),
                result: result.clone(),
            });
        }
    }
    let id = save_reply(&state.db, &thread, &record, None, false).expect("saved");
    let (meta, linked): (Option<String>, i64) = state
        .db
        .with_conn(|c| {
            let meta = c.query_row(
                "SELECT meta FROM chat_messages WHERE message_id = ?1",
                [&id],
                |r| r.get(0),
            )?;
            let n = c.query_row(
                "SELECT COUNT(*) FROM topic_links WHERE message_id = ?1",
                [&id],
                |r| r.get(0),
            )?;
            Ok((meta, n))
        })
        .unwrap();
    let meta: serde_json::Value = serde_json::from_str(&meta.unwrap()).unwrap();
    let chips = meta["from_topics"].as_array().unwrap();
    assert_eq!(chips.len(), 1, "{meta}");
    assert_eq!(chips[0]["id"], topic);
    assert_eq!(chips[0]["tag"], "site");
    assert_eq!(chips[0]["name"], "Site");
    assert_eq!(linked, 1);
}

#[test]
fn a_topic_change_by_hq_tells_every_device_and_a_refusal_or_another_tool_does_not() {
    let state = state();
    let (thread, _, topic) = chat_with_topic(&state);
    turn_on(&state);
    let tag = state
        .db
        .with_conn(|c| Ok(hq_db::topics::store::get(c, &topic)?.unwrap().tag))
        .unwrap();
    let done = json!({"done": "unfold", "topic": tag, "event": 7}).to_string();
    let frame: serde_json::Value = serde_json::from_str(
        &crate::topic_send::sync_after_tool(&state.db, &thread, "topic_manage", &done)
            .expect("a change is announced"),
    )
    .unwrap();
    assert_eq!(frame["type"], "topics:sync");
    assert_eq!(frame["thread_id"], thread);
    assert_eq!(frame["topic_ids"], json!([topic]));
    let refused = json!({"error": "not settled"}).to_string();
    assert!(
        crate::topic_send::sync_after_tool(&state.db, &thread, "topic_manage", &refused).is_none()
    );
    assert!(crate::topic_send::sync_after_tool(&state.db, &thread, "web_fetch", &done).is_none());
}

#[tokio::test]
async fn notes_a_turn_used_in_its_topic_are_noted_as_seen_but_never_private_or_missing_ones() {
    let state = state();
    let (thread, _, topic) = chat_with_topic(&state);
    turn_on(&state);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Notes")).unwrap();
    std::fs::create_dir_all(dir.path().join("_system")).unwrap();
    std::fs::write(dir.path().join("Notes/Brief.md"), "brief").unwrap();
    std::fs::write(dir.path().join("_system/SOUL.md"), "private").unwrap();
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
    {
        let mut r = record.lock().unwrap();
        r.set_vault(dir.path().to_path_buf());
        r.set_focus_topic(Some(topic.clone()));
        r.observe(&SessionEvent::TextDelta("done".into()));
        for (i, (tool, path)) in [
            ("vault_read", "Notes/Brief.md"),
            ("vault_read", "./Notes/Brief.md"),
            ("vault_read", "_system/SOUL.md"),
            ("vault_read", "Notes/Missing.md"),
            ("vault_read", "../outside.md"),
            ("web_fetch", "Notes/Brief.md"),
        ]
        .into_iter()
        .enumerate()
        {
            r.observe(&SessionEvent::ToolStart {
                tool_name: tool.into(),
                tool_call_id: format!("c{i}"),
                arguments: json!({ "path": path }),
            });
        }
    }
    save_reply(&state.db, &thread, &record, None, false).expect("saved");
    let seen: Vec<(String, i64)> = state
        .db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT ref, weight FROM topic_edges WHERE topic_id = ?1 AND kind = 'note_seen'",
            )?;
            Ok(stmt
                .query_map([&topic], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert_eq!(seen, vec![("Notes/Brief.md".to_string(), 1)]);
}

#[tokio::test]
async fn a_turn_with_no_routed_topic_notes_nothing() {
    let state = state();
    let (thread, _, _) = chat_with_topic(&state);
    turn_on(&state);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Brief.md"), "brief").unwrap();
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
    {
        let mut r = record.lock().unwrap();
        r.set_vault(dir.path().to_path_buf());
        r.observe(&SessionEvent::TextDelta("done".into()));
        r.observe(&SessionEvent::ToolStart {
            tool_name: "vault_read".into(),
            tool_call_id: "c".into(),
            arguments: json!({ "path": "Brief.md" }),
        });
    }
    save_reply(&state.db, &thread, &record, None, false).expect("saved");
    let n: i64 = state
        .db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM topic_edges", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 0);
}
