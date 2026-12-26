use rusqlite::{Connection, params};
use serde_json::json;

use super::actions::{self, ActionError, Ctx};
use super::testkit::{main_with_messages, migrated};
use super::view::{Dir, Mode, page};
use super::wire::{Item, Target};
use super::{cascade, initiative, store};

fn owner() -> Ctx<'static> {
    Ctx::owner(None)
}

fn kinds(conn: &Connection, thread: &str, mode: &Mode) -> Vec<String> {
    let view = page(conn, thread, mode, &Dir::Newest, 100).unwrap();
    view.items
        .iter()
        .map(|i| match i {
            Item::Message { message, .. } => format!("m:{}", message.message.content),
            Item::Card { count, .. } => format!("card:{count}"),
            Item::Marker { count, .. } => format!("marker:{count}"),
            Item::TagHeader { .. } => "tag".into(),
            Item::Group { .. } => "group".into(),
        })
        .collect()
}

fn new(name: &str) -> Target {
    Target::New { name: name.into() }
}

fn ids(all: &[String], which: &[usize]) -> Vec<String> {
    which.iter().map(|i| all[*i].clone()).collect()
}

fn fold_ids(conn: &Connection, which: &[usize], all: &[String], into: &Target) -> actions::Outcome {
    actions::fold(conn, &ids(all, which), into, owner()).unwrap()
}

#[test]
fn a_fold_hides_its_messages_behind_one_card_at_its_last_message() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 6);
    let out = fold_ids(&conn, &[1, 2, 3], &m, &new("Website"));
    assert_eq!(out.topics[0].name, "Website");
    assert_eq!(out.topics[0].tag, "website");
    assert!(out.fold_id.is_some());
    assert_eq!(
        kinds(&conn, &thread, &Mode::Topics),
        ["m:message 0", "card:3", "m:message 4", "m:message 5"]
    );
    // Flat mode, and the flat chat, ignore folds completely.
    assert_eq!(kinds(&conn, &thread, &Mode::Flat).len(), 6);
    // The topic's own list shows its messages, folded or not.
    let own = kinds(&conn, &thread, &Mode::Topic(out.topics[0].id.clone()));
    assert_eq!(own, ["m:message 1", "m:message 2", "m:message 3"]);
}

#[test]
fn paging_by_visible_items_covers_every_item_once_in_both_directions() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 12);
    fold_ids(&conn, &[2, 3, 4, 5], &m, &new("A"));
    fold_ids(&conn, &[7, 8], &m, &new("B"));
    let all = kinds(&conn, &thread, &Mode::Topics);
    assert_eq!(all.len(), 8, "{all:?}");

    // Older pages from the newest.
    let mut got: Vec<String> = Vec::new();
    let mut view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 3).unwrap();
    loop {
        let mut page_kinds: Vec<String> = view.items.iter().map(item_key).collect();
        page_kinds.extend(got);
        got = page_kinds;
        let Some(older) = view.older.clone() else {
            break;
        };
        view = page(
            &conn,
            &thread,
            &Mode::Topics,
            &Dir::Before(super::view::Pos::decode(&older).unwrap()),
            3,
        )
        .unwrap();
    }
    let full: Vec<String> = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 100)
        .unwrap()
        .items
        .iter()
        .map(item_key)
        .collect();
    assert_eq!(got, full);

    // Newer pages from the oldest.
    let first = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 100).unwrap();
    let start = first.older.clone();
    assert!(start.is_none(), "everything fit in one page");
    let mut got: Vec<String> = Vec::new();
    let mut view = page(&conn, &thread, &Mode::Topics, &Dir::Newest, 3).unwrap();
    while let Some(older) = view.older.clone() {
        view = page(
            &conn,
            &thread,
            &Mode::Topics,
            &Dir::Before(super::view::Pos::decode(&older).unwrap()),
            3,
        )
        .unwrap();
    }
    // `view` is now the oldest page; walk forward with `newer`.
    got.extend(view.items.iter().map(item_key));
    while let Some(newer) = view.newer.clone() {
        view = page(
            &conn,
            &thread,
            &Mode::Topics,
            &Dir::After(super::view::Pos::decode(&newer).unwrap()),
            3,
        )
        .unwrap();
        got.extend(view.items.iter().map(item_key));
    }
    assert_eq!(got, full);
}

