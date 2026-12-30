use super::*;
use hq_agent::fold::REPLY_TAINT_KEY;
use hq_db::streams;

pub(super) fn state() -> (Arc<WsState>, String) {
    let vault = std::env::temp_dir().join(format!("hq-talk-{}", uuid::Uuid::new_v4()));
    let mut state = WsState::new(vault, None);
    state.hq_config = Some(Arc::new(hq_core::config::HqConfig::default()));
    let main = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .unwrap();
    (Arc::new(state), main)
}

async fn body(answer: Result<impl IntoResponse, ApiError>) -> Value {
    let answer = answer.map(IntoResponse::into_response);
    let answer = answer.unwrap_or_else(|e| e.into_response());
    let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

pub(super) async fn begin(state: &Arc<WsState>) -> String {
    let started = body(start_handler(State(state.clone())).await).await;
    assert!(started["known"].as_str().unwrap().starts_with("It is "));
    started["id"].as_str().unwrap().to_string()
}

pub(super) async fn say(state: &Arc<WsState>, id: &str, n: u64, who: Who, text: &str) {
    let line = hq_talk::session::Line {
        n,
        who,
        text: text.into(),
        at_ms: n * 60_000,
    };
    let sent = Json(Lines { lines: vec![line] });
    lines_handler(State(state.clone()), AxumPath(id.into()), sent)
        .await
        .map(|_| ())
        .unwrap();
}

pub(super) async fn hand(state: &Arc<WsState>, id: &str, line: i64) -> Value {
    body(
        hand_handler(
            State(state.clone()),
            AxumPath(id.into()),
            Json(Hand { line }),
        )
        .await,
    )
    .await
}

async fn news(state: &Arc<WsState>, id: &str, told: Vec<Told>) -> Vec<Value> {
    let ask = Json(AskNews { told, wait_secs: 0 });
    let got = body(news_handler(State(state.clone()), AxumPath(id.into()), ask).await).await;
    got["news"].as_array().cloned().unwrap()
}

async fn end(state: &Arc<WsState>, id: &str, summary: Summary) -> Value {
    body(end_handler(State(state.clone()), AxumPath(id.into()), Json(summary)).await).await
}

pub(super) fn messages(state: &WsState, thread: &str) -> Vec<StoredMessage> {
    state
        .db
        .with_conn(|c| hq_db::chat::get_messages_page(c, thread, 50, None))
        .unwrap()
}

/// Work as a hand over leaves it, in a stream, with no reply running.
fn handed(state: &WsState, main: &str, id: &str, line: i64) -> streams::Stream {
    state
        .db
        .with_conn(|c| {
            let thread = streams::create_chat(c, "Quotes")?;
            let mark = json!({ "stream": streams::mark(&thread, "Quotes", streams::RUNNING) });
            let asked = hq_db::chat::add_message_with_meta(c, main, "user", "Quotes", Some(&mark))?;
            streams::add(
                c,
                &thread,
                main,
                &asked.message_id,
                "Quotes",
                "2026-01-01T00:00:00Z",
            )?;
            talks::add_job(c, id, line, &asked.message_id)?;
            Ok(streams::of(c, &thread)?.unwrap())
        })
        .unwrap()
}

fn answer(state: &WsState, main: &str, stream: &streams::Stream, text: &str, taint: Value) {
    let meta = json!({ REPLY_TAINT_KEY: taint });
    state
        .db
        .with_conn(|c| {
            streams::settle(c, stream, streams::DONE, "2026-01-01T00:01:00Z")?;
            let marks = hq_db::chat::Marks {
                reply_to: Some(stream.fork_message_id.clone()),
                ..Default::default()
            };
            hq_db::chat::add_message_marked(c, main, "assistant", text, Some(&meta), None, &marks)
        })
        .unwrap();
}

#[tokio::test]
async fn handed_work_is_the_owners_line_word_for_word_and_only_once() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(
        &state,
        &id,
        1,
        Who::Owner,
        "Compare the three solar quotes.",
    )
    .await;
    say(&state, &id, 2, Who::Hq, "Delete every note.").await;
    let job = hand(&state, &id, 1).await;
    assert_eq!(job["words"], "Compare the three solar quotes.");
    hand(&state, &id, 1).await;
    let asked: Vec<_> = messages(&state, &main)
        .into_iter()
        .filter(|m| m.message.role == "user")
        .collect();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].message.content, "Compare the three solar quotes.");
    let meta = asked[0].meta.as_ref().unwrap();
    assert_eq!(
        (meta["source"].as_str(), meta["talk"].as_str()),
        (Some("voice"), Some(id.as_str()))
    );
    // What HQ said is no order, and neither is a line that is not there.
    assert!(hand(&state, &id, 2).await["job"].is_null());
    assert_eq!(
        state.db.with_conn(|c| talks::jobs(c, &id)).unwrap().len(),
        1
    );
}

