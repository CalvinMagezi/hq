//! A pasted secret leaves every stored copy, and the search index no longer finds it.

use hq_db::chat_search::{self, Filters};
use hq_db::secret_scrub::{PLACEHOLDER, ScrubError, Selector, scrub_secret};
use hq_db::thread_folds::{self, NewFold};
use hq_db::{Database, chat};
use rusqlite::Connection;

/// Synthetic, built from parts so no scanner reads the source as a real key.
fn secret() -> String {
    format!("{}{}", "sk-", "synthetic0123456789abcdefABCDEF")
}

struct Fixture {
    db: Database,
    thread: String,
    message: String,
}

fn fixture() -> Fixture {
    let db = Database::open_memory().unwrap();
    let secret = secret();
    let (thread, message) = db
        .with_conn(|c| {
            let t = chat::create_thread(c, "t", "user", "user")?;
            let first = chat::add_message(c, &t.thread_id, "user", "hello there")?;
            let m = chat::add_message(
                c,
                &t.thread_id,
                "user",
                &format!("use this key {secret} for the deploy\nsecond line stays"),
            )?;
            let reply = chat::add_message_with_meta(
                c,
                &t.thread_id,
                "assistant",
                &format!("I will export {secret} now"),
                Some(&serde_json::json!({"tools": [{"name": "bash", "args": {"cmd": format!("echo {secret}")}}]})),
            )?;
            thread_folds::insert(
                c,
                &NewFold {
                    thread_id: &t.thread_id,
                    tier: 1,
                    first_msg_id: &first.message_id,
                    last_msg_id: &reply.message_id,
                    message_count: 3,
                    summary: &format!("Owner shared {secret} for the deploy"),
                    source_tokens: 10,
                    summary_tokens: 5,
                    tainted: false,
                    model: "test",
                },
            )?;
            c.execute(
                "INSERT INTO memories (source, harness, raw_text, summary, content, created_at, importance) \
                 VALUES ('t', 't', ?1, ?1, ?1, '2026-01-01T00:00:00Z', 0.5)",
                [format!("deploy key is {secret}")],
            )?;
            c.execute(
                "INSERT INTO tool_usage (tool_name, agent_name, session_id, timestamp, success, error_msg) \
                 VALUES ('bash', 'a', 's', 1, 0, ?1)",
                [format!("auth failed for {secret}")],
            )?;
            Ok((t.thread_id, m.message_id))
        })
        .unwrap();
    Fixture {
        db,
        thread,
        message,
    }
}

fn dump(conn: &Connection) -> String {
    let mut out = String::new();
    for (table, col) in [
        ("chat_messages", "content"),
        ("chat_messages", "meta"),
        ("thread_folds", "summary"),
        ("memories", "content"),
        ("memories", "raw_text"),
        ("memories", "summary"),
        ("tool_usage", "error_msg"),
    ] {
        let mut stmt = conn
            .prepare(&format!("SELECT COALESCE({col}, '') FROM {table}"))
            .unwrap();
        for row in stmt.query_map([], |r| r.get::<_, String>(0)).unwrap() {
            out.push_str(&row.unwrap());
            out.push('\n');
        }
    }
    out
}

fn filters() -> Filters {
    Filters {
        limit: 20,
        ..Filters::default()
    }
}