fn item_key(i: &Item) -> String {
    match i {
        Item::Message { item_id, .. }
        | Item::Card { item_id, .. }
        | Item::Marker { item_id, .. }
        | Item::TagHeader { item_id, .. }
        | Item::Group { item_id, .. } => item_id.clone(),
    }
}

#[test]
fn around_a_hidden_message_lands_on_its_card() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 9);
    fold_ids(&conn, &[3, 4, 5], &m, &new("A"));
    let view = page(&conn, &thread, &Mode::Topics, &Dir::Around(m[4].clone()), 4).unwrap();
    assert!(
        view.items.iter().any(|i| matches!(i, Item::Card { .. })),
        "the card that hides the message is in the page"
    );
    let placed = super::view::locate(&conn, &m[4]).unwrap().unwrap();
    assert!(placed.fold_id.is_some());
    assert_eq!(placed.topic.unwrap().tag, "a");
    assert!(placed.item_id.starts_with("card:"), "{}", placed.item_id);
    assert_eq!(placed.thread_id, thread);
    let loose = super::view::locate(&conn, &m[0]).unwrap().unwrap();
    assert!(loose.topic.is_none());
    assert_eq!(loose.item_id, format!("m:{}", m[0]));
    assert!(
        super::view::locate(&conn, "no-such-message")
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_newest_fold_of_a_topic_is_its_card_and_earlier_ones_are_markers() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 10);
    let first = fold_ids(&conn, &[1, 2], &m, &new("A"));
    let topic = first.topics[0].id.clone();
    actions::fold(
        &conn,
        &ids(&m, &[6, 7]),
        &Target::Topic { id: topic },
        owner(),
    )
    .unwrap();
    let kinds = kinds(&conn, &thread, &Mode::Topics);
    assert_eq!(
        kinds,
        [
            "m:message 0",
            "marker:2",
            "m:message 3",
            "m:message 4",
            "m:message 5",
            "card:2",
            "m:message 8",
            "m:message 9"
        ]
    );
}

#[test]
fn undo_puts_the_chat_back_and_forgets_a_topic_the_fold_made() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 5);
    let out = fold_ids(&conn, &[1, 2], &m, &new("A"));
    actions::undo(&conn, out.event_id.unwrap(), owner()).unwrap();
    assert_eq!(kinds(&conn, &thread, &Mode::Topics).len(), 5);
    assert!(store::list(&conn, None, None, 10).unwrap().is_empty());
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM topic_messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    // The event is spent.
    assert!(matches!(
        actions::undo(&conn, out.event_id.unwrap(), owner()),
        Err(ActionError::AlreadyUndone)
    ));
    assert!(store::rev(&conn).unwrap() >= 2, "undo is a revision too");
}

#[test]
fn undoing_a_fold_after_something_else_touched_the_topic_is_refused() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 5);
    let out = fold_ids(&conn, &[1, 2], &m, &new("A"));
    let topic = out.topics[0].id.clone();
    actions::rename(&conn, &topic, "Alpha", owner()).unwrap();
    assert!(matches!(
        actions::undo(&conn, out.event_id.unwrap(), owner()),
        Err(ActionError::Changed)
    ));
}

