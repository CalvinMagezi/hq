use rusqlite::Connection;

use super::actions::{self, ActionError, Ctx};
use super::note_actions as na;
use super::notes::{self, Source};
use super::store::{self, TopicRow};
use super::testkit::{main_with_messages, migrated};
use super::wire::Target;
use crate::note_index;
use crate::search::content_hash;

fn owner() -> Ctx<'static> {
    Ctx::owner(None)
}

fn note(conn: &Connection, path: &str, mtime: i64) {
    let raw = format!("# {path}");
    note_index::upsert(conn, path, &raw, mtime, &content_hash(&raw)).unwrap();
}

fn ready(conn: &Connection) {
    note_index::mark_complete(conn).unwrap();
}

fn topic(conn: &Connection, name: &str) -> TopicRow {
    let out = na::create_topic(conn, name, owner()).unwrap();
    store::get(conn, &out.topics[0].id).unwrap().unwrap()
}

fn all(_: &str) -> bool {
    true
}

fn paths(conn: &Connection, t: &TopicRow) -> Vec<(String, Source)> {
    notes::list(conn, t, &all, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .map(|n| (n.path, n.source))
        .collect()
}

fn initiative_task_linking(conn: &Connection, initiative: &str, note: &str) -> String {
    crate::tasks::create_initiative(conn, initiative, "personal", None, "Site", "site", "SITE")
        .unwrap();
    let task = crate::tasks::create_task(
        conn,
        &format!("tk-{initiative}"),
        initiative,
        &crate::tasks::NewTask {
            title: "Write the plan",
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
    crate::tasks::add_task_link(conn, &task.id, "vault_note", note, "", None, "test").unwrap();
    task.id
}

#[test]
fn a_bound_folder_brings_every_note_below_it_and_no_other() {
    let conn = migrated();
    note(&conn, "Notebooks/Site/a.md", 10);
    note(&conn, "Notebooks/Site/Deep/b.md", 20);
    note(&conn, "Notebooks/Sitemap/c.md", 30);
    note(&conn, "Notebooks/Other/d.md", 40);
    ready(&conn);
    let t = topic(&conn, "Website");
    na::bind_folder(&conn, &t.id, "Notebooks/Site/", owner()).unwrap();
    assert_eq!(
        paths(&conn, &t),
        [
            ("Notebooks/Site/Deep/b.md".to_string(), Source::Folder),
            ("Notebooks/Site/a.md".to_string(), Source::Folder)
        ]
    );
    assert_eq!(notes::folders(&conn, &t.id).unwrap(), ["Notebooks/Site"]);
    let of = notes::topics_of_note(&conn, "Notebooks/Site/Deep/b.md").unwrap();
    assert_eq!(
        of.iter().map(|x| x.id.clone()).collect::<Vec<_>>(),
        std::slice::from_ref(&t.id)
    );
    assert!(
        notes::topics_of_note(&conn, "Notebooks/Sitemap/c.md")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        notes::topics_of_folder(&conn, "Notebooks/Site/Deep")
            .unwrap()
            .len(),
        1
    );
    assert!(
        notes::topics_of_folder(&conn, "Notebooks/Sitemap")
            .unwrap()
            .is_empty()
    );

    na::unbind_folder(&conn, &t.id, "Notebooks/Site", owner()).unwrap();
    assert!(paths(&conn, &t).is_empty());
}

#[test]
fn the_notes_of_a_topics_tasks_are_in_it_and_an_archived_task_leaves() {
    let conn = migrated();
    note(&conn, "Notebooks/Plans/site.md", 10);
    ready(&conn);
    let task = initiative_task_linking(&conn, "in-1", "./Notebooks/Plans/site.md");
    let (thread, _) = main_with_messages(&conn, 1);
    let t = store::create(
        &conn,
        &thread,
        "Site",
        store::NameSource::Initiative,
        Some("in-1"),
    )
    .unwrap();
    assert_eq!(
        paths(&conn, &t),
        [("Notebooks/Plans/site.md".to_string(), Source::Task)]
    );
    assert_eq!(
        notes::topics_of_note(&conn, "Notebooks/Plans/site.md")
            .unwrap()
            .len(),
        1
    );

    conn.execute(
        "UPDATE tasks SET archived_at = datetime('now') WHERE id = ?1",
        [&task],
    )
    .unwrap();
    assert!(paths(&conn, &t).is_empty());
    assert!(
        notes::topics_of_note(&conn, "Notebooks/Plans/site.md")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_owner_removal_sticks_against_task_and_folder_until_the_owner_adds_it_again() {
    let conn = migrated();
    note(&conn, "Notebooks/Site/a.md", 10);
    ready(&conn);
    let task_note = "Notebooks/Site/a.md";
    initiative_task_linking(&conn, "in-1", task_note);
    let (thread, _) = main_with_messages(&conn, 1);
    let t = store::create(
        &conn,
        &thread,
        "Site",
        store::NameSource::Initiative,
        Some("in-1"),
    )
    .unwrap();
    na::bind_folder(&conn, &t.id, "Notebooks/Site", owner()).unwrap();
    // In by task and by folder: the task shows.
    assert_eq!(paths(&conn, &t), [(task_note.to_string(), Source::Task)]);

    na::remove_note(&conn, &t.id, task_note, owner()).unwrap();
    assert!(paths(&conn, &t).is_empty());
    assert!(notes::topics_of_note(&conn, task_note).unwrap().is_empty());
    // Doing it twice changes nothing and makes no event.
    assert!(
        na::remove_note(&conn, &t.id, task_note, owner())
            .unwrap()
            .event_id
            .is_none()
    );

    na::add_note(&conn, &t.id, task_note, owner()).unwrap();
    assert_eq!(paths(&conn, &t), [(task_note.to_string(), Source::Owner)]);
    assert!(
        na::add_note(&conn, &t.id, task_note, owner())
            .unwrap()
            .event_id
            .is_none()
    );
}

#[test]
fn a_note_may_be_in_several_topics() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 10);
    ready(&conn);
    let (a, b) = (topic(&conn, "Alpha"), topic(&conn, "Beta"));
    na::add_note(&conn, &a.id, "Notebooks/x.md", owner()).unwrap();
    na::add_note(&conn, &b.id, "Notebooks/x.md", owner()).unwrap();
    assert_eq!(
        notes::topics_of_note(&conn, "Notebooks/x.md")
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn paths_the_vault_does_not_hold_or_that_are_not_notes_are_refused() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 10);
    let t = topic(&conn, "Alpha");
    // Before the index has finished a pass, an unknown note is let through: it may just be unread.
    assert!(na::add_note(&conn, &t.id, "Notebooks/later.md", owner()).is_ok());
    ready(&conn);
    for bad in [
        "../x.md",
        "/etc/passwd",
        "Notebooks/x.txt",
        "Other/x.md",
        "",
    ] {
        assert!(
            matches!(
                na::add_note(&conn, &t.id, bad, owner()),
                Err(ActionError::BadPath)
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        na::add_note(&conn, &t.id, "Notebooks/none.md", owner()),
        Err(ActionError::UnknownNote)
    ));
    for bad in ["Notebooks", "../x", "Other/x", "Notebooks/.git"] {
        assert!(
            matches!(
                na::bind_folder(&conn, &t.id, bad, owner()),
                Err(ActionError::BadPath)
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        na::add_note(&conn, "nope", "Notebooks/x.md", owner()),
        Err(ActionError::UnknownTopic)
    ));
}

#[test]
fn the_list_pages_what_the_caller_may_see_and_says_when_the_index_is_still_filling() {
    let conn = migrated();
    for i in 0..5 {
        note(&conn, &format!("Notebooks/Site/n{i}.md"), i);
    }
    note(&conn, "Notebooks/Site/Private/secret.md", 99);
    let t = topic(&conn, "Website");
    na::bind_folder(&conn, &t.id, "Notebooks/Site", owner()).unwrap();
    let hide = |p: &str| !p.contains("/Private/");
    let page = notes::list(&conn, &t, &hide, 0, 2).unwrap();
    assert!(page.partial);
    assert_eq!(page.total, 5);
    assert_eq!(
        page.items
            .iter()
            .map(|n| n.path.as_str())
            .collect::<Vec<_>>(),
        ["Notebooks/Site/n4.md", "Notebooks/Site/n3.md"]
    );
    let rest = notes::list(&conn, &t, &hide, 4, 10).unwrap();
    assert_eq!(rest.items.len(), 1);
    ready(&conn);
    assert!(!notes::list(&conn, &t, &hide, 0, 2).unwrap().partial);
}

#[test]
fn a_note_the_vault_lost_is_not_listed() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 10);
    ready(&conn);
    let t = topic(&conn, "Alpha");
    na::add_note(&conn, &t.id, "Notebooks/x.md", owner()).unwrap();
    note_index::remove(&conn, "Notebooks/x.md").unwrap();
    assert!(paths(&conn, &t).is_empty());
}

#[test]
fn note_actions_undo_exactly() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 10);
    ready(&conn);
    let t = topic(&conn, "Alpha");
    let add = na::add_note(&conn, &t.id, "Notebooks/x.md", owner()).unwrap();
    let bind = na::bind_folder(&conn, &t.id, "Notebooks/Docs", owner()).unwrap();
    // The later action touched the same topic, so the earlier one cannot be undone alone.
    assert!(matches!(
        actions::undo(&conn, add.event_id.unwrap(), owner()),
        Err(ActionError::Changed)
    ));
    actions::undo(&conn, bind.event_id.unwrap(), owner()).unwrap();
    assert!(notes::folders(&conn, &t.id).unwrap().is_empty());
    actions::undo(&conn, add.event_id.unwrap(), owner()).unwrap();
    assert!(paths(&conn, &t).is_empty());
}

#[test]
fn an_empty_topic_can_be_made_and_undone() {
    let conn = migrated();
    let out = na::create_topic(&conn, "  Kampala trip ", owner()).unwrap();
    assert_eq!(out.topics[0].name, "Kampala trip");
    assert_eq!(out.topics[0].name_source.as_str(), "owner");
    actions::undo(&conn, out.event_id.unwrap(), owner()).unwrap();
    assert!(store::resolve(&conn, "kampala-trip").unwrap().is_none());
    assert!(matches!(
        na::create_topic(&conn, "  ", owner()),
        Err(ActionError::BadName)
    ));
}

#[test]
fn a_merge_carries_notes_removals_folders_and_task_notes_and_undo_returns_them() {
    let conn = migrated();
    for (p, m) in [
        ("Notebooks/a.md", 1),
        ("Notebooks/b.md", 2),
        ("Notebooks/Docs/c.md", 3),
        ("Notebooks/Plans/t.md", 4),
    ] {
        note(&conn, p, m);
    }
    ready(&conn);
    initiative_task_linking(&conn, "in-1", "Notebooks/Plans/t.md");
    let (thread, _) = main_with_messages(&conn, 1);
    let from = store::create(
        &conn,
        &thread,
        "Site",
        store::NameSource::Initiative,
        Some("in-1"),
    )
    .unwrap();
    let into = topic(&conn, "Web");
    na::add_note(&conn, &from.id, "Notebooks/a.md", owner()).unwrap();
    na::add_note(&conn, &from.id, "Notebooks/b.md", owner()).unwrap();
    na::remove_note(&conn, &from.id, "Notebooks/b.md", owner()).unwrap();
    na::bind_folder(&conn, &from.id, "Notebooks/Docs", owner()).unwrap();

    let merged = actions::merge(&conn, &from.id, &into.id, owner()).unwrap();
    let got = paths(&conn, &into);
    assert_eq!(
        got.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        [
            "Notebooks/Plans/t.md",
            "Notebooks/Docs/c.md",
            "Notebooks/a.md"
        ],
        "the owner's note, the bound folder and the task's note follow; the removal is kept"
    );
    assert_eq!(notes::folders(&conn, &into.id).unwrap(), ["Notebooks/Docs"]);
    // The merged topic is gone from every reverse lookup.
    let names = |p: &str| -> Vec<String> {
        notes::topics_of_note(&conn, p)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect()
    };
    assert_eq!(
        names("Notebooks/Plans/t.md"),
        std::slice::from_ref(&into.id)
    );
    assert!(names("Notebooks/b.md").is_empty());

    actions::undo(&conn, merged.event_id.unwrap(), owner()).unwrap();
    assert_eq!(
        paths(&conn, &from).len(),
        3,
        "the task's note, the folder's and the owner's"
    );
    assert!(paths(&conn, &into).is_empty());
    assert!(notes::folders(&conn, &into.id).unwrap().is_empty());
    assert_eq!(
        names("Notebooks/Plans/t.md"),
        std::slice::from_ref(&from.id)
    );
}

#[test]
fn tasks_of_a_topic_merged_twice_over_still_reach_the_final_topic() {
    let conn = migrated();
    note(&conn, "Notebooks/Plans/t.md", 1);
    ready(&conn);
    initiative_task_linking(&conn, "in-1", "Notebooks/Plans/t.md");
    let (thread, _) = main_with_messages(&conn, 1);
    let a = store::create(
        &conn,
        &thread,
        "A",
        store::NameSource::Initiative,
        Some("in-1"),
    )
    .unwrap();
    let (b, c) = (topic(&conn, "B"), topic(&conn, "C"));
    actions::merge(&conn, &a.id, &b.id, owner()).unwrap();
    actions::merge(&conn, &b.id, &c.id, owner()).unwrap();
    assert_eq!(paths(&conn, &c).len(), 1);
    assert!(paths(&conn, &b).is_empty());
}

#[test]
fn a_removed_topics_notes_go_with_it_and_come_back_with_undo() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 1);
    ready(&conn);
    let t = topic(&conn, "Alpha");
    na::add_note(&conn, &t.id, "Notebooks/x.md", owner()).unwrap();
    let removed = actions::remove(&conn, &t.id, owner()).unwrap();
    assert!(
        notes::topics_of_note(&conn, "Notebooks/x.md")
            .unwrap()
            .is_empty()
    );
    actions::undo(&conn, removed.event_id.unwrap(), owner()).unwrap();
    assert_eq!(
        notes::topics_of_note(&conn, "Notebooks/x.md")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_moved_note_and_a_moved_folder_keep_their_place() {
    let conn = migrated();
    note(&conn, "Notebooks/Plans/t.md", 1);
    note(&conn, "Notebooks/x.md", 2);
    note(&conn, "Notebooks/New/x.md", 2);
    note(&conn, "Notebooks/Site/in.md", 3);
    ready(&conn);
    initiative_task_linking(&conn, "in-1", "Notebooks/Plans/t.md");
    let (thread, _) = main_with_messages(&conn, 1);
    let t = store::create(
        &conn,
        &thread,
        "Site",
        store::NameSource::Initiative,
        Some("in-1"),
    )
    .unwrap();
    na::add_note(&conn, &t.id, "Notebooks/x.md", owner()).unwrap();
    na::bind_folder(&conn, &t.id, "Notebooks/Site", owner()).unwrap();

    // The vault's move: the file and its index row go, then the tools tell the topics.
    note_index::remove(&conn, "Notebooks/Plans/t.md").unwrap();
    note(&conn, "Notebooks/Archive/t.md", 1);
    notes::note_moved(&conn, "Notebooks/Plans/t.md", "Notebooks/Archive/t.md").unwrap();
    note_index::remove(&conn, "Notebooks/x.md").unwrap();
    notes::note_moved(&conn, "Notebooks/x.md", "Notebooks/New/x.md").unwrap();
    notes::folder_moved(&conn, "Notebooks/Site", "Notebooks/Web/Site").unwrap();

    let got: Vec<String> = paths(&conn, &t).into_iter().map(|(p, _)| p).collect();
    assert_eq!(got, ["Notebooks/New/x.md", "Notebooks/Archive/t.md"]);
    assert_eq!(
        notes::folders(&conn, &t.id).unwrap(),
        ["Notebooks/Web/Site"]
    );
    note(&conn, "Notebooks/Web/Site/in.md", 3);
    assert_eq!(paths(&conn, &t).len(), 3);
}

#[test]
fn a_moved_folder_rewrites_only_the_folders_at_or_below_it() {
    let conn = migrated();
    let t = topic(&conn, "Alpha");
    for f in ["Notebooks/A", "Notebooks/A/B", "Notebooks/AB"] {
        na::bind_folder(&conn, &t.id, f, owner()).unwrap();
    }
    notes::folder_moved(&conn, "Notebooks/A", "Notebooks/Z").unwrap();
    assert_eq!(
        notes::folders(&conn, &t.id).unwrap(),
        ["Notebooks/AB", "Notebooks/Z", "Notebooks/Z/B"]
    );
}

#[test]
fn undoing_an_action_that_did_not_capture_notes_leaves_them_alone() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 2);
    let folded = actions::fold(&conn, &m, &Target::New { name: "Web".into() }, owner()).unwrap();
    let id = folded.topics[0].id.clone();
    let renamed = actions::rename(&conn, &id, "Website", owner()).unwrap();
    note(&conn, "Notebooks/x.md", 1);
    ready(&conn);
    // A note record that appeared after the rename without an event (an older database, a repair).
    conn.execute(
        "INSERT INTO topic_notes (topic_id, note_ref, source, created_at) VALUES (?1, 'Notebooks/x.md', 'owner', 'now')",
        [&id],
    )
    .unwrap();
    actions::undo(&conn, renamed.event_id.unwrap(), owner()).unwrap();
    assert_eq!(
        notes::topics_of_note(&conn, "Notebooks/x.md")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_settled_topic_keeps_its_notes() {
    let conn = migrated();
    let (_, m) = main_with_messages(&conn, 2);
    let folded = actions::fold(&conn, &m, &Target::New { name: "Web".into() }, owner()).unwrap();
    let id = folded.topics[0].id.clone();
    note(&conn, "Notebooks/x.md", 1);
    ready(&conn);
    na::add_note(&conn, &id, "Notebooks/x.md", owner()).unwrap();
    actions::settle(&conn, &id, owner()).unwrap();
    let got = notes::topics_of_note(&conn, "Notebooks/x.md").unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].state, super::wire::TopicState::Settled);
}

