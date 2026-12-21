//! Bulk park, unpark, archive and restore (sql 246): a preview names the tasks, an apply runs
//! that plan once, and an undo takes the whole batch back.

use super::tests::{claim_as, make, setup};
use super::*;
use crate::pool::Database;

fn get(db: &Database, id: &str) -> Task {
    db.with_conn(|c| get_task(c, id)).unwrap().unwrap()
}

fn ids(refs: &[&str]) -> BulkSelector {
    BulkSelector {
        ids: refs.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

fn preview(db: &Database, action: BulkAction, sel: &BulkSelector) -> Result<BulkPreview> {
    db.with_conn(|c| preview_bulk(c, action, sel, "env:codex", Some("quiet backlog")))
}

fn apply(db: &Database, p: &BulkPreview) -> Result<BulkApplied> {
    db.with_conn(|c| apply_bulk(c, &p.plan_id, &p.plan_hash, "env:codex", None))
}

fn quiet(db: &Database, id: &str, days: i64) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE tasks SET updated_at = datetime('now', ?1) WHERE id = ?2",
            params![format!("-{days} days"), id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn four() -> (Database, String) {
    let (db, initiative) = setup();
    for n in 1..=4 {
        make(&db, &format!("tk-{n}"), &initiative, None).unwrap();
    }
    (db, initiative)
}

#[test]
fn a_selector_picks_quiet_open_tasks_and_a_preview_changes_nothing() {
    let (db, initiative) = four();
    quiet(&db, "tk-1", 100);
    quiet(&db, "tk-2", 100);
    quiet(&db, "tk-3", 10);
    let sel = BulkSelector {
        initiative_id: Some(initiative),
        quiet_days: Some(60),
        ..Default::default()
    };
    let p = preview(&db, BulkAction::Park, &sel).unwrap();
    assert_eq!(p.count, 2, "{p:?}");
    assert!(p.plan_id.starts_with("bulk-"));
    assert_eq!(p.plan_hash.len(), 24);
    for id in ["tk-1", "tk-2", "tk-3", "tk-4"] {
        assert!(get(&db, id).hold.is_none(), "{id} was held by a preview");
    }
}

#[test]
fn apply_parks_every_task_once_and_the_hold_names_who_and_the_batch() {
    let (db, _) = four();
    let p = preview(&db, BulkAction::Park, &ids(&["tk-1", "tk-2", "tk-3"])).unwrap();
    let done = apply(&db, &p).unwrap();
    assert_eq!(done.changed.len(), 3, "{:?}", done.skipped);
    for id in ["tk-1", "tk-2", "tk-3"] {
        let task = get(&db, id);
        assert_eq!(task.hold.as_deref(), Some("parked"), "{id}");
        assert!(task.shelved_at.is_some());
    }
    assert!(get(&db, "tk-4").hold.is_none());
    let log = db.with_conn(|c| hold_log(c, "tk-1")).unwrap();
    assert_eq!(log[0].by, "env:codex");
    assert!(
        log[0]
            .reason
            .as_deref()
            .unwrap()
            .starts_with(&format!("[{}]", p.plan_id))
    );
    // A plan runs once.
    let again = apply(&db, &p).unwrap_err().to_string();
    assert!(again.contains("run once"), "{again}");
}

#[test]
fn a_plan_with_the_wrong_hash_or_the_wrong_maker_or_an_old_preview_is_refused() {
    let (db, _) = four();
    let p = preview(&db, BulkAction::Park, &ids(&["tk-1", "tk-2"])).unwrap();
    let err = db
        .with_conn(|c| apply_bulk(c, &p.plan_id, "0123456789abcdef01234567", "env:codex", None))
        .unwrap_err()
        .to_string();
    assert!(err.contains("hash does not match"), "{err}");
    let err = db
        .with_conn(|c| apply_bulk(c, &p.plan_id, &p.plan_hash, "env:gemini", None))
        .unwrap_err()
        .to_string();
    assert!(err.contains("someone else"), "{err}");
    db.with_conn(|c| {
        c.execute(
            "UPDATE task_bulk_plans SET created_at = datetime('now', '-31 minutes')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let err = apply(&db, &p).unwrap_err().to_string();
    assert!(err.contains("preview again"), "{err}");
    assert!(get(&db, "tk-1").hold.is_none());
}

#[test]
fn a_task_changed_since_the_preview_is_skipped_and_the_rest_still_run() {
    let (db, _) = four();
    let p = preview(&db, BulkAction::Park, &ids(&["tk-1", "tk-2", "tk-3"])).unwrap();
    db.with_conn(|c| {
        update_task(
            c,
            "tk-2",
            &TaskPatch {
                title: Some("Edited by someone".into()),
                ..Default::default()
            },
            None,
        )?;
        Ok(())
    })
    .unwrap();
    let done = apply(&db, &p).unwrap();
    assert_eq!(done.changed.len(), 2);
    assert_eq!(done.skipped.len(), 1);
    assert!(done.skipped[0].reason.contains("changed since the preview"));
    assert!(get(&db, "tk-2").hold.is_none());
    assert_eq!(get(&db, "tk-3").hold.as_deref(), Some("parked"));
}

#[test]
fn a_task_someone_is_working_on_or_already_held_is_left_out_with_a_reason() {
    let (db, _) = four();
    claim_as(&db, "tk-1", "builder").unwrap();
    db.with_conn(|c| park_tasks(c, &["tk-2".to_string()], "owner", None).map(|_| ()))
        .unwrap();
    let p = preview(&db, BulkAction::Park, &ids(&["tk-1", "tk-2", "tk-3"])).unwrap();
    assert_eq!(p.count, 1);
    assert_eq!(p.skipped_total, 2);
    let reasons: Vec<&str> = p.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert!(
        reasons.iter().any(|r| r.contains("is working on it")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("already parked")),
        "{reasons:?}"
    );
}

#[test]
fn undo_lifts_what_the_batch_parked_and_leaves_what_someone_changed() {
    let (db, _) = four();
    let p = preview(&db, BulkAction::Park, &ids(&["tk-1", "tk-2", "tk-3"])).unwrap();
    apply(&db, &p).unwrap();
    // The owner lifted tk-2 and parked it again by hand: it is no longer this batch's.
    db.with_conn(|c| {
        lift_holds(c, &["tk-2".to_string()], "owner")?;
        park_tasks(c, &["tk-2".to_string()], "owner", Some("by hand"))?;
        Ok(())
    })
    .unwrap();
    let other = db
        .with_conn(|c| undo_bulk(c, &p.plan_id, "env:gemini", false))
        .unwrap_err()
        .to_string();
    assert!(other.contains("someone else"), "{other}");
    let undone = db
        .with_conn(|c| undo_bulk(c, &p.plan_id, "env:codex", false))
        .unwrap();
    assert_eq!(undone.restored.len(), 2, "{undone:?}");
    assert_eq!(undone.skipped.len(), 1);
    assert!(get(&db, "tk-1").hold.is_none());
    assert!(get(&db, "tk-1").shelved_at.is_none());
    assert_eq!(get(&db, "tk-2").hold.as_deref(), Some("parked"));
    let log = db.with_conn(|c| hold_log(c, "tk-1")).unwrap();
    assert_eq!(log[1].by, format!("undo:{}", p.plan_id));
    let twice = db
        .with_conn(|c| undo_bulk(c, &p.plan_id, "owner", true))
        .unwrap_err()
        .to_string();
    assert!(twice.contains("only an applied plan"), "{twice}");
}

#[test]
fn archive_takes_sub_tasks_first_and_undo_brings_parent_then_sub_task_back() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    make(&db, "tk-2", &initiative, Some("tk-1")).unwrap();
    make(&db, "tk-3", &initiative, None).unwrap();
    // The parent alone cannot go: its sub-task would be left showing.
    let alone = preview(&db, BulkAction::Archive, &ids(&["tk-1"]))
        .unwrap_err()
        .to_string();
    assert!(alone.contains("nothing to archive"), "{alone}");
    let p = preview(&db, BulkAction::Archive, &ids(&["tk-1", "tk-2", "tk-3"])).unwrap();
    assert_eq!(p.count, 3);
    assert_eq!(p.items[0].id, "tk-2".to_string().as_str(), "{:?}", p.items);
    let done = apply(&db, &p).unwrap();
    assert_eq!(done.changed.len(), 3, "{:?}", done.skipped);
    for id in ["tk-1", "tk-2", "tk-3"] {
        assert!(get(&db, id).archived_at.is_some(), "{id}");
    }
    let undone = db
        .with_conn(|c| undo_bulk(c, &p.plan_id, "env:codex", false))
        .unwrap();
    assert_eq!(undone.restored.len(), 3, "{undone:?}");
    for id in ["tk-1", "tk-2", "tk-3"] {
        assert!(get(&db, id).archived_at.is_none(), "{id}");
    }
}

#[test]
fn restore_comes_back_parent_first_and_cannot_be_undone() {
    let (db, initiative) = setup();
    make(&db, "tk-1", &initiative, None).unwrap();
    make(&db, "tk-2", &initiative, Some("tk-1")).unwrap();
    db.with_conn(|c| archive_task(c, "tk-1", true, "owner"))
        .unwrap();
    let sel = BulkSelector {
        initiative_id: Some(initiative),
        ..Default::default()
    };
    let p = preview(&db, BulkAction::Restore, &sel).unwrap();
    assert_eq!(p.items[0].id, "tk-1");
    let done = apply(&db, &p).unwrap();
    assert!(
        done.changed.contains(&"AGENT-HQ-001".to_string()),
        "{done:?}"
    );
    assert!(get(&db, "tk-2").archived_at.is_none());
    let err = db
        .with_conn(|c| undo_bulk(c, &p.plan_id, "env:codex", false))
        .unwrap_err()
        .to_string();
    assert!(err.contains("make a new plan with archive"), "{err}");
}

#[test]
fn unpark_needs_someone_who_may_lift_a_hold() {
    let (db, _) = four();
    db.with_conn(|c| park_tasks(c, &["tk-1".to_string()], "owner", None).map(|_| ()))
        .unwrap();
    let p = preview(&db, BulkAction::Unpark, &ids(&["tk-1"])).unwrap();
    let err = db
        .with_conn(|c| apply_bulk(c, &p.plan_id, &p.plan_hash, "env:codex", None))
        .unwrap_err()
        .to_string();
    assert!(err.contains("only the owner"), "{err}");
    assert_eq!(get(&db, "tk-1").hold.as_deref(), Some("parked"));
    let done = db
        .with_conn(|c| {
            apply_bulk(
                c,
                &p.plan_id,
                &p.plan_hash,
                "env:codex",
                Some("rule:revive"),
            )
        })
        .unwrap();
    assert_eq!(done.changed.len(), 1);
    assert!(get(&db, "tk-1").hold.is_none());
}

#[test]
fn a_selector_needs_a_filter_and_a_plan_has_a_ceiling() {
    let (db, _) = four();
    let none = preview(&db, BulkAction::Archive, &BulkSelector::default())
        .unwrap_err()
        .to_string();
    assert!(none.contains("say which tasks"), "{none}");
    let both = BulkSelector {
        ids: vec!["tk-1".into()],
        tag: Some("x".into()),
        ..Default::default()
    };
    assert!(
        preview(&db, BulkAction::Park, &both)
            .unwrap_err()
            .to_string()
            .contains("not both")
    );
    let many = BulkSelector {
        ids: (0..=MAX_BULK_ITEMS).map(|n| format!("tk-{n}")).collect(),
        ..Default::default()
    };
    let err = preview(&db, BulkAction::Park, &many)
        .unwrap_err()
        .to_string();
    assert!(err.contains("more than 500"), "{err}");
}