#[test]
fn rename_changes_the_tag_and_keeps_the_old_one_working() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 4);
    let out = fold_ids(&conn, &[1, 2], &m, &new("Website"));
    let topic = out.topics[0].id.clone();
    let renamed = actions::rename(&conn, &topic, "Marketing site", owner()).unwrap();
    assert_eq!(renamed.topics[0].tag, "marketing-site");
    assert_eq!(store::resolve(&conn, "website").unwrap().unwrap().id, topic);
    assert!(matches!(
        actions::rename(&conn, &topic, "   ", owner()),
        Err(ActionError::BadName)
    ));
    // Same name: nothing happens, no event.
    let same = actions::rename(&conn, &topic, "Marketing site", owner()).unwrap();
    assert!(same.event_id.is_none());
    actions::undo(&conn, renamed.event_id.unwrap(), owner()).unwrap();
    let back = store::get(&conn, &topic).unwrap().unwrap();
    assert_eq!(
        (back.name.as_str(), back.tag.as_str()),
        ("Website", "website")
    );
}

#[test]
fn merge_moves_messages_and_folds_and_the_old_tag_follows() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 8);
    let a = fold_ids(&conn, &[1, 2], &m, &new("A")).topics[0].id.clone();
    let b = fold_ids(&conn, &[5, 6], &m, &new("B")).topics[0].id.clone();
    let merged = actions::merge(&conn, &a, &b, owner()).unwrap();
    assert_eq!(merged.topics.len(), 1);
    assert_eq!(merged.topics[0].id, b);
    assert_eq!(store::message_count(&conn, &b).unwrap(), 4);
    assert_eq!(store::resolve(&conn, "a").unwrap().unwrap().id, b);
    let k = kinds(&conn, &thread, &Mode::Topics);
    assert_eq!(k.iter().filter(|x| x.starts_with("marker")).count(), 1);
    assert_eq!(k.iter().filter(|x| x.starts_with("card")).count(), 1);
    assert!(matches!(
        actions::merge(&conn, &b, &b, owner()),
        Err(ActionError::SameTopic)
    ));
    actions::undo(&conn, merged.event_id.unwrap(), owner()).unwrap();
    assert_eq!(store::message_count(&conn, &a).unwrap(), 2);
    assert_eq!(store::resolve(&conn, "a").unwrap().unwrap().id, a);
    assert_eq!(
        kinds(&conn, &thread, &Mode::Topics)
            .iter()
            .filter(|x| x.starts_with("card"))
            .count(),
        2
    );
}

#[test]
fn moving_a_message_out_unfolds_it_and_an_emptied_fold_goes() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 6);
    let t = fold_ids(&conn, &[1, 2], &m, &new("A")).topics[0].id.clone();
    // Not in the topic: refused.
    assert!(matches!(
        actions::move_messages(&conn, &t, &ids(&m, &[4]), &Target::Loose, owner()),
        Err(ActionError::BadMessages)
    ));
    let out = actions::move_messages(&conn, &t, &ids(&m, &[1]), &Target::Loose, owner()).unwrap();
    assert_eq!(
        kinds(&conn, &thread, &Mode::Topics),
        [
            "m:message 0",
            "m:message 1",
            "card:1",
            "m:message 3",
            "m:message 4",
            "m:message 5"
        ]
    );
    actions::move_messages(&conn, &t, &ids(&m, &[2]), &new("B"), owner()).unwrap();
    let folds: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM topic_folds WHERE topic_id = ?1",
            params![t],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(folds, 0, "the fold lost its last member");
    assert!(matches!(
        actions::undo(&conn, out.event_id.unwrap(), owner()),
        Err(ActionError::Changed)
    ));
}

#[test]
fn remove_dissolves_the_topic_and_undo_brings_it_back_with_its_fold() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 5);
    let t = fold_ids(&conn, &[1, 2], &m, &new("A")).topics[0].id.clone();
    let out = actions::remove(&conn, &t, owner()).unwrap();
    assert_eq!(
        kinds(&conn, &thread, &Mode::Topics).len(),
        5,
        "every message is back"
    );
    assert!(store::resolve(&conn, &t).unwrap().is_none());
    assert!(store::list(&conn, None, None, 10).unwrap().is_empty());
    actions::undo(&conn, out.event_id.unwrap(), owner()).unwrap();
    assert_eq!(store::resolve(&conn, &t).unwrap().unwrap().name, "A");
    assert_eq!(kinds(&conn, &thread, &Mode::Topics).len(), 4);
}

