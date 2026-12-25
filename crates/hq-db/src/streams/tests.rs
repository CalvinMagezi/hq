use super::*;
use crate::Database;
use crate::chat;

const NOW: &str = "2026-01-01T00:00:00Z";

/// A stream started from a message in the main chat.
fn started(c: &Connection) -> Result<Stream> {
    let main = chat::main_thread(c)?.thread_id;
    let thread = create_chat(c, "Book the van")?;
    let meta = json!({ META_KEY: mark(&thread, "Book the van", RUNNING) });
    let asked = chat::add_message_with_meta(c, &main, "user", "Book the van", Some(&meta))?;
    add(c, &thread, &main, &asked.message_id, "Book the van", NOW)?;
    Ok(of(c, &thread)?.expect("just added"))
}

fn marked(c: &Connection, stream: &Stream) -> Result<String> {
    Ok(c.query_row(
        "SELECT json_extract(meta, '$.stream.status') FROM chat_messages WHERE message_id = ?1",
        [&stream.fork_message_id],
        |r| r.get(0),
    )?)
}

#[test]
fn a_stream_ends_once_and_its_message_says_how() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let stream = started(c)?;
        assert!(stream.open());
        assert_eq!(running_count(c)?, 1);
        assert!(settle(c, &stream, WAITING, NOW)?);
        assert_eq!(marked(c, &stream)?, WAITING);
        assert_eq!(running_count(c)?, 0);
        assert_eq!(unfinished(c)?.len(), 1);
        assert!(settle(c, &stream, DONE, NOW)?);
        assert!(!settle(c, &stream, FAILED, NOW)?);
        assert_eq!(marked(c, &stream)?, DONE);
        assert!(unfinished(c)?.is_empty());
        assert!(reopen(c, &stream)?);
        assert!(!reopen(c, &stream)?);
        assert_eq!(marked(c, &stream)?, RUNNING);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_stream_is_one_of_the_owners_chats_and_is_listed_nowhere() {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        let main = chat::main_thread(c)?.thread_id;
        let stream = started(c)?;
        let t = stream.thread_id.as_str();
        assert_eq!(home_of(c, t)?, main);
        assert_eq!(home_of(c, &main)?, main);
        assert!(chat::is_owner_thread(c, t)?);
        assert!(chat::owner_thread_ids(c)?.contains(&stream.thread_id));
        let shared = chat::allow_scope(c, &format!("web:{t}"));
        assert_eq!(shared, format!("web:{main}"));
        assert!(
            chat::list_threads(c, 50, 0, None)?
                .iter()
                .all(|row| row.thread_id != t)
        );
        chat::archive_thread(c, t)?;
        assert_eq!(chat::get_thread(c, t)?.unwrap().status, "active");
        assert!(chat::set_thread_private(c, t, true).is_err());
        // Over and reported: its approvals no longer count against the owner's chats.
        settle(c, &stream, DONE, NOW)?;
        assert!(!chat::owner_thread_ids(c)?.contains(&stream.thread_id));
        Ok(())
    })
    .unwrap();
}
