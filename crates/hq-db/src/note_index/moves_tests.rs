use std::fs;
use std::path::Path;

use rusqlite::Connection;

use crate::search::{reconcile_path, sync_index};
use crate::tasks;

const TEXT: &str = "# Plan\n\nA plan long enough to be told apart from a stub or a template.\n";

fn write(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn rename(root: &Path, from: &str, to: &str) {
    fs::create_dir_all(root.join(to).parent().unwrap()).unwrap();
    fs::rename(root.join(from), root.join(to)).unwrap();
}

fn linked_to(conn: &Connection) -> Vec<String> {
    tasks::list_task_links(conn, "SITE-001")
        .unwrap()
        .into_iter()
        .map(|l| l.reference)
        .collect()
}

fn setup(root: &Path, body: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&conn).unwrap();
    write(root, "Notebooks/Plan.md", body);
    sync_index(&conn, &root.join("Notebooks")).unwrap();
    tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE").unwrap();
    let task = tasks::create_task(
        &conn,
        "a",
        "in-1",
        &tasks::NewTask {
            title: "Build it",
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
    tasks::add_task_link(
        &conn,
        &task.id,
        "vault_note",
        "Notebooks/Plan.md",
        "",
        None,
        "test",
    )
    .unwrap();
    conn
}

#[test]
fn a_scan_follows_a_note_renamed_outside_hq() {
    let dir = tempfile::tempdir().unwrap();
    let conn = setup(dir.path(), TEXT);
    rename(
        dir.path(),
        "Notebooks/Plan.md",
        "Notebooks/Old/Plan 2026.md",
    );
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    assert_eq!(linked_to(&conn), ["Notebooks/Old/Plan 2026.md"]);
}

#[test]
fn the_watcher_follows_a_rename_when_it_reads_the_new_name_first() {
    let dir = tempfile::tempdir().unwrap();
    let conn = setup(dir.path(), TEXT);
    rename(dir.path(), "Notebooks/Plan.md", "Notebooks/Next.md");
    reconcile_path(&conn, dir.path(), "Notebooks/Next.md").unwrap();
    reconcile_path(&conn, dir.path(), "Notebooks/Plan.md").unwrap();
    assert_eq!(linked_to(&conn), ["Notebooks/Next.md"]);
}

#[test]
fn a_copy_and_a_stub_are_not_moves() {
    let dir = tempfile::tempdir().unwrap();
    let conn = setup(dir.path(), TEXT);
    write(dir.path(), "Notebooks/Copy.md", TEXT);
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    assert_eq!(linked_to(&conn), ["Notebooks/Plan.md"]);

    let dir = tempfile::tempdir().unwrap();
    let conn = setup(dir.path(), "# Plan\n");
    rename(dir.path(), "Notebooks/Plan.md", "Notebooks/Next.md");
    sync_index(&conn, &dir.path().join("Notebooks")).unwrap();
    assert_eq!(linked_to(&conn), ["Notebooks/Plan.md"]);
}
