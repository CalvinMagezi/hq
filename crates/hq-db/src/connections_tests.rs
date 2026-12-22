use rusqlite::Connection;

use super::*;
use crate::note_index;
use crate::search::content_hash;
use crate::topics::actions::Ctx;
use crate::topics::note_actions as na;
use crate::topics::testkit::migrated;

fn note(conn: &Connection, path: &str) {
    let raw = format!("# {path}");
    note_index::upsert(conn, path, &raw, 1, &content_hash(&raw)).unwrap();
}

fn task(conn: &Connection, id: &str, title: &str) -> Task {
    tasks::create_task(
        conn,
        id,
        "in-1",
        &tasks::NewTask {
            title,
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap()
}

fn link(conn: &Connection, task: &Task, kind: &str, reference: &str) {
    tasks::add_task_link(conn, &task.id, kind, reference, "", None, "test").unwrap();
}

fn setup() -> Connection {
    let conn = migrated();
    tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE").unwrap();
    conn
}

#[test]
fn only_words_shaped_like_a_task_id_are_picked_out() {
    let text =
        "Done in SITE-001 and (DRAWIT-UIGEN-020), again SITE-001. Not UTF-8, site-002, -003.";
    assert_eq!(task_id_words(text), ["SITE-001", "DRAWIT-UIGEN-020"]);
}

#[test]
fn a_note_answers_with_the_tasks_that_link_it_and_the_ones_it_names() {
    let conn = setup();
    note(&conn, "Notebooks/Plan.md");
    let linked = task(&conn, "a", "Build it");
    let named = task(&conn, "b", "Ship it");
    link(&conn, &linked, "vault_note", "Notebooks/Plan.md");
    let text = format!("Follows {} and SITE-999.", named.display_id);
    let got = tasks_of_note(&conn, "Notebooks/Plan.md", &text).unwrap();
    let got: Vec<_> = got.iter().map(|t| (t.task.as_str(), t.how)).collect();
    assert_eq!(
        got,
        [("SITE-001", "linked"), ("SITE-002", "named in the note")]
    );
}

#[test]
fn a_task_answers_with_its_notes_links_topic_and_neighbours() {
    let conn = setup();
    note(&conn, "Notebooks/Plan.md");
    let one = task(&conn, "a", "Build it");
    let two = task(&conn, "b", "Ship it");
    link(&conn, &one, "vault_note", "Notebooks/Plan.md");
    link(&conn, &two, "vault_note", "Notebooks/Plan.md");
    link(&conn, &one, "url", "https://example.com/spec");
    let topic = na::create_topic(&conn, "Website", Ctx::owner(None)).unwrap();
    let topic = store::get(&conn, &topic.topics[0].id).unwrap().unwrap();
    conn.execute(
        "UPDATE topics SET initiative_id = 'in-1' WHERE id = ?1",
        [&topic.id],
    )
    .unwrap();

    let got = around_task(&conn, "SITE-001").unwrap().unwrap();
    assert_eq!(
        got.notes,
        [NoteTie {
            path: "Notebooks/Plan.md".into(),
            how: "linked"
        }]
    );
    assert_eq!(got.links.len(), 1);
    assert_eq!(got.topics[0].tag, topic.tag);
    assert_eq!(got.tasks[0].task, "SITE-002");
    assert!(around_task(&conn, "SITE-404").unwrap().is_none());

    note_index::mark_complete(&conn).unwrap();
    let about = around_topic(&conn, &format!("#{}", topic.tag))
        .unwrap()
        .unwrap();
    assert_eq!(about.name.as_deref(), Some("Website"));
    assert_eq!(about.task_count, 2);
    assert_eq!(about.notes[0].how, "task");
    assert!(around_topic(&conn, "#nothing").unwrap().is_none());
}

#[test]
fn a_topic_whose_name_a_model_may_not_see_is_left_out() {
    let conn = setup();
    note(&conn, "Notebooks/Plan.md");
    let one = task(&conn, "a", "Build it");
    link(&conn, &one, "vault_note", "Notebooks/Plan.md");
    let topic = na::create_topic(&conn, "Website", Ctx::owner(None)).unwrap();
    conn.execute(
        "UPDATE topics SET initiative_id = 'in-1', name_source = 'initiative' WHERE id = ?1",
        [&topic.topics[0].id],
    )
    .unwrap();
    conn.execute("UPDATE tasks SET origin_tainted = 1 WHERE id = 'a'", [])
        .unwrap();
    assert!(
        topics_of_note(&conn, "Notebooks/Plan.md")
            .unwrap()
            .is_empty()
    );
    assert!(
        around_task(&conn, "SITE-001")
            .unwrap()
            .unwrap()
            .topics
            .is_empty()
    );
}
