use super::*;

fn add(conn: &rusqlite::Connection, initiative: &str, title: &str) -> Task {
    create_task(
        conn,
        &uuid::Uuid::new_v4().to_string(),
        initiative,
        &NewTask {
            title,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn any_word_search_ranks_by_how_many_words_a_task_holds() {
    let conn = crate::test_template::memory();
    let space = create_space(&conn, "s1", "Home", "home").unwrap();
    let initiative = create_initiative(&conn, "i1", &space.id, None, "Chores", "chores", "HOME")
        .unwrap()
        .id;
    let both = add(&conn, &initiative, "Topics screen on the phone");
    add(&conn, &initiative, "Topic strip");
    add(&conn, &initiative, "Water the garden");

    let filter = TaskFilter::default();
    let asked = TaskFilter {
        search: Some("what about the topics on my phone widget".into()),
        ..Default::default()
    };
    assert!(list_tasks(&conn, &asked).unwrap().is_empty());

    let found =
        search_any_word(&conn, &filter, "what about the topics on my phone widget").unwrap();
    assert_eq!(found[0].0.id, both.id);
    assert_eq!(found[0].1, 2);
    assert_eq!(
        found.len(),
        1,
        "a task holding none of the words is left out"
    );
    assert!(search_any_word(&conn, &filter, "").unwrap().is_empty());
}

#[test]
fn work_reports_are_found_by_any_word_newest_per_task() {
    let conn = crate::test_template::memory();
    let space = create_space(&conn, "s1", "Home", "home").unwrap();
    create_initiative(&conn, "i1", &space.id, None, "Chores", "chores", "HOME").unwrap();
    let task = create_task(
        &conn,
        "t1",
        "i1",
        &NewTask {
            title: "Fix the pump",
            ..Default::default()
        },
    )
    .unwrap();
    conn.execute(
        "INSERT INTO task_checkpoints (task_id, actor, summary, created_at)
         VALUES (?1, 'helper', 'the valve leaks', '2026-01-01 00:00:00')",
        [&task.id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO task_comments (task_id, author, body, created_at)
         VALUES (?1, 'other', 'new valve ordered', '2026-01-02 00:00:00')",
        [&task.id],
    )
    .unwrap();

    let found = search_work(&conn, "what happened with the valve", true, true, 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].text, "new valve ordered");
    assert_eq!(found[0].by, "other");

    let only_checkpoints = search_work(&conn, "valve", true, false, 10).unwrap();
    assert_eq!(only_checkpoints[0].by, "helper");
    assert!(
        search_work(&conn, "valve", false, false, 10)
            .unwrap()
            .is_empty()
    );
}
