//! The main thread, `recorded_via` and machine threads (migration 167).

use super::*;
use crate::chat_search::{Filters, search_messages};
use crate::chat_shelf::{self, Source};

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&conn).unwrap();
    conn
}

#[test]
fn there_is_one_main_thread_made_on_first_use() {
    let conn = db();
    assert!(
        find_main_thread(&conn).unwrap().is_none(),
        "not made by the migration"
    );
    let a = main_thread(&conn).unwrap();
    let b = main_thread(&conn).unwrap();
    assert_eq!(a.thread_id, b.thread_id);
    assert_eq!(a.thread_type, MAIN_THREAD_TYPE);
    let second = conn.execute(
        "INSERT INTO chat_threads (thread_id, title, thread_type, initiated_by, status, created_at, updated_at)
         VALUES ('x', 'x', 'main', 'user', 'active', '2026-01-01', '2026-01-01')",
        [],
    );
    assert!(second.is_err(), "the index refuses a second main thread");
}

#[test]
fn the_main_thread_cannot_be_made_private_but_other_chats_can() {
    let conn = db();
    let main = main_thread(&conn).unwrap().thread_id;
    assert!(set_thread_private(&conn, &main, true).is_err());
    assert!(!thread_is_private(&conn, &main));
    assert!(
        set_thread_private(&conn, &main, false).unwrap(),
        "opening it is harmless"
    );
    let other = create_thread(&conn, "Clinic", "user", "web")
        .unwrap()
        .thread_id;
    assert!(set_thread_private(&conn, &other, true).unwrap());
    assert!(is_main_thread(&conn, &main).unwrap());
    assert!(!is_main_thread(&conn, &other).unwrap());
}

#[test]
fn the_main_thread_is_never_archived() {
    let conn = db();
    let main = main_thread(&conn).unwrap().thread_id;
    archive_thread(&conn, &main).unwrap();
    assert_eq!(get_thread(&conn, &main).unwrap().unwrap().status, "active");
}

#[test]
fn a_message_keeps_where_it_was_recorded_and_unknown_places_are_dropped() {
    let conn = db();
    let main = main_thread(&conn).unwrap().thread_id;
    add_message_via(
        &conn,
        &main,
        "user",
        "from the phone",
        None,
        Some("android"),
    )
    .unwrap();
    add_message_via(&conn, &main, "user", "spoofed", None, Some("satellite")).unwrap();
    add_message(&conn, &main, "assistant", "older style").unwrap();
    let page = get_messages_page(&conn, &main, 10, None).unwrap();
    let via: Vec<_> = page.iter().map(|m| m.recorded_via.as_deref()).collect();
    assert_eq!(via, [Some("android"), None, None]);
}

#[test]
fn search_filters_by_where_a_message_was_recorded() {
    let conn = db();
    let main = main_thread(&conn).unwrap().thread_id;
    add_message_via(
        &conn,
        &main,
        "user",
        "school fees from telegram",
        None,
        Some("telegram"),
    )
    .unwrap();
    add_message_via(
        &conn,
        &main,
        "user",
        "school fees from the web",
        None,
        Some("web"),
    )
    .unwrap();
    let f = |platform: &str| Filters {
        platform: Some(platform.into()),
        limit: 10,
        ..Default::default()
    };
    let tg = search_messages(&conn, "school fees", &f("telegram")).unwrap();
    assert_eq!(tg.len(), 1);
    assert_eq!(tg[0].recorded_via, "telegram");
    // An older web chat with no recorded_via reads as its platform.
    let old = create_thread(&conn, "Old", "user", "web")
        .unwrap()
        .thread_id;
    add_message(&conn, &old, "user", "school fees last year").unwrap();
    let web = search_messages(&conn, "school fees", &f("web")).unwrap();
    assert_eq!(web.len(), 2);
}

#[test]
fn machine_threads_stay_out_of_the_list_search_and_shelf() {
    let conn = db();
    let machine = create_thread(&conn, "q", "mcp", MACHINE_THREAD_TYPE)
        .unwrap()
        .thread_id;
    add_message(
        &conn,
        &machine,
        "user",
        "summarise https://example.com/today",
    )
    .unwrap();
    let main = main_thread(&conn).unwrap().thread_id;
    add_message(&conn, &main, "user", "see https://example.com/mine").unwrap();

    let listed: Vec<_> = list_threads(&conn, 10, 0, None)
        .unwrap()
        .into_iter()
        .map(|t| t.thread_id)
        .collect();
    assert_eq!(listed, std::slice::from_ref(&main));

    let all = Filters {
        limit: 10,
        ..Default::default()
    };
    let hits = search_messages(&conn, "example", &all).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message.thread_id, main);
    let inside = Filters {
        thread_id: Some(machine.clone()),
        limit: 10,
        ..Default::default()
    };
    assert_eq!(
        search_messages(&conn, "example", &inside).unwrap().len(),
        1,
        "its owner can still look inside"
    );

    let shelf = chat_shelf::rows(&conn, Source::Links, 10, false).unwrap();
    assert_eq!(shelf.len(), 1);
    assert_eq!(shelf[0].stored.message.thread_id, main);
}

#[test]
fn the_migration_retypes_only_threads_an_ask_opened_and_nobody_else_wrote_in() {
    let conn = db();
    let ask_only = create_thread(&conn, "q", "user", "user").unwrap().thread_id;
    let mixed = create_thread(&conn, "mine", "user", "user")
        .unwrap()
        .thread_id;
    let mcp = serde_json::json!({"source": {"kind": "mcp", "caller": "x"}});
    for (i, t) in [&ask_only, &mixed].into_iter().enumerate() {
        add_message_with_meta(&conn, t, "user", "asked", Some(&mcp)).unwrap();
        add_message(&conn, t, "assistant", "answer").unwrap();
        conn.execute(
            "INSERT INTO hq_asks (ask_id, thread_id, scope, mode, caller, fingerprint, created_at)
             VALUES (?1, ?2, 's', 'read', 'x', 'f', '2026-01-01')",
            params![format!("ask-{i}"), t],
        )
        .unwrap();
    }
    add_message(&conn, &mixed, "user", "the owner wrote here too").unwrap();
    // A broken meta must not stop the migration.
    conn.execute(
        "UPDATE chat_messages SET meta = '{not json' WHERE thread_id = ?1 AND role = 'assistant'",
        [&mixed],
    )
    .unwrap();

    let sql = include_str!("../../sql/167_main_thread.sql");
    let retype = &sql[sql.find("UPDATE chat_threads").unwrap()..];
    conn.execute_batch(retype).unwrap();

    let kind = |t: &str| get_thread(&conn, t).unwrap().unwrap().thread_type;
    assert_eq!(kind(&ask_only), MACHINE_THREAD_TYPE);
    assert_eq!(kind(&mixed), "user");
}
