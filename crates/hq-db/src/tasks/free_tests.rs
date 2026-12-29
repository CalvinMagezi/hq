//! A task the owner frees can be claimed at once, and the old token is dead.

use super::tests::{make, setup};
use super::*;

const CONFIGURED_TTL: i64 = 900;

fn who(actor: &str) -> LeaseIdentity<'_> {
    LeaseIdentity {
        actor,
        ..Default::default()
    }
}

#[test]
fn a_freed_task_is_claimable_at_once_and_the_old_token_stops_working() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-free", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let claimed = claim(c, &id, &who("pr_builder"), CONFIGURED_TTL, false)?;
        set_quiet(c, &claimed.session.id, MAX_QUIET_MINUTES)?;

        assert_eq!(free_task(c, &id, "web")?, 1);
        assert_eq!(free_task(c, &id, "web")?, 0);
        assert!(use_lease(c, &claimed.token, CONFIGURED_TTL).is_err());
        claim(c, &id, &who("pr_painter"), CONFIGURED_TTL, false)?;

        let thread: Vec<String> = list_comments(c, &id)?.into_iter().map(|m| m.body).collect();
        assert!(
            thread
                .iter()
                .any(|b| b.contains("freed this task from pr_builder")),
            "{thread:?}"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_release_does_not_reopen_a_task_completed_while_it_was_held() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-done", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let claimed = claim(c, &id, &who("pr_builder"), CONFIGURED_TTL, false)?;
        let done = TaskPatch {
            status: Some(STATUS_COMPLETE.to_string()),
            ..Default::default()
        };
        update_task_as(c, &id, &done, None, &WriteCtx::default())?;

        let released = release(
            c,
            &claimed.token,
            Some(STATUS_TO_DO),
            "handing it back",
            CONFIGURED_TTL,
        )?;

        assert!(!released.status_applied);
        assert!(!released.current);
        assert_eq!(released.task.status, STATUS_COMPLETE);
        assert!(released.session.ended_at.is_some());
        let thread: Vec<String> = list_comments(c, &id)?.into_iter().map(|m| m.body).collect();
        assert!(
            thread.iter().any(|b| b.contains("was already completed")),
            "{thread:?}"
        );
        Ok(())
    })
    .unwrap();
}
