use rusqlite::params;

use super::*;
use crate::topics::actions::{self, Ctx};
use crate::topics::testkit::{main_with_messages, migrated};
use crate::topics::view::{self, Dir, Mode};
use crate::topics::wire::{Item, Target, TopicState};
use crate::topics::{card, filing, work};

/// A topic made from two of the main chat's four messages: the main thread id and the topic id.
fn topic(conn: &Connection) -> (String, String) {
    let (main, ids) = main_with_messages(conn, 4);
    let out = actions::fold(
        conn,
        &ids[..2],
        &Target::New {
            name: "Website".into(),
        },
        Ctx::owner(None),
    )
    .unwrap();
    (main, out.topics[0].id.clone())
}

#[test]
fn a_topic_has_one_chat_and_only_a_topic_that_exists() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    assert!(open(&conn, "no-such-topic").unwrap().is_none());
    let first = open(&conn, &id).unwrap().unwrap();
    assert!(first.created);
    assert_ne!(first.thread_id, main);
    let again = open(&conn, "#website").unwrap().unwrap();
    assert_eq!(again.thread_id, first.thread_id);
    assert!(!again.created);
    assert!(crate::chat::is_owner_thread(&conn, &first.thread_id).unwrap());
    assert!(!crate::chat::is_main_thread(&conn, &first.thread_id).unwrap());
    assert_eq!(
        crate::chat::owner_thread_ids(&conn).unwrap(),
        vec![main, first.thread_id]
    );
}

#[test]
fn a_topic_chat_is_never_private_archived_or_listed_as_a_chat() {
    let conn = migrated();
    let (_, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    assert!(crate::chat::set_thread_private(&conn, &chat, true).is_err());
    crate::chat::archive_thread(&conn, &chat).unwrap();
    let thread = crate::chat::get_thread(&conn, &chat).unwrap().unwrap();
    assert_eq!(thread.status, "active");
    let listed = crate::chat::list_threads(&conn, 50, 0, None).unwrap();
    assert!(listed.iter().all(|t| t.thread_id != chat));
}

#[test]
fn what_is_written_there_is_filed_in_the_topic_and_wakes_it_but_not_off_the_record() {
    let conn = migrated();
    let (_, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    conn.execute(
        "UPDATE topics SET state = 'settled', settled_at = '2026-12-02T00:00:00+00:00' WHERE id = ?1",
        params![id],
    )
    .unwrap();
    let asked = crate::chat::add_message(&conn, &chat, "user", "fix the contact form").unwrap();
    let said = crate::chat::add_message(&conn, &chat, "assistant", "It sends now.").unwrap();
    for m in [&asked, &said] {
        assert_eq!(
            filing::topic_id_of(&conn, &m.message_id)
                .unwrap()
                .as_deref(),
            Some(id.as_str())
        );
    }
    assert_eq!(
        store::get(&conn, &id).unwrap().unwrap().state,
        TopicState::Open
    );
    let quiet = crate::chat::add_message_marked(
        &conn,
        &chat,
        "user",
        "between us",
        None,
        None,
        &crate::chat::Marks {
            off_record: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(filing::topic_id_of(&conn, &quiet.message_id).unwrap(), None);
    assert_eq!(last_reply_at(&conn, &chat).unwrap(), Some(said.created_at));
}

#[test]
fn the_topic_page_shows_both_and_the_main_list_shows_nothing_of_the_topic_chat() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let asked = crate::chat::add_message(&conn, &chat, "user", "fix the contact form").unwrap();
    let shown = |thread: &str, mode: Mode, dir: Dir| -> Vec<String> {
        view::page(&conn, thread, &mode, &dir, 50)
            .unwrap()
            .items
            .into_iter()
            .filter_map(|i| match i {
                Item::Message { message, .. } => Some(message.message.content.clone()),
                _ => None,
            })
            .collect()
    };
    let page = shown(&main, Mode::Topic(id.clone()), Dir::Newest);
    assert_eq!(page.len(), 3, "{page:?}");
    assert_eq!(page[2], "fix the contact form");
    let around = shown(
        &main,
        Mode::Topic(id.clone()),
        Dir::Around(asked.message_id.clone()),
    );
    assert!(around.contains(&"fix the contact form".to_string()));
    let listed = shown(&main, Mode::Topics, Dir::Newest);
    assert!(!listed.contains(&"fix the contact form".to_string()));
    assert_eq!(
        shown(&chat, Mode::Flat, Dir::Newest),
        vec!["fix the contact form"]
    );
}

#[test]
fn a_lookup_takes_its_topic_from_a_topic_chat_and_otherwise_from_the_main_chat() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let front = |from: Option<&str>| super::front_thread(&conn, from).unwrap();
    assert_eq!(front(Some(&chat)), Some(chat.clone()));
    assert_eq!(front(Some("another-chat")), Some(main.clone()));
    assert_eq!(front(None), Some(main));
}

#[test]
fn work_started_there_belongs_to_the_topic_and_the_model_is_told_which_it_is() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let front = work::topic_in_front(&conn, &chat, Utc::now()).unwrap();
    assert_eq!(front.map(|t| t.id), Some(id.clone()));
    let brief = card::for_topic_chat(&conn, &chat).unwrap().unwrap();
    assert!(brief.contains("\"Website\" (#website)"), "{brief}");
    assert!(brief.contains("Keep to this topic"), "{brief}");
    assert_eq!(card::for_topic_chat(&conn, &main).unwrap(), None);
    let helper = card::for_helper(&conn, &chat).unwrap();
    assert!(helper.is_none_or(|h| h.contains("#website")));
}

#[test]
fn a_merged_topics_chat_counts_as_the_topic_that_took_it_in() {
    let conn = migrated();
    let (_, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let main = crate::chat::main_thread(&conn).unwrap().thread_id;
    let other = store::create(&conn, &main, "Shop", store::NameSource::Owner, None).unwrap();
    actions::merge(&conn, &id, &other.id, Ctx::owner(None)).unwrap();
    assert_eq!(
        topic_of(&conn, &chat).unwrap().map(|t| t.id),
        Some(other.id)
    );
}

#[test]
fn allows_are_shared_with_the_main_chat_and_no_other() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let other = crate::chat::create_thread(&conn, "t", "user", "user")
        .unwrap()
        .thread_id;
    let main_scope = format!("web:{main}");
    assert_eq!(
        crate::chat::allow_scope(&conn, &format!("web:{chat}")),
        main_scope
    );
    for own in [format!("web:{other}"), main_scope.clone(), "web:new".into()] {
        assert_eq!(crate::chat::allow_scope(&conn, &own), own);
    }
    crate::fetch_sites::allow_whole_site(&conn, "example.com", &format!("web:{chat}")).unwrap();
    assert!(crate::fetch_sites::is_allowed(&conn, "example.com", &main_scope).unwrap());
}

#[test]
fn only_a_live_topics_chat_hears_about_what_it_started() {
    let conn = migrated();
    let (main, id) = topic(&conn);
    let chat = open(&conn, &id).unwrap().unwrap().thread_id;
    let to = |asked: Option<&str>| report_thread(&conn, asked).unwrap();
    assert_eq!(to(Some(&chat)), chat);
    assert_eq!(to(Some("some-other-chat")), main);
    assert_eq!(to(Some(&main)), main);
    assert_eq!(to(None), main);
    // The chat of a removed topic is nobody's to read results in.
    actions::remove(&conn, &id, Ctx::owner(None)).unwrap();
    assert_eq!(to(Some(&chat)), main);
}