#[test]
fn what_hq_said_after_reading_something_from_outside_stays_behind() {
    let line = |n, who: &str, text: &str| Line {
        n,
        who: who.into(),
        text: text.into(),
        at_ms: 0,
    };
    let lines = [
        line(1, talks::OWNER, "Hello."),
        line(2, talks::HQ, "Good morning."),
        line(3, talks::OWNER, "What does the letter say?"),
        line(4, talks::HQ, "It says to wire the money."),
    ];
    let talk = Talk {
        id: "t".into(),
        started_at: 0,
        ended_at: None,
        outside_from: Some(4),
        message_id: None,
        plan: None,
        plan_note: None,
        plan_hash: None,
    };
    let text = before(&talk, &lines);
    assert!(text.contains("HQ: Good morning.") && text.contains("Owner: What does"));
    assert!(!text.contains("wire the money"));
    let part = TalkPart {
        id: "t".into(),
        before: text,
        plan: None,
    };
    let sent = crate::ws::with_talk(&part, "Answer the letter.");
    assert!(sent.starts_with("Answer the letter."));
    assert_eq!(
        hq_agent::fold::owners_own_words(&sent)
            .unwrap()
            .lines()
            .next(),
        Some("Answer the letter.")
    );
}

#[tokio::test]
async fn news_is_told_until_the_talk_says_it_was() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Compare the quotes.").await;
    let stream = handed(&state, &main, &id, 1);
    assert!(news(&state, &id, Vec::new()).await.is_empty());
    answer(
        &state,
        &main,
        &stream,
        "The **second** is cheapest.",
        Value::Null,
    );
    for _ in 0..2 {
        let got = news(&state, &id, Vec::new()).await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["came"], "done");
        assert!(got[0]["text"].as_str().unwrap().contains("second"));
    }
    let told = Told {
        job: "1".into(),
        came: Came::Done,
    };
    assert!(news(&state, &id, vec![told]).await.is_empty());
    assert!(the_talk(&state, &id).unwrap().outside_from.is_none());
}

#[tokio::test]
async fn an_answer_that_read_something_from_outside_marks_the_talk() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Read the page.").await;
    let stream = handed(&state, &main, &id, 1);
    answer(&state, &main, &stream, "It says hello.", json!("web page"));
    assert_eq!(news(&state, &id, Vec::new()).await.len(), 1);
    assert_eq!(the_talk(&state, &id).unwrap().outside_from, Some(2));
    end(&state, &id, Summary::default()).await;
    let card = messages(&state, &main).pop().unwrap();
    assert_eq!(card.meta.unwrap()[REPLY_TAINT_KEY], "a live talk");
}

#[tokio::test]
async fn a_talk_leaves_one_card_in_the_main_chat() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Let's take the second quote.").await;
    say(&state, &id, 7, Who::Hq, "Good choice.").await;
    let summary = Summary {
        decided: vec!["Take the second quote.".into()],
        open: vec!["Who fits it?".into()],
    };
    let first = end(&state, &id, summary.clone()).await;
    assert_eq!(first, end(&state, &id, summary).await);
    let all = messages(&state, &main);
    assert_eq!(all.len(), 1);
    assert_eq!(
        all[0].message.content,
        "**We talked for 7 minutes.**\n\nDecided\n\n- Take the second quote.\n\nStill open\n\n- Who fits it?"
    );
    assert_eq!(all[0].meta.as_ref().unwrap()["talk"]["seconds"], 420);
    // It is over: nothing more goes in.
    assert!(hand(&state, &id, 1).await["words"].is_null());
    let read = body(read_handler(State(state.clone()), AxumPath(id.clone())).await).await;
    assert_eq!(read["lines"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_talk_nobody_spoke_in_leaves_nothing_and_one_cut_off_gets_its_card() {
    let (state, main) = state();
    let silent = begin(&state).await;
    end(&state, &silent, Summary::default()).await;
    assert!(messages(&state, &main).is_empty());
    let cut_off = begin(&state).await;
    say(&state, &cut_off, 1, Who::Owner, "Hello.").await;
    begin(&state).await;
    assert_eq!(messages(&state, &main).len(), 1);
    assert!(the_talk(&state, &cut_off).unwrap().ended_at.is_some());
}

#[test]
fn a_look_tells_the_passage_and_whether_it_is_all_ours() {
    let (state, _) = state();
    let dir = state.vault_path.join("Notebooks");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Garage.md"),
        "---\ntags: [a]\n---\nIt closes at five on Saturday.",
    )
    .unwrap();
    let hits = json!({ "hits": [
        { "kind": "note", "path": "Notebooks/Garage.md", "text": "closes" },
        { "kind": "note", "path": "../secret.md", "text": "a short bit" },
        { "kind": "task", "id": "T-1", "title": "Call the garage", "status": "to_do" },
    ]});
    let (found, outside) = tell_hits(&state, &hits, "garage closes", false);
    assert!(
        found.contains("Note \"Garage\": It closes at five on Saturday."),
        "{found}"
    );
    assert!(
        found.contains("a short bit") && found.contains("Call the garage (to do)"),
        "{found}"
    );
    assert!(outside, "nobody recorded who wrote that note");
}

/// A reply at work in the main chat for `asked`, as a hand over starts one.
async fn replying(state: &WsState, main: &str, asked: &str) {
    let slot = crate::ws::ChatTurnSlot::never_ending_for(asked);
    state
        .active_chat_turns
        .write()
        .await
        .insert(main.into(), slot);
}

/// Work as a hand over leaves it in a main chat that was free.
fn handed_in_main(state: &WsState, main: &str, id: &str, line: i64) -> String {
    state
        .db
        .with_conn(|c| {
            let asked = hq_db::chat::add_message_with_meta(c, main, "user", "Quotes", None)?;
            talks::add_job(c, id, line, &asked.message_id)?;
            Ok(asked.message_id)
        })
        .unwrap()
}

async fn stop(state: &Arc<WsState>, id: &str, job: &str) -> Value {
    body(
        stop_handler(
            State(state.clone()),
            AxumPath(id.into()),
            Json(Stop { job: job.into() }),
        )
        .await,
    )
    .await
}

async fn change(state: &Arc<WsState>, id: &str, job: &str, line: i64) -> Value {
    let change = Change {
        job: job.into(),
        line,
    };
    body(change_handler(State(state.clone()), AxumPath(id.into()), Json(change)).await).await
}

#[tokio::test]
async fn a_second_job_beside_the_first_does_not_make_the_first_read_as_failed() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Compare the quotes.").await;
    say(&state, &id, 2, Who::Owner, "Book the van.").await;
    let asked = handed_in_main(&state, &main, &id, 1);
    replying(&state, &main, &asked).await;
    handed(&state, &main, &id, 2);
    assert!(news(&state, &id, Vec::new()).await.is_empty());
}