#[test]
fn keep_open_toggles_and_a_repeat_with_the_same_op_id_changes_nothing() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 4);
    let t = fold_ids(&conn, &[1, 2], &m, &new("A")).topics[0].id.clone();
    let ctx = Ctx::owner(Some("op-1"));
    let first = actions::keep_open(&conn, &t, true, ctx).unwrap();
    assert!(store::get(&conn, &t).unwrap().unwrap().kept_open);
    let events: i64 = conn
        .query_row("SELECT COUNT(*) FROM topic_events", [], |r| r.get(0))
        .unwrap();
    let again = actions::keep_open(&conn, &t, true, ctx).unwrap();
    assert!(again.replay);
    assert_eq!(again.event_id, first.event_id);
    let after: i64 = conn
        .query_row("SELECT COUNT(*) FROM topic_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(events, after);
}

#[test]
fn off_the_record_and_unknown_messages_cannot_be_folded() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 3);
    let off = crate::chat::add_message_marked(
        &conn,
        &thread,
        "user",
        "secret",
        None,
        None,
        &crate::chat::Marks {
            off_record: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(
        actions::fold(&conn, &[m[0].clone(), off.message_id], &new("A"), owner()),
        Err(ActionError::BadMessages)
    ));
    assert!(matches!(
        actions::fold(&conn, &["nope".into()], &new("A"), owner()),
        Err(ActionError::UnknownMessage)
    ));
    assert!(matches!(
        actions::fold(&conn, &[m[0].clone()], &Target::Loose, owner()),
        Err(ActionError::BadTarget)
    ));
    assert!(matches!(
        actions::fold(&conn, &[m[0].clone()], &new(""), owner()),
        Err(ActionError::BadName)
    ));
    let none: i64 = conn
        .query_row("SELECT COUNT(*) FROM topics", [], |r| r.get(0))
        .unwrap();
    assert_eq!(none, 0, "a refused fold leaves no topic behind");
}

#[test]
fn deleting_later_messages_shrinks_folds_and_drops_empty_topics() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 8);
    let a = fold_ids(&conn, &[1, 2, 3], &m, &new("A")).topics[0]
        .id
        .clone();
    let b = fold_ids(&conn, &[5, 6], &m, &new("B")).topics[0].id.clone();
    // An edit from message 3 on: A keeps two messages, B loses everything.
    crate::chat::delete_messages_from(&conn, &thread, &m[3]).unwrap();
    assert_eq!(store::message_count(&conn, &a).unwrap(), 2);
    assert!(store::get(&conn, &b).unwrap().is_none());
    let k = kinds(&conn, &thread, &Mode::Topics);
    assert_eq!(k, ["m:message 0", "card:2"]);
    // The doomed ids are just ids; nothing dangles.
    let orphans: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM topic_fold_messages WHERE message_id NOT IN (SELECT message_id FROM chat_messages)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphans, 0);
    let _ = cascade::Doomed::default();
}

fn initiative_with_task(conn: &Connection, id: &str, name: &str) {
    crate::tasks::create_initiative(
        conn,
        id,
        "personal",
        None,
        name,
        &name.to_lowercase(),
        &name.to_uppercase(),
    )
    .unwrap();
}

fn stamped(conn: &Connection, thread: &str, initiative: &str, text: &str) -> String {
    crate::chat::add_message_with_meta(
        conn,
        thread,
        "assistant",
        text,
        Some(&json!({"work": {"session_id": "s", "initiative_id": initiative, "kind": "driver_update"}})),
    )
    .unwrap()
    .message_id
}

