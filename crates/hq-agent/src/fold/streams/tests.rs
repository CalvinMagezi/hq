use serde_json::json;

use super::*;
use crate::fold::{REPLY_TAINT_KEY, load_view, owners_own_words};
use hq_db::chat;
use hq_db::streams;

fn history(db: &Database, thread: &str, cfg: &ContextFoldConfig) -> History {
    let own = history_from(db, thread, load_view(db, thread, cfg));
    seeded(db, thread, cfg, own)
}

/// A stream split off after one finished exchange and one that is still being answered.
fn split(db: &Database, reply_meta: Option<serde_json::Value>) -> (String, String) {
    db.with_conn(|c| {
        let main = chat::main_thread(c)?.thread_id;
        chat::add_message(c, &main, "user", "What is on today?")?;
        chat::add_message_with_meta(c, &main, "assistant", "Two calls.", reply_meta.as_ref())?;
        chat::add_message(c, &main, "user", "Review the pull request")?;
        let thread = streams::create_chat(c, "Book the van")?;
        let meta =
            json!({ streams::META_KEY: streams::mark(&thread, "Book the van", streams::RUNNING) });
        let asked = chat::add_message_with_meta(c, &main, "user", "Book the van", Some(&meta))?;
        let now = "2026-01-01T00:00:00Z";
        streams::add(c, &thread, &main, &asked.message_id, "Book the van", now)?;
        chat::add_message(c, &thread, "user", "Book the van")?;
        // What the main chat hears after the split is not part of the stream.
        chat::add_message(c, &main, "assistant", "The pull request is fine.")?;
        Ok((main, thread))
    })
    .unwrap()
}

#[test]
fn a_stream_sees_the_main_chat_up_to_its_start_and_then_its_own() {
    let db = Database::open_memory().unwrap();
    let cfg = ContextFoldConfig::default();
    let (_, thread) = split(&db, None);
    let texts: Vec<String> = history(&db, &thread, &cfg)
        .messages
        .into_iter()
        .map(|m| m.content)
        .collect();
    assert_eq!(
        texts,
        [
            "What is on today?",
            "Two calls.",
            "Review the pull request",
            SPLIT,
            "Book the van"
        ]
    );
    assert_eq!(owners_own_words(SPLIT), None);
}

#[test]
fn a_stream_starts_with_what_the_main_chat_read_from_outside() {
    let db = Database::open_memory().unwrap();
    let cfg = ContextFoldConfig::default();
    let tainted = json!({ REPLY_TAINT_KEY: "a web page" });
    let (_, thread) = split(&db, Some(tainted));
    assert_eq!(
        history(&db, &thread, &cfg).taint.as_deref(),
        Some("a web page")
    );
}

#[test]
fn the_main_chat_says_a_job_was_taken_aside() {
    let db = Database::open_memory().unwrap();
    let cfg = ContextFoldConfig::default();
    let (main, _) = split(&db, None);
    let messages = history(&db, &main, &cfg).messages;
    let asked = messages
        .iter()
        .find(|m| m.content.starts_with("Book the van"))
        .expect("the message that started the stream");
    assert!(
        asked.content.contains("a separate job"),
        "{}",
        asked.content
    );
}
