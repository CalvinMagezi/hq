use super::*;
use crate::Database;

const TTL: i64 = 900;

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        create_initiative(
            c, "in-1", "personal", None, "Agent HQ", "agent-hq", "AGENT-HQ",
        )?;
        Ok(())
    })
    .unwrap();
    db
}

fn add(c: &Connection, id: &str, title: &str) {
    create_task(
        c,
        id,
        "in-1",
        &NewTask {
            title,
            created_by: "test",
            ..Default::default()
        },
    )
    .unwrap();
}

/// Makes `id` look untouched for `days` days. Call after everything else that writes to it.
fn age(c: &Connection, id: &str, days: u32) {
    c.execute(
        "UPDATE task_last_activity SET at = datetime('now', ?2) WHERE task_id = ?1",
        params![id, format!("-{days} days")],
    )
    .unwrap();
}

fn status(c: &Connection, id: &str, status: &str) {
    let patch = TaskPatch {
        status: Some(status.into()),
        ..Default::default()
    };
    update_task(c, id, &patch, None).unwrap();
}

fn ids(tasks: &[TidyTask]) -> Vec<&str> {
    tasks.iter().map(|t| t.task_id.as_str()).collect()
}

#[test]
fn only_work_nobody_said_matters_decays() {
    let db = db();
    db.with_conn(|c| {
        for id in ["old", "fresh", "urgent", "secure", "dated", "mine"] {
            add(c, id, id);
        }
        c.execute(
            "UPDATE tasks SET priority = 'urgent' WHERE id = 'urgent'",
            [],
        )?;
        c.execute(
            "INSERT INTO task_tags (task_id, tag) VALUES ('secure', 'Security')",
            [],
        )?;
        c.execute(
            "UPDATE tasks SET due_date = date('now', '+5 days') WHERE id = 'dated'",
            [],
        )?;
        c.execute(
            "INSERT INTO task_assignees (task_id, assignee) VALUES ('mine', 'owner')",
            [],
        )?;
        for id in ["old", "urgent", "secure", "dated", "mine"] {
            age(c, id, 61);
        }
        age(c, "fresh", 59);
        let keep = vec!["security".to_string()];
        assert_eq!(ids(&quiet_to_dos(c, 60, &keep, TTL)?), ["old"]);
        assert!(quiet_to_dos(c, 0, &keep, TTL)?.is_empty(), "0 turns it off");
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_shelved_task_is_archived_only_when_the_pass_shelved_it() {
    let db = db();
    db.with_conn(|c| {
        add(c, "ours", "ours");
        add(c, "theirs", "theirs");
        age(c, "ours", 61);
        let quiet = quiet_to_dos(c, 60, &[], TTL)?;
        assert_eq!(shelve_quiet(c, &quiet, "quiet")?.len(), 1);
        shelve_tasks(c, &["theirs".to_string()])?;
        c.execute(
            "UPDATE tasks SET shelved_at = datetime('now', '-91 days') WHERE shelved_at IS NOT NULL",
            [],
        )?;
        age(c, "ours", 151);
        age(c, "theirs", 151);
        assert_eq!(ids(&long_shelved(c, 90)?), ["ours"]);
        unshelve_tasks(c, &["ours".to_string()])?;
        assert!(
            quiet_to_dos(c, 60, &[], TTL)?.is_empty(),
            "bringing it back counts as activity"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_block_nobody_has_to_decide_is_released() {
    let db = db();
    db.with_conn(|c| {
        for id in ["silent", "lane", "asked", "said", "waits"] {
            add(c, id, id);
            status(c, id, STATUS_BLOCKED);
        }
        let block = |id: &str, reason: &str, on: Option<&str>| {
            c.execute(
                "UPDATE tasks SET blocked_reason = ?2, waiting_on = ?3 WHERE id = ?1",
                params![id, reason, on],
            )
            .unwrap();
        };
        block(
            "lane",
            &format!(
                "session `s` (claude-code) {LANE_BLOCKED_AT_LAUNCH} before its prompt was typed"
            ),
            None,
        );
        block("asked", "which of the two designs?", Some("owner"));
        block(
            "said",
            &format!("session `s` (codex) {REPORTED_BLOCKED}. It {LANE_EXITED}"),
            None,
        );
        add(c, "first", "the thing it needs");
        add_dependency(c, "waits", "first", "test")?;
        for id in ["silent", "lane", "asked", "said", "waits"] {
            age(c, id, 2);
        }
        let mut stuck = ids(&stuck_blocked(c, 24, TTL)?)
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
        stuck.sort();
        assert_eq!(stuck, ["lane", "silent"]);
        let moved = move_tidied(c, &stuck_blocked(c, 24, TTL)?, STATUS_TO_DO, "why")?;
        assert_eq!(moved.len(), 2);
        assert_eq!(get_task(c, "lane")?.unwrap().status, STATUS_TO_DO);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_parent_is_found_once_its_last_sub_task_is_done() {
    let db = db();
    db.with_conn(|c| {
        add(c, "parent", "parent");
        for id in ["a", "b"] {
            create_task(
                c,
                id,
                "in-1",
                &NewTask {
                    title: id,
                    created_by: "test",
                    parent_task_id: Some("parent"),
                    ..Default::default()
                },
            )?;
        }
        // Written past `update_task`, as sub-tasks finished before HQ moved parents on the spot.
        let done = |id: &str| {
            c.execute(
                "UPDATE tasks SET status = 'complete' WHERE id = ?1",
                params![id],
            )
        };
        done("a")?;
        assert!(finished_parents(c, TTL)?.is_empty(), "one is still open");
        done("b")?;
        assert_eq!(ids(&finished_parents(c, TTL)?), ["parent"]);
        let moved = move_tidied(
            c,
            &finished_parents(c, TTL)?,
            STATUS_READY_FOR_REVIEW,
            ROLLED_UP_COMMENT,
        )?;
        assert_eq!(moved.len(), 1);
        status(c, "parent", STATUS_TO_DO);
        assert!(
            finished_parents(c, TTL)?.is_empty(),
            "sent back once, it stays back"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_long_wait_on_the_owner_is_parked_with_a_tag() {
    let db = db();
    db.with_conn(|c| {
        add(c, "old", "old");
        add(c, "new", "new");
        add(c, "other", "other");
        for id in ["old", "new", "other"] {
            status(c, id, STATUS_BLOCKED);
        }
        c.execute("UPDATE tasks SET waiting_on = 'Owner' WHERE id IN ('old', 'new')", [])?;
        c.execute("UPDATE tasks SET waiting_on = 'a release' WHERE id = 'other'", [])?;
        c.execute(
            "UPDATE tasks SET blocked_since = datetime('now', '-31 days') WHERE id IN ('old', 'other')",
            [],
        )?;
        for id in ["old", "new", "other"] {
            age(c, id, 31);
        }
        let waiting = owner_waits(c)?;
        assert_eq!(waiting.len(), 2, "a release is not the owner");
        assert_eq!(waiting[0].task_id, "old");
        assert_eq!(park_long_waits(c, 30)?.len(), 1);
        let task = get_task(c, "old")?.unwrap();
        assert!(task.shelved_at.is_some());
        assert!(task.tags.iter().any(|t| t == NEEDS_YOU_TAG));
        assert!(get_task(c, "new")?.unwrap().shelved_at.is_none());
        unshelve_tasks(c, &["old".to_string()])?;
        assert!(
            park_long_waits(c, 30)?.is_empty(),
            "brought back, it is not put straight away again"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_the_same_title_is_a_duplicate() {
    let db = db();
    db.with_conn(|c| {
        add(c, "t1", "Restore production Convex deploys");
        add(c, "t2", "Release 0.9.1");
        add(c, "done", "Write the runbook");
        status(c, "done", STATUS_COMPLETE);
        let found = |title: &str| {
            open_duplicate_of(c, "in-1", None, title, None)
                .unwrap()
                .map(|t| t.id)
        };
        assert_eq!(
            found("restore Production convex deploys!").as_deref(),
            Some("t1")
        );
        assert_eq!(found("Restore staging Convex deploys"), None);
        assert_eq!(
            found("Restore the production Convex deploys"),
            None,
            "only flagged"
        );
        assert_eq!(found("Release 0.9.2"), None, "the numbers differ");
        assert_eq!(
            found("Write the runbook"),
            None,
            "finished work is not a duplicate"
        );
        assert_eq!(
            open_duplicate_of(c, "in-1", Some("t1"), "Release 0.9.1", None)?.map(|t| t.id),
            None,
            "another parent is another piece of work"
        );
        Ok(())
    })
    .unwrap();
}
