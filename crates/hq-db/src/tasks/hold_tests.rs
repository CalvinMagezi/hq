//! Holds (sql 242): a parked or proposed task stays out of the queue, the open counts and every
//! claim, and nothing but the owner or a named rule lifts it.

use super::tests::{claim_as, make, setup};
use super::*;

fn ids(refs: &[&str]) -> Vec<String> {
    refs.iter().map(|s| s.to_string()).collect()
}

fn query() -> NextTaskQuery<'static> {
    NextTaskQuery {
        assignee: "builder",
        include_unassigned: true,
        initiative_id: None,
        tag: None,
        no_code_work: false,
        resume_after_secs: None,
    }
}

fn get(db: &crate::pool::Database, id: &str) -> Task {
    db.with_conn(|c| get_task(c, id)).unwrap().unwrap()
}

#[test]
fn parking_three_tasks_then_claiming_a_fourth_leaves_the_three_parked() {
    let (db, initiative) = setup();
    for n in 1..=4 {
        make(&db, &format!("tk-{n}"), &initiative, None).unwrap();
    }
    db.with_conn(|c| {
        set_initiative_shelved(c, &initiative, true)?;
        let out = park_tasks(c, &ids(&["tk-1", "tk-2", "tk-3"]), "owner", Some("triage"))?;
        assert_eq!(out.changed.len(), 3, "{:?}", out.skipped);
        Ok(())
    })
    .unwrap();
    claim_as(&db, "tk-4", "builder").unwrap();
    for n in 1..=3 {
        let task = get(&db, &format!("tk-{n}"));
        assert_eq!(task.hold.as_deref(), Some(HOLD_PARKED), "tk-{n}");
        assert!(task.shelved_at.is_some(), "tk-{n} came back into view");
    }
    // The queue never offers them, however long the claim loop runs.
    db.with_conn(|c| {
        assert!(next_task(c, &query())?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_queue_the_overview_and_claims_skip_parked_and_proposed_tasks() {
    let (db, initiative) = setup();
    for n in 1..=3 {
        make(&db, &format!("tk-{n}"), &initiative, None).unwrap();
    }
    db.with_conn(|c| {
        park_tasks(c, &ids(&["tk-1"]), "owner", None)?;
        propose_task(c, "tk-2", "intake:mail", Some("from an email"))?;
        let next = next_task(c, &query())?.expect("tk-3 is free");
        assert_eq!(next.id, "tk-3");
        let overview = overview(c)?;
        assert_eq!(overview["could_start_now"]["count"], 1, "{overview}");
        for held in ["tk-1", "tk-2"] {
            let err = claim(c, held, &super::tests::who("builder"), 1800, false)
                .unwrap_err()
                .to_string();
            assert!(err.contains("only the owner"), "{err}");
            let patch = TaskPatch {
                status: Some(STATUS_IN_PROGRESS.to_string()),
                ..Default::default()
            };
            assert!(update_task(c, held, &patch, None).is_err(), "{held}");
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_the_owner_or_a_named_rule_lifts_and_the_log_names_who() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    make(&db, "tk-2", &initiative, None).unwrap();
    db.with_conn(|c| {
        park_tasks(
            c,
            &ids(&["tk-1", "tk-2"]),
            "rule:backlog-decay",
            Some("idle 90 days"),
        )?;
        // An agent's own unshelve cannot release a held task.
        let out = unshelve_tasks_as(c, &ids(&["tk-1"]), None)?;
        assert!(out.changed.is_empty());
        assert!(out.skipped[0].reason.contains("only the owner"));
        assert_eq!(hold_of(c, "tk-1")?.as_deref(), Some(HOLD_PARKED));
        assert_eq!(held_among(c, &ids(&["tk-1", "tk-2"]))?.len(), 2);

        // A rule lifts one and says so.
        let out = lift_holds(c, &ids(&["tk-1"]), "rule:revived-by-comment")?;
        assert_eq!(out.changed, vec!["tk-1".to_string()]);
        let log = hold_log(c, "tk-1")?;
        assert_eq!(log.len(), 2);
        assert_eq!(
            (log[0].action.as_str(), log[0].by.as_str()),
            ("park", "rule:backlog-decay")
        );
        assert_eq!(
            (log[1].action.as_str(), log[1].by.as_str()),
            ("lift", "rule:revived-by-comment")
        );
        assert!(get_task(c, "tk-1")?.unwrap().shelved_at.is_none());

        // The owner's door lifts the other.
        unshelve_tasks(c, &ids(&["tk-2"]))?;
        assert!(hold_of(c, "tk-2")?.is_none());
        let log = hold_log(c, "tk-2")?;
        assert_eq!(log[1].by, "owner");
        Ok(())
    })
    .unwrap();
}

#[test]
fn shelving_an_open_task_parks_it_but_a_finished_one_is_only_hidden() {
    let (db, initiative) = setup();
    make(&db, "tk-open", &initiative, None).unwrap();
    make(&db, "tk-done", &initiative, None).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE tasks SET status = 'complete' WHERE id = 'tk-done'",
            [],
        )?;
        shelve_tasks(c, &ids(&["tk-open", "tk-done"]))?;
        assert_eq!(hold_of(c, "tk-open")?.as_deref(), Some(HOLD_PARKED));
        assert!(hold_of(c, "tk-done")?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn claiming_a_child_does_not_bring_back_a_parked_parent() {
    let (db, initiative) = setup();
    make(&db, "tk-parent", &initiative, None).unwrap();
    make(&db, "tk-child", &initiative, Some("tk-parent")).unwrap();
    db.with_conn(|c| {
        park_tasks(c, &ids(&["tk-parent"]), "owner", None)?;
        Ok(())
    })
    .unwrap();
    claim_as(&db, "tk-child", "builder").unwrap();
    assert!(get(&db, "tk-parent").shelved_at.is_some());
    assert_eq!(get(&db, "tk-parent").hold.as_deref(), Some(HOLD_PARKED));
}

#[test]
fn the_migration_parks_open_shelved_work_and_leaves_finished_work_alone() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    crate::migrations::apply_before(&conn, "242_task_hold").unwrap();
    conn.execute_batch(
        "INSERT INTO spaces (id, name, slug) VALUES ('s', 'S', 's');
         INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('i', 's', 'I', 'i', 'I');
         INSERT INTO tasks (id, initiative_id, display_id, title, status, shelved_at)
             VALUES ('open', 'i', 'I-1', 'a', 'to_do', '2026-12-20 10:00:00');
         INSERT INTO tasks (id, initiative_id, display_id, title, status, shelved_at)
             VALUES ('fin', 'i', 'I-2', 'b', 'complete', '2026-12-20 10:00:00');
         INSERT INTO tasks (id, initiative_id, display_id, title, status)
             VALUES ('plain', 'i', 'I-3', 'c', 'to_do');",
    )
    .unwrap();
    crate::migrations::run(&conn).unwrap();
    let hold = |id: &str| -> Option<String> {
        conn.query_row("SELECT hold FROM tasks WHERE id = ?1", [id], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(hold("open").as_deref(), Some("parked"));
    assert_eq!(hold("fin"), None);
    assert_eq!(hold("plain"), None);
    let logged: i64 = conn
        .query_row("SELECT COUNT(*) FROM task_hold_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(logged, 1);
}