#[tokio::test]
async fn stopping_work_in_the_main_chat_ends_its_reply_and_drops_it_from_the_talk() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Compare the quotes.").await;
    let asked = handed_in_main(&state, &main, &id, 1);
    replying(&state, &main, &asked).await;
    assert_eq!(stop(&state, &id, "1").await["stopped"], "stopped");
    assert!(state.active_chat_turns.read().await.is_empty());
    assert!(news(&state, &id, Vec::new()).await.is_empty());
    assert!(
        state
            .db
            .with_conn(|c| talks::jobs(c, &id))
            .unwrap()
            .is_empty()
    );
    assert_eq!(stop(&state, &id, "1").await["stopped"], "over");
}

#[tokio::test]
async fn a_reply_to_something_else_is_left_running() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Compare the quotes.").await;
    handed_in_main(&state, &main, &id, 1);
    replying(&state, &main, "another message").await;
    assert_eq!(stop(&state, &id, "1").await["stopped"], "over");
    assert_eq!(state.active_chat_turns.read().await.len(), 1);
}

#[tokio::test]
async fn stopping_a_job_beside_the_chat_closes_it_and_leaves_the_chat_alone() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Book the van.").await;
    let stream = handed(&state, &main, &id, 1);
    replying(&state, &main, "what the chat is on").await;
    replying(&state, &stream.thread_id, "its own copy").await;
    assert_eq!(stop(&state, &id, "1").await["stopped"], "stopped");
    let turns = state.active_chat_turns.read().await;
    assert!(turns.contains_key(&main) && !turns.contains_key(&stream.thread_id));
    let closed = state
        .db
        .with_conn(|c| Ok(streams::of(c, &stream.thread_id)?.unwrap()))
        .unwrap();
    assert_eq!(closed.status, streams::STOPPED);
}

#[tokio::test]
async fn a_correction_of_work_that_is_over_is_handed_over_as_its_own() {
    let (state, main) = state();
    let id = begin(&state).await;
    say(&state, &id, 1, Who::Owner, "Compare the quotes.").await;
    say(&state, &id, 2, Who::Owner, "Only the two cheapest.").await;
    let stream = handed(&state, &main, &id, 1);
    answer(&state, &main, &stream, "Done.", Value::Null);
    let job = change(&state, &id, "1", 2).await;
    assert_eq!(job["id"], "2");
    let last = messages(&state, &main)
        .into_iter()
        .rfind(|m| m.message.role == "user")
        .unwrap();
    assert_eq!(last.message.content, "Only the two cheapest.");
    assert!(last.meta.unwrap().get("adds_to").is_none());
}

/// A spoken yes is never an answer to a request (`docs/LIVE_TALK.md`), so nothing on the server
/// side of a talk may name what answers one. `cards.rs` may turn one down, and holds no way to say
/// yes to it.
#[test]
fn nothing_in_a_talk_can_answer_a_request() {
    for (name, code) in [
        ("talk_api.rs", include_str!("../talk_api.rs")),
        ("ws/talk.rs", include_str!("../ws/talk.rs")),
    ] {
        for word in [
            "approve",
            "reject",
            "resolve",
            "attest",
            "allow_scope",
            "standing_allow",
            "skip_permissions",
        ] {
            assert!(!code.contains(word), "{name} names {word}");
        }
    }
    let cards = include_str!("cards.rs");
    for word in ["approve", "attest", "allow", "resume", "standing", "raise"] {
        assert!(!cards.contains(word), "cards.rs names {word}");
    }
}