#[test]
fn work_on_an_initiative_opens_its_topic_and_a_rule_never_overwrites_the_owner() {
    let conn = migrated();
    initiative_with_task(&conn, "in-1", "Website");
    let (thread, m) = main_with_messages(&conn, 2);
    let a = stamped(&conn, &thread, "in-1", "update one");
    let b = stamped(&conn, &thread, "in-1", "update two");
    let topic = store::topic_of_message(&conn, &a).unwrap().unwrap();
    assert_eq!(topic.name, "Website");
    assert_eq!(
        store::topic_of_message(&conn, &b).unwrap().unwrap().id,
        topic.id
    );
    assert!(
        store::topic_of_message(&conn, &m[0]).unwrap().is_none(),
        "plain chat stays loose"
    );
    let row = store::get(&conn, &topic.id).unwrap().unwrap();
    assert_eq!(row.name_source, store::NameSource::Initiative);
    assert_eq!(row.initiative_id.as_deref(), Some("in-1"));

    // The owner moves one of them elsewhere; a later backfill does not undo that.
    let other = actions::move_messages(
        &conn,
        &topic.id,
        std::slice::from_ref(&a),
        &new("Elsewhere"),
        owner(),
    )
    .unwrap();
    initiative::backfill(&conn).unwrap();
    assert_eq!(
        store::topic_of_message(&conn, &a).unwrap().unwrap().id,
        other
            .topics
            .iter()
            .find(|t| t.name == "Elsewhere")
            .unwrap()
            .id
    );
}

#[test]
fn the_inbox_never_becomes_a_topic_and_a_removed_initiative_topic_stays_gone() {
    let conn = migrated();
    initiative_with_task(&conn, "in-inbox", "Inbox");
    initiative_with_task(&conn, "in-1", "Website");
    let (thread, _) = main_with_messages(&conn, 1);
    let loose = stamped(&conn, &thread, "in-inbox", "something unsorted");
    assert!(store::topic_of_message(&conn, &loose).unwrap().is_none());

    let first = stamped(&conn, &thread, "in-1", "one");
    let topic = store::topic_of_message(&conn, &first).unwrap().unwrap();
    actions::remove(&conn, &topic.id, owner()).unwrap();
    let later = stamped(&conn, &thread, "in-1", "two");
    assert!(store::topic_of_message(&conn, &later).unwrap().is_none());
}

#[test]
fn a_merged_initiative_topic_keeps_collecting_into_the_one_it_joined() {
    let conn = migrated();
    initiative_with_task(&conn, "in-1", "Website");
    let (thread, m) = main_with_messages(&conn, 3);
    let first = stamped(&conn, &thread, "in-1", "one");
    let site = store::topic_of_message(&conn, &first).unwrap().unwrap();
    let into = fold_ids(&conn, &[0, 1], &m, &new("Big")).topics[0]
        .id
        .clone();
    actions::merge(&conn, &site.id, &into, owner()).unwrap();
    let later = stamped(&conn, &thread, "in-1", "two");
    assert_eq!(
        store::topic_of_message(&conn, &later).unwrap().unwrap().id,
        into
    );
}

#[test]
fn messages_in_other_chats_never_get_topics() {
    let conn = migrated();
    initiative_with_task(&conn, "in-1", "Website");
    let side = crate::chat::create_thread(&conn, "t", "user", "user")
        .unwrap()
        .thread_id;
    let id = stamped(&conn, &side, "in-1", "one");
    assert!(store::topic_of_message(&conn, &id).unwrap().is_none());
}

