//! The list with settled topics (`#tag` headers) and neighbouring quiet cards (groups).

use rusqlite::Connection;

use super::actions::{self, Ctx};
use super::testkit::{main_with_messages, migrated};
use super::view::{Dir, Mode, page};
use super::wire::{Item, Target, ViewKind};

fn owner() -> Ctx<'static> {
    Ctx::owner(None)
}

fn label(i: &Item) -> String {
    match i {
        Item::Message { message, .. } => format!(
            "m{}",
            message.message.content.trim_start_matches("message ")
        ),
        Item::Card { topic, count, .. } => format!("card:{}:{count}", topic.tag),
        Item::Marker { topic, .. } => format!("marker:{}", topic.tag),
        Item::TagHeader {
            topic,
            message_count,
            ..
        } => format!("#{}:{message_count}", topic.tag),
        Item::Group { count, .. } => format!("group:{count}"),
    }
}

fn kinds(conn: &Connection, thread: &str, limit: usize) -> Vec<String> {
    page(conn, thread, &Mode::Topics, &Dir::Newest, limit)
        .unwrap()
        .items
        .iter()
        .map(label)
        .collect()
}

fn fold(conn: &Connection, m: &[String], which: &[usize], name: &str) -> String {
    let ids: Vec<String> = which.iter().map(|i| m[*i].clone()).collect();
    let out = actions::fold(conn, &ids, &Target::New { name: name.into() }, owner()).unwrap();
    out.topics[0].id.clone()
}

#[test]
fn a_settled_topics_stretches_read_at_their_own_time_under_a_tag_header() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 10);
    let topic = fold(&conn, &m, &[1, 2], "Fees");
    actions::fold(
        &conn,
        &[m[6].clone(), m[7].clone()],
        &Target::Topic { id: topic.clone() },
        owner(),
    )
    .unwrap();
    assert_eq!(
        kinds(&conn, &thread, 100),
        [
            "m0",
            "marker:fees",
            "m3",
            "m4",
            "m5",
            "card:fees:2",
            "m8",
            "m9"
        ]
    );
    actions::settle(&conn, &topic, owner()).unwrap();
    let view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 100).unwrap();
    assert_eq!(
        view.view,
        ViewKind::Topics,
        "headers make it a topics list even with no card"
    );
    let got: Vec<String> = view.items.iter().map(label).collect();
    assert_eq!(
        got,
        [
            "m0", "#fees:4", "m1", "m2", "m3", "m4", "m5", "#fees:4", "m6", "m7", "m8", "m9"
        ],
        "no card, no marker, a header above each stretch only"
    );
    if let Item::TagHeader { settled_at, .. } = &view.items[1] {
        assert!(settled_at.is_some());
    } else {
        panic!("expected a header");
    }
}

#[test]
fn bringing_a_settled_topic_back_returns_its_card_where_it_was() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 8);
    let topic = fold(&conn, &m, &[1, 2, 3], "Fees");
    actions::settle(&conn, &topic, owner()).unwrap();
    assert!(kinds(&conn, &thread, 100).contains(&"#fees:3".to_string()));
    actions::bring_back(&conn, &topic, owner()).unwrap();
    assert_eq!(
        kinds(&conn, &thread, 100),
        ["m0", "card:fees:3", "m4", "m5", "m6", "m7"]
    );
}

#[test]
fn paging_a_settled_topic_never_splits_a_header_from_its_message() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 8);
    let topic = fold(&conn, &m, &[2, 3], "Fees");
    actions::settle(&conn, &topic, owner()).unwrap();
    let whole = kinds(&conn, &thread, 100);
    for limit in 1..=5 {
        let mut pages: Vec<Vec<String>> = Vec::new();
        let mut view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, limit).unwrap();
        loop {
            pages.insert(0, view.items.iter().map(label).collect());
            let Some(c) = view.older.clone() else { break };
            let pos = super::view::Pos::decode(&c).unwrap();
            view = page(&conn, &thread, &Mode::Topics, &Dir::Before(pos), limit).unwrap();
        }
        let joined: Vec<String> = pages.into_iter().flatten().collect();
        assert_eq!(joined, whole, "limit {limit}");
    }
}

#[test]
fn neighbouring_quiet_cards_collapse_into_one_row_and_a_lone_card_does_not() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 14);
    fold(&conn, &m, &[1, 2], "Alpha");
    fold(&conn, &m, &[3, 4], "Beta");
    fold(&conn, &m, &[5, 6], "Gamma");
    fold(&conn, &m, &[9, 10], "Delta");
    let got = kinds(&conn, &thread, 100);
    assert_eq!(
        got,
        [
            "m0",
            "group:3",
            "m7",
            "m8",
            "card:delta:2",
            "m11",
            "m12",
            "m13"
        ]
    );
    let view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 100).unwrap();
    let Item::Group {
        topics,
        fold_ids,
        count,
        ..
    } = &view.items[1]
    else {
        panic!("expected a group");
    };
    assert_eq!((*count, fold_ids.len()), (3, 3));
    let names: Vec<&str> = topics.iter().map(|t| t.tag.as_str()).collect();
    assert_eq!(names, ["gamma", "beta", "alpha"], "newest first");
}

#[test]
fn a_group_is_the_same_group_whichever_page_shows_it() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 12);
    fold(&conn, &m, &[1, 2], "Alpha");
    fold(&conn, &m, &[3, 4], "Beta");
    fold(&conn, &m, &[5, 6], "Gamma");
    let whole = kinds(&conn, &thread, 100);
    assert_eq!(whole, ["m0", "group:3", "m7", "m8", "m9", "m10", "m11"]);
    for limit in 1..=4 {
        let mut seen: Vec<String> = Vec::new();
        let mut view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, limit).unwrap();
        loop {
            let mut here: Vec<String> = view.items.iter().map(label).collect();
            here.extend(seen);
            seen = here;
            let Some(c) = view.older.clone() else { break };
            let pos = super::view::Pos::decode(&c).unwrap();
            view = page(&conn, &thread, &Mode::Topics, &Dir::Before(pos), limit).unwrap();
        }
        assert_eq!(seen, whole, "limit {limit}");
    }
}
