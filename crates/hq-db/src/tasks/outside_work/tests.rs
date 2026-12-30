//! Matching a pull request to the task and claim it belongs to.

use super::super::tests::{make, setup};
use super::*;

const TTL: i64 = 900;
const LINK: &str = "https://example.com/code/session_abcdef123456";

fn claim_as(c: &Connection, id: &str, actor: &str, session_ref: &str, branch: &str) -> Claimed {
    let who = LeaseIdentity {
        actor,
        external_session_ref: session_ref,
        branch,
        ..Default::default()
    };
    claim(c, id, &who, TTL, false).unwrap()
}

fn clues(texts: &[&str], branch: &str, pushed_at: &str) -> Clues {
    Clues {
        texts: texts.iter().map(|t| t.to_string()).collect(),
        branch: branch.to_string(),
        pushed_at: pushed_at.to_string(),
    }
}

fn now(c: &Connection) -> String {
    c.query_row("SELECT datetime('now')", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_named_task_nobody_holds_is_unheld_and_a_claimed_one_is_matched() {
    let (db, initiative) = setup();
    let task = make(&db, "tk-named", &initiative, None).unwrap();
    db.with_conn(|c| {
        let line = format!("Fix the door\n\nHQ-Task: {}", task.display_id);
        let free = match_work(c, &clues(&[&line], "topic", &now(c)), TTL)?;
        assert_eq!(free.result, WorkResult::Unheld);
        assert_eq!(free.task_id.as_deref(), Some(task.id.as_str()));

        let held = claim_as(c, &task.id, "pr_builder", "", "");
        let mine = match_work(c, &clues(&[&line], "topic", &now(c)), TTL)?;
        assert_eq!(mine.result, WorkResult::Matched);
        assert_eq!(mine.lease_id, Some(held.session.id));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_session_link_or_a_branch_finds_the_claim_without_the_line() {
    let (db, initiative) = setup();
    let by_link = make(&db, "tk-link", &initiative, None).unwrap().id;
    let by_branch = make(&db, "tk-branch", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        claim_as(c, &by_link, "pr_builder", LINK, "");
        claim_as(c, &by_branch, "pr_painter", "", "paint-the-door");

        let trailer = format!("Paint\n\nSession: {LINK}");
        let found = match_work(c, &clues(&[&trailer], "main", &now(c)), TTL)?;
        assert_eq!(found.task_id, Some(by_link.clone()));
        let found = match_work(c, &clues(&["Paint"], "paint-the-door", &now(c)), TTL)?;
        assert_eq!(found.task_id, Some(by_branch.clone()));
        let none = match_work(c, &clues(&["Paint"], "main", &now(c)), TTL)?;
        assert_eq!(none.result, WorkResult::Unnamed);
        Ok(())
    })
    .unwrap();
}

#[test]
fn another_sessions_link_on_a_held_task_is_unheld() {
    let (db, initiative) = setup();
    let task = make(&db, "tk-other", &initiative, None).unwrap();
    db.with_conn(|c| {
        claim_as(c, &task.id, "pr_builder", LINK, "");
        let text = format!(
            "HQ-Task: {}\nSession: https://example.com/code/session_zzzzzz999999",
            task.display_id
        );
        let found = match_work(c, &clues(&[&text], "topic", &now(c)), TTL)?;
        assert_eq!(found.result, WorkResult::Unheld);
        assert_eq!(found.lease_id, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn work_pushed_while_a_claim_ran_stays_matched_after_the_release() {
    let (db, initiative) = setup();
    let task = make(&db, "tk-done", &initiative, None).unwrap();
    db.with_conn(|c| {
        let held = claim_as(c, &task.id, "pr_builder", "", "");
        let pushed = now(c);
        release(c, &held.token, Some(STATUS_READY_FOR_REVIEW), "done", TTL)?;
        let line = format!("HQ-Task: {}", task.display_id);
        let found = match_work(c, &clues(&[&line], "topic", &pushed), TTL)?;
        assert_eq!(found.result, WorkResult::Matched);
        assert_eq!(found.lease_id, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_push_moves_the_claims_last_sign_of_life_but_never_into_the_future() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-sign", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let held = claim_as(c, &id, "pr_builder", "", "");
        c.execute(
            "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', '-1 hour')",
            [],
        )?;
        assert!(!sign_of_life(c, &held.session.id, "2999-01-01T00:00:00Z")?);
        let pushed: String = c.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 minute')",
            [],
            |r| r.get(0),
        )?;
        assert!(sign_of_life(c, &held.session.id, &pushed)?);
        assert!(!sign_of_life(c, &held.session.id, &pushed)?);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_closed_pull_request_stops_counting() {
    let (db, initiative) = setup();
    let task = make(&db, "tk-closed", &initiative, None).unwrap();
    db.with_conn(|c| {
        let pr = OutsidePr {
            repo: "example/app".into(),
            number: 7,
            head_sha: "abc".into(),
            state: "open".into(),
            task_id: Some(task.id.clone()),
            result: WorkResult::Unheld.as_str().into(),
        };
        save_outside_pr(c, &pr)?;
        assert_eq!(unheld_for_task(c, &task.id)?, vec![pr.clone()]);
        assert_eq!(unclaimed_work(c)?.0.len(), 1);
        drop_unlisted(c, "example/app", &[7])?;
        assert_eq!(unheld_for_task(c, &task.id)?.len(), 1);
        drop_unlisted(c, "example/app", &[])?;
        assert!(unheld_for_task(c, &task.id)?.is_empty());
        Ok(())
    })
    .unwrap();
}
