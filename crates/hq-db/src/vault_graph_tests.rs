use rusqlite::Connection;

use super::*;
use crate::note_index;
use crate::search::content_hash;
use crate::tasks::{self, NewTask, Task};
use crate::topics::testkit::migrated;

fn note(conn: &Connection, path: &str, text: &str) {
    note_index::upsert(conn, path, text, 1, &content_hash(text)).unwrap();
}

fn task(conn: &Connection, id: &str, title: &str, parent: Option<&str>) -> Task {
    let new = NewTask {
        title,
        created_by: "test",
        parent_task_id: parent,
        ..Default::default()
    };
    tasks::create_task(conn, id, "in-1", &new).unwrap()
}

fn link(conn: &Connection, task: &Task, kind: &str, reference: &str) {
    tasks::add_task_link(conn, &task.id, kind, reference, "", None, "test").unwrap();
}

fn setup() -> Connection {
    let conn = migrated();
    tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE").unwrap();
    conn
}

/// The lines by the ids at their ends.
fn lines(g: &Graph) -> Vec<(String, String, u8)> {
    let id = |i: u32| g.nodes[i as usize].1.clone();
    let mut out: Vec<_> = g.edges.iter().map(|e| (id(e.0), id(e.1), e.2)).collect();
    out.sort();
    out
}

fn line(a: &str, b: &str, kind: u8) -> (String, String, u8) {
    (a.into(), b.into(), kind)
}

#[test]
fn note_links_become_one_line_per_pair_and_missing_targets_are_left_out() {
    let conn = setup();
    note(
        &conn,
        "Notebooks/Projects/Site/Plan.md",
        "See [[Notes]], [[Nowhere]] and [[Plan]].",
    );
    note(
        &conn,
        "Notebooks/Projects/Site/Notes.md",
        "Back to [[Plan]].",
    );
    let g = build(&conn, false, &|_| true).unwrap();
    assert_eq!(
        lines(&g),
        [line(
            "Notebooks/Projects/Site/Notes.md",
            "Notebooks/Projects/Site/Plan.md",
            EDGE_LINK
        )]
    );
    assert_eq!(g.groups, ["Projects/Site"]);
}

#[test]
fn a_shared_name_goes_to_the_note_beside_and_an_alias_counts() {
    let conn = setup();
    note(&conn, "Notebooks/A/Index.md", "a");
    note(&conn, "Notebooks/B/Index.md", "b");
    note(&conn, "Notebooks/B/Page.md", "[[Index]] and [[the other]]");
    note(
        &conn,
        "Notebooks/C/Long.md",
        "---\naliases: [The Other]\n---\nc",
    );
    let g = build(&conn, false, &|_| true).unwrap();
    assert_eq!(
        lines(&g),
        [
            line("Notebooks/B/Page.md", "Notebooks/B/Index.md", EDGE_LINK),
            line("Notebooks/B/Page.md", "Notebooks/C/Long.md", EDGE_LINK),
        ]
    );
}

#[test]
fn tasks_hang_from_their_list_and_join_their_notes_and_neighbours() {
    let conn = setup();
    note(&conn, "Notebooks/Plan.md", "plan");
    let one = task(&conn, "a", "Build it", None);
    let two = task(&conn, "b", "Ship it", Some("a"));
    link(&conn, &one, "vault_note", "Notebooks/Plan.md");
    link(&conn, &one, "url", "https://example.com/spec");
    tasks::add_dependency(&conn, &two.id, &one.id, "test").unwrap();
    let g = build(&conn, false, &|_| true).unwrap();
    assert_eq!(
        lines(&g),
        [
            line("a", "Notebooks/Plan.md", EDGE_TASK_NOTE),
            line("a", "in-1", EDGE_IN_LIST),
            // The sub-task line and the dependency are the same pair, drawn once.
            line("b", "a", EDGE_TASK_TASK),
            line("b", "in-1", EDGE_IN_LIST),
        ]
    );
    assert!(g.nodes.iter().any(|n| n.0 == LIST && n.2 == "Site"));
    assert!(
        g.nodes
            .iter()
            .any(|n| n.0 == TASK && n.2 == "Build it (SITE-001)")
    );
}

#[test]
fn finished_tasks_come_only_when_asked_and_refused_notes_never() {
    let conn = setup();
    note(&conn, "Notebooks/Open.md", "[[Hidden]]");
    note(&conn, "Notebooks/Hidden.md", "h");
    let done = task(&conn, "a", "Old", None);
    conn.execute(
        "UPDATE tasks SET status = 'complete' WHERE id = ?1",
        [&done.id],
    )
    .unwrap();
    let shown = |p: &str| !p.ends_with("Hidden.md");

    let g = build(&conn, false, &shown).unwrap();
    assert_eq!(
        g.nodes.len(),
        1,
        "no task, so no list either: {:?}",
        g.nodes
    );
    assert!(g.edges.is_empty());

    let g = build(&conn, true, &shown).unwrap();
    assert!(g.nodes.iter().any(|n| n.0 == TASK && n.4 == 1));
    assert!(g.nodes.iter().all(|n| !n.1.ends_with("Hidden.md")));
}