#[test]
fn needs_owner_and_running_follow_the_topics_tasks_and_sessions() {
    let conn = migrated();
    initiative_with_task(&conn, "in-1", "Website");
    crate::tasks::create_task(
        &conn,
        "tk-1",
        "in-1",
        &crate::tasks::NewTask {
            title: "T",
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
    let (thread, _) = main_with_messages(&conn, 1);
    let msg = stamped(&conn, &thread, "in-1", "one");
    let topic = store::get(
        &conn,
        &store::topic_of_message(&conn, &msg).unwrap().unwrap().id,
    )
    .unwrap()
    .unwrap();
    assert!(!store::needs_owner(&conn, &topic).unwrap());
    conn.execute(
        "UPDATE tasks SET status = 'ready_for_review' WHERE id = 'tk-1'",
        [],
    )
    .unwrap();
    // An agent's task waiting for review is open work, not the owner's to answer.
    assert!(!store::needs_owner(&conn, &topic).unwrap());
    assert!(store::has_open_work(&conn, &topic).unwrap());
    let left = store::to_wire(&conn, &topic).unwrap().open_work.unwrap();
    assert_eq!(
        (left.title.as_str(), left.status.as_str(), left.count),
        ("T", "ready_for_review", 1)
    );
    conn.execute(
        "UPDATE tasks SET waiting_on = 'owner' WHERE id = 'tk-1'",
        [],
    )
    .unwrap();
    assert!(store::needs_owner(&conn, &topic).unwrap());
    conn.execute("UPDATE tasks SET waiting_on = NULL WHERE id = 'tk-1'", [])
        .unwrap();
    conn.execute(
        "INSERT INTO task_assignees (task_id, assignee) VALUES ('tk-1', 'owner')",
        [],
    )
    .unwrap();
    assert!(store::needs_owner(&conn, &topic).unwrap());
    assert!(!store::running(&conn, &topic).unwrap());
    conn.execute(
        "INSERT INTO harness_sessions (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, mission_id, purpose, status)
         VALUES ('s1', 'claude', 'l', 'h', 'a', 'w', 'p', '/', '/l', 'tk-1', 'code', 'running')",
        [],
    )
    .unwrap();
    assert!(store::running(&conn, &topic).unwrap());
    let wire = store::to_wire(&conn, &topic).unwrap();
    assert!(wire.needs_owner && wire.running);
}

#[test]
fn a_whole_list_reads_the_same_as_each_topic_alone() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 9);
    let check = |step: &str| {
        let all = store::list(&conn, None, None, 100).unwrap();
        let alone: Vec<_> = all
            .iter()
            .map(|t| store::to_wire(&conn, t).unwrap())
            .collect();
        assert_eq!(
            super::listing::to_wire(&conn, &all).unwrap(),
            alone,
            "{step}"
        );
        alone
    };
    assert!(check("no topics").is_empty());
    let fees = fold_ids(&conn, &[1, 2, 3], &m, &new("Fees")).topics[0]
        .id
        .clone();
    fold_ids(&conn, &[5, 6], &m, &new("Garden"));
    super::summary::save(
        &conn,
        &fees,
        "Text",
        "Waiting on the quote",
        &m[3],
        false,
        "m",
    )
    .unwrap();
    initiative_with_task(&conn, "in-1", "Website");
    crate::tasks::create_task(
        &conn,
        "tk-1",
        "in-1",
        &crate::tasks::NewTask {
            title: "T",
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
    stamped(&conn, &thread, "in-1", "started");
    let run = |sql: &str| assert_eq!(conn.execute(sql, []).unwrap(), 1, "{sql}");
    assert_eq!(check("three quiet topics").len(), 3);

    let session = |id: &str, mission: &str| {
        run(&format!(
            "INSERT INTO harness_sessions (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, mission_id, purpose, status)
             VALUES ('{id}', 'claude', 'l', 'h', 'a', 'w', 'p', '/', '/l', {mission}, 'code', 'running')"
        ));
    };
    // `stamped` names session `s`: running by its messages, with no task of its own.
    session("s", "NULL");
    assert_eq!(
        check("a session at work")
            .iter()
            .filter(|t| t.running)
            .count(),
        1
    );
    run("UPDATE harness_sessions SET status = 'done' WHERE id = 's'");
    session("s2", "'tk-1'");
    assert_eq!(
        check("a task at work").iter().filter(|t| t.running).count(),
        1
    );
    run("UPDATE tasks SET status = 'blocked' WHERE id = 'tk-1'");
    let left = check("an agent's task is stuck");
    assert_eq!(left.iter().filter(|t| t.needs_owner).count(), 0);
    assert_eq!(left.iter().filter(|t| t.open_work.is_some()).count(), 1);
    run("UPDATE tasks SET waiting_on = 'Owner' WHERE id = 'tk-1'");
    assert_eq!(
        check("a task waits")
            .iter()
            .filter(|t| t.needs_owner)
            .count(),
        1
    );
    run("UPDATE tasks SET status = 'to_do' WHERE id = 'tk-1'");
    run(
        "INSERT INTO value_items (id, source_task, kind, title, body, created_at) VALUES ('v', 'tk-1', 'k', 't', 'b', 'x')",
    );
    assert_eq!(
        check("a request waits")
            .iter()
            .filter(|t| t.needs_owner)
            .count(),
        1
    );
    run("UPDATE value_items SET expires_at = '2020-01-01T00:00:00+00:00'");
    assert_eq!(
        check("it ran out").iter().filter(|t| t.needs_owner).count(),
        0
    );
    conn.execute("DELETE FROM topic_messages WHERE message_id = ?1", [&m[1]])
        .unwrap();
    let after = check("a message left, so its line is out of date");
    assert!(after.iter().all(|t| t.line.is_none()));
}

#[test]
fn a_topic_says_where_it_stands_until_the_messages_it_was_written_from_change() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 6);
    let id = fold_ids(&conn, &[1, 2, 3], &m, &new("Shop website")).topics[0]
        .id
        .clone();
    let line = |conn: &Connection| {
        let topic = store::get(conn, &id).unwrap().unwrap();
        store::to_wire(conn, &topic).unwrap().line
    };
    assert_eq!(line(&conn), None, "nothing written yet");
    super::summary::save(
        &conn,
        &id,
        "Text",
        "Waiting on the quote",
        &m[3],
        false,
        "m",
    )
    .unwrap();
    assert_eq!(line(&conn).as_deref(), Some("Waiting on the quote"));
    let topic = store::get(&conn, &id).unwrap().unwrap();
    let detail = serde_json::to_value(store::to_wire(&conn, &topic).unwrap()).unwrap();
    assert_eq!(detail["line"], "Waiting on the quote");
    conn.execute("DELETE FROM topic_messages WHERE message_id = ?1", [&m[1]])
        .unwrap();
    assert_eq!(line(&conn), None, "one of its messages left the topic");
}

#[test]
fn a_card_carries_its_first_time_and_the_event_that_undoes_it_until_something_else_happens() {
    let conn = migrated();
    let (thread, m) = main_with_messages(&conn, 8);
    let done = fold_ids(&conn, &[2, 3, 4], &m, &new("A"));
    let card = |conn: &Connection| {
        let view = page(conn, &thread, &Mode::Topics, &Dir::Newest, 100).unwrap();
        view.items
            .into_iter()
            .find_map(|i| match i {
                Item::Card {
                    first_at,
                    undo_event,
                    ..
                } => Some((first_at, undo_event)),
                _ => None,
            })
            .unwrap()
    };
    let (first_at, undo) = card(&conn);
    assert_eq!(first_at, "2026-12-01T10:02:00+00:00");
    assert_eq!(undo, done.event_id);
    // The event the card offers is one Undo accepts.
    let topic = done.topics[0].id.clone();
    actions::rename(&conn, &topic, "Renamed", owner()).unwrap();
    assert_eq!(
        card(&conn).1,
        None,
        "a later action on the topic withdraws the offer"
    );
    assert!(matches!(
        actions::undo(&conn, done.event_id.unwrap(), owner()),
        Err(ActionError::Changed)
    ));
}