#[test]
fn deleting_a_topic_row_takes_its_note_records_with_it() {
    let conn = migrated();
    note(&conn, "Notebooks/x.md", 1);
    let t = topic(&conn, "Alpha");
    na::add_note(&conn, &t.id, "Notebooks/x.md", owner()).unwrap();
    na::bind_folder(&conn, &t.id, "Notebooks/Docs", owner()).unwrap();
    conn.execute("DELETE FROM topics WHERE id = ?1", [&t.id])
        .unwrap();
    for table in ["topic_notes", "topic_folders"] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

/// The flake behind "database is locked" on `topic_notes_api`: every action reads the rows it will
/// change and then writes them, and the daemon and web server commit other rows all the time. A
/// deferred transaction is refused at once when one of those commits lands between the read and
/// the write; `atomically` takes the write lock first and waits instead. Real file database, a
/// second connection writing without pause, and every action must still succeed.
#[test]
fn topic_actions_succeed_while_another_connection_keeps_committing() {
    use super::actions::Ctx;
    use super::note_actions::{add_note, create_topic, remove_note};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let db = crate::Database::open(&dir.path().join("_data").join("vault.db")).unwrap();
    db.with_conn(|c| {
        c.execute_batch("CREATE TABLE IF NOT EXISTS noise (n INTEGER NOT NULL);")?;
        let nb = dir.path().join("Notebooks");
        std::fs::create_dir_all(&nb).unwrap();
        std::fs::write(nb.join("a.md"), "# A\n").unwrap();
        crate::search::sync_index(c, &nb)?;
        Ok(())
    })
    .unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let noise = {
        let (db, stop) = (db.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                db.with_conn(|c| {
                    c.execute("INSERT INTO noise (n) VALUES (1)", [])?;
                    Ok(())
                })
                .unwrap();
            }
        })
    };

    let result = db.with_conn(|c| {
        for i in 0..300 {
            let made = create_topic(c, &format!("Topic {i}"), Ctx::owner(None))
                .map_err(|e| anyhow::anyhow!("create {i}: {e:?}"))?;
            let id = made.topics[0].id.clone();
            add_note(c, &id, "Notebooks/a.md", Ctx::owner(None))
                .map_err(|e| anyhow::anyhow!("add {i}: {e:?}"))?;
            remove_note(c, &id, "Notebooks/a.md", Ctx::owner(None))
                .map_err(|e| anyhow::anyhow!("remove {i}: {e:?}"))?;
        }
        Ok(())
    });
    stop.store(true, Ordering::Relaxed);
    noise.join().unwrap();
    result.unwrap();
}
