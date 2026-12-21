//! Row versions (sql 244): `if_version` refuses an update made on a stale read, and add/remove
//! change single tags and assignees without undoing another writer's change.

use super::tests::{make, setup};
use super::*;

fn get(db: &crate::pool::Database, id: &str) -> Task {
    db.with_conn(|c| get_task(c, id)).unwrap().unwrap()
}

fn patch_title(
    db: &crate::pool::Database,
    id: &str,
    title: &str,
    if_version: Option<i64>,
) -> Result<Task> {
    let patch = TaskPatch {
        title: Some(title.to_string()),
        if_version,
        ..Default::default()
    };
    db.with_conn(|c| update_task(c, id, &patch, None))
}

#[test]
fn every_change_moves_the_version_and_a_stale_one_is_refused() {
    let (db, init) = setup();
    make(&db, "tk-1", &init, None).unwrap();
    let v0 = get(&db, "tk-1").version;

    let first = patch_title(&db, "tk-1", "one", Some(v0)).unwrap();
    assert!(first.version > v0, "an update moves the version");

    // A second writer still holding v0 is refused and told what the task is now.
    let err = patch_title(&db, "tk-1", "two", Some(v0))
        .unwrap_err()
        .to_string();
    assert!(err.contains("changed since you read it"), "{err}");
    assert!(err.contains(&format!("now {}", first.version)), "{err}");
    assert_eq!(
        get(&db, "tk-1").title,
        "one",
        "the stale write changed nothing"
    );

    // A plain SQL write from any other path moves it too, so a guard never misses one.
    let before = get(&db, "tk-1").version;
    db.with_conn(|c| {
        c.execute("UPDATE tasks SET priority = 'high' WHERE id = 'tk-1'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(get(&db, "tk-1").version > before);

    // With the current version it goes through; without one it always does.
    let now = get(&db, "tk-1").version;
    patch_title(&db, "tk-1", "three", Some(now)).unwrap();
    patch_title(&db, "tk-1", "four", None).unwrap();
}

#[test]
fn adding_and_removing_single_entries_keeps_the_other_writers_changes() {
    let (db, init) = setup();
    make(&db, "tk-1", &init, None).unwrap();
    let set = |tags: &[&str], assignees: &[&str]| {
        let patch = TaskPatch {
            tags: Some(tags.iter().map(|s| s.to_string()).collect()),
            assignees: Some(assignees.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        };
        db.with_conn(|c| update_task(c, "tk-1", &patch, None))
            .unwrap();
    };
    set(&["a", "b"], &["alice"]);

    // Two writers each add one entry from the same read; both survive.
    let strings = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for (tag, who) in [("c", "bob"), ("d", "carol")] {
        let patch = TaskPatch {
            add_tags: strings(&[tag]),
            add_assignees: strings(&[who]),
            ..Default::default()
        };
        db.with_conn(|c| update_task(c, "tk-1", &patch, None))
            .unwrap();
    }
    let task = get(&db, "tk-1");
    let mut tags = task.tags.clone();
    tags.sort();
    assert_eq!(tags, ["a", "b", "c", "d"]);
    let mut who = task.assignees.clone();
    who.sort();
    assert_eq!(who, ["alice", "bob", "carol"]);

    let patch = TaskPatch {
        remove_tags: strings(&["a", "missing"]),
        remove_assignees: strings(&["alice"]),
        add_tags: strings(&["b"]),
        ..Default::default()
    };
    db.with_conn(|c| update_task(c, "tk-1", &patch, None))
        .unwrap();
    let task = get(&db, "tk-1");
    assert!(!task.tags.contains(&"a".to_string()));
    assert_eq!(
        task.tags.iter().filter(|t| *t == "b").count(),
        1,
        "no duplicate"
    );
    assert!(!task.assignees.contains(&"alice".to_string()));
    assert!(task.assignees.contains(&"bob".to_string()));
}