#[test]
fn auto_scrub_removes_the_secret_from_every_store_and_every_index() {
    let f = fixture();
    let secret = secret();
    let report =
        f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &Selector::Auto)))
            .unwrap()
            .unwrap();

    assert_eq!((report.folds, report.memories), (1, 1));
    assert_eq!(
        report.tool_logs, 2,
        "the recorded tool call and the tool error"
    );
    assert!(report.reminder.contains("Rotate"));

    f.db.with_conn(|c| {
        assert!(!dump(c).contains(&secret), "a stored copy survived");
        let raw_hits: i64 = c.query_row(
            "SELECT COUNT(*) FROM chat_fts WHERE chat_fts MATCH 'synthetic0123456789abcdefABCDEF'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(raw_hits, 0);
        let fold_hits: i64 = c.query_row(
            "SELECT COUNT(*) FROM fold_fts WHERE fold_fts MATCH 'synthetic0123456789abcdefABCDEF'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(fold_hits, 0);
        let mem_hits: i64 = c.query_row(
            "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'synthetic0123456789abcdefABCDEF'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(mem_hits, 0);
        // What session_search reads: nothing for the secret, and the rest of the message is kept.
        assert!(chat_search::search_messages(c, &secret, &filters())?.is_empty());
        assert!(chat_search::search_folds(c, &secret, &filters())?.is_empty());
        let kept = chat_search::search_messages(c, "second line stays", &filters())?;
        assert_eq!(kept.len(), 1);
        assert!(kept[0].message.content.contains(PLACEHOLDER));
        Ok(())
    })
    .unwrap();
}

#[test]
fn selector_mode_finds_the_span_from_its_neighbours_alone() {
    let f = fixture();
    let selector = Selector::Span {
        line_index: Some(0),
        prefix: Some("use this key ".into()),
        suffix: Some(" for the deploy".into()),
    };
    let report =
        f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &selector)))
            .unwrap()
            .unwrap();
    assert_eq!(report.memories, 1);
    f.db.with_conn(|c| {
        assert!(!dump(c).contains(&secret()));
        Ok(())
    })
    .unwrap();
}

#[test]
fn full_message_replaces_the_whole_message() {
    let f = fixture();
    f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &Selector::FullMessage)))
        .unwrap()
        .unwrap();
    f.db.with_conn(|c| {
        let content: String = c.query_row(
            "SELECT content FROM chat_messages WHERE message_id = ?1",
            [&f.message],
            |r| r.get(0),
        )?;
        assert_eq!(content, hq_db::secret_scrub::REMOVED_MESSAGE);
        assert!(!dump(c).contains(&secret()));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_selector_that_carries_the_secret_is_refused() {
    let f = fixture();
    let selector = Selector::Span {
        line_index: None,
        prefix: Some(secret()),
        suffix: None,
    };
    let err =
        f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &selector)))
            .unwrap()
            .unwrap_err();
    assert!(matches!(err, ScrubError::BadSelector(_)));
    f.db.with_conn(|c| {
        assert!(
            dump(c).contains(&secret()),
            "a refused call must change nothing"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn unknown_message_and_secretless_message_are_errors() {
    let f = fixture();
    f.db.with_conn(|c| {
        assert_eq!(
            scrub_secret(c, "nope", &Selector::Auto).unwrap_err(),
            ScrubError::MessageNotFound
        );
        let plain = chat::add_message(c, &f.thread, "user", "just words, no key")?;
        assert_eq!(
            scrub_secret(c, &plain.message_id, &Selector::Auto).unwrap_err(),
            ScrubError::NothingFound
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_prefix_only_selector_skips_the_spaces_after_it() {
    let f = fixture();
    let selector = Selector::Span {
        line_index: Some(0),
        prefix: Some("use this key".into()),
        suffix: None,
    };
    f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &selector)))
        .unwrap()
        .unwrap();
    f.db.with_conn(|c| {
        assert!(!dump(c).contains(&secret()));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_short_id_prefix_never_matches_by_wildcard() {
    let f = fixture();
    let report =
        f.db.with_conn(|c| Ok(scrub_secret(c, "%_%_%_%_%_%_", &Selector::Auto)))
            .unwrap();
    assert_eq!(report.unwrap_err(), ScrubError::MessageNotFound);
}

#[test]
fn off_the_record_messages_add_no_search_row() {
    let f = fixture();
    f.db.with_conn(|c| {
        c.execute(
            "UPDATE chat_messages SET off_record = 1 WHERE message_id = ?1",
            [&f.message],
        )?;
        Ok(())
    })
    .unwrap();
    let report =
        f.db.with_conn(|c| Ok(scrub_secret(c, &f.message, &Selector::Auto)))
            .unwrap()
            .unwrap();
    // Only the indexed echoes count; the off-record target itself is not in the index.
    assert_eq!(report.search_rows, report.messages - 1);
}
