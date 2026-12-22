//! When a silent lease may be taken over: outside agents get at least thirty minutes.

use super::tests::{make, setup};
use super::*;
use std::cell::Cell;

const CONFIGURED_TTL: i64 = 900;

fn who(actor: &str) -> LeaseIdentity<'_> {
    LeaseIdentity {
        actor,
        ..Default::default()
    }
}

fn silent_for(c: &rusqlite::Connection, minutes: i64) {
    c.execute(
        "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', ?1) \
         WHERE ended_at IS NULL",
        rusqlite::params![format!("-{minutes} minutes")],
    )
    .unwrap();
}

thread_local! {
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

fn new_task_id(db: &crate::pool::Database, initiative: &str) -> String {
    let id = format!("tk-{}", NEXT.replace(NEXT.get() + 1));
    make(db, &id, initiative, None).unwrap().id
}

#[test]
fn an_outside_agent_keeps_its_task_through_thirty_silent_minutes() {
    let (db, initiative) = setup();
    let id = new_task_id(&db, &initiative);
    db.with_conn(|c| {
        claim(c, &id, &who("pr_codex"), CONFIGURED_TTL, false)?;
        silent_for(c, 25);
        let refused = claim(c, &id, &who("pr_gemini"), CONFIGURED_TTL, false);
        assert!(refused.unwrap_err().to_string().contains("pr_codex"));

        silent_for(c, 31);
        claim(c, &id, &who("pr_gemini"), CONFIGURED_TTL, false)?;
        let task = get_task(c, &id)?.unwrap();
        let thread: Vec<String> = list_comments(c, &task.id)?
            .into_iter()
            .map(|m| m.body)
            .collect();
        assert!(
            thread
                .iter()
                .any(|b| b.contains("Takes over from pr_codex")),
            "{thread:?}"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_owners_own_agents_keep_the_configured_lease_time() {
    let (db, initiative) = setup();
    let id = new_task_id(&db, &initiative);
    db.with_conn(|c| {
        claim(c, &id, &who("claude-laptop"), CONFIGURED_TTL, false)?;
        silent_for(c, 16);
        claim(c, &id, &who("codex-laptop"), CONFIGURED_TTL, false)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_sql_test_and_the_rust_test_name_the_same_outside_agents() {
    let (db, initiative) = setup();
    let cases = [
        ("pr_codex", true),
        ("grant:abc", true),
        ("mcp:connector/claude", true),
        ("mcp:tasks", true),
        ("mcp:tasks/box", true),
        ("prcodex", false),
        ("env:full", false),
        ("owner@0123", false),
        ("mcp:tasksx", false),
        ("claude", false),
    ];
    let ids: Vec<String> = cases
        .iter()
        .map(|_| new_task_id(&db, &initiative))
        .collect();
    db.with_conn(|c| {
        for ((actor, outside), id) in cases.into_iter().zip(&ids) {
            assert_eq!(is_outside_lease_actor(actor), outside, "{actor}");
            claim(c, id, &who(actor), CONFIGURED_TTL, false)?;
            silent_for(c, 20);
            expire_stale_leases(c, CONFIGURED_TTL)?;
            let task = get_task(c, id)?.unwrap();
            assert_eq!(
                live_lease(c, &task.id, CONFIGURED_TTL)?.is_some(),
                outside,
                "{actor}"
            );
            c.execute(
                "UPDATE task_work_sessions SET ended_at = datetime('now') WHERE ended_at IS NULL",
                [],
            )?;
        }
        Ok(())
    })
    .unwrap();
}
