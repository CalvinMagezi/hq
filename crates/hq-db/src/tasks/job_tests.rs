//! Conditional work, checked against the made-up lab samples in `fixtures/site-lab/v1`.

use super::*;
use crate::Database;
use serde_json::Value;

const TTL: i64 = 900;
const DIGEST_A: &str = "sha256:1670fb6f399738ebf3e3c0b3c2984736d4ef83d038279e8760c3c59cb8ec4bc2";

fn fixture(path: &str) -> Value {
    let file = format!(
        "{}/../../fixtures/site-lab/v1/site/{path}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| create_initiative(c, "in-1", "personal", None, "Lab", "lab", "LAB"))
        .unwrap();
    db
}

fn task(c: &Connection, id: &str, estimate: Option<i64>) {
    let new = NewTask {
        title: id,
        created_by: "test",
        estimate_minutes: estimate,
        ..Default::default()
    };
    create_task(c, id, "in-1", &new).unwrap();
}

fn job(c: &Connection, id: &str, needs: &[&str], replay_safe: bool) {
    task(c, id, None);
    let spec = JobSpec {
        needs: needs.iter().map(|n| n.to_string()).collect(),
        replay_safe,
        format: "render.v1".into(),
        ..Default::default()
    };
    set_job(c, id, &spec).unwrap();
}

fn take(c: &Connection, task: &str, who: &str, takeover: bool) -> Result<String> {
    let identity = LeaseIdentity {
        actor: who,
        ..Default::default()
    };
    claim(c, task, &identity, TTL, takeover).map(|claimed| claimed.token)
}

/// An hour passes with nothing heard from anyone.
fn fall_silent(c: &Connection) {
    c.execute_batch(
        "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', '-1 hour') \
             WHERE ended_at IS NULL; \
         UPDATE tasks SET updated_at = datetime('now', '-1 hour'); \
         UPDATE task_comments SET created_at = datetime('now', '-1 hour');",
    )
    .unwrap();
}

fn hand_in(c: &Connection, task: &str, token: &str, key: &str, digest: &str) -> Receipt {
    let result = ResultIn {
        key: key.into(),
        digest: digest.into(),
        artifact: Some("Exports/2027-01/render-1.png".into()),
        bytes_moved: 0,
    };
    job_result(c, task, Claimer::Token(token), &result, TTL).unwrap()
}

fn queue(c: &Connection) -> Vec<String> {
    let query = NextTaskQuery {
        assignee: "worker",
        include_unassigned: true,
        initiative_id: None,
        tag: None,
        no_code_work: false,
        resume_after_secs: Some(TTL),
    };
    next_tasks(c, &query, 20)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect()
}

#[test]
fn the_lab_receipts_get_the_answers_the_fixture_expects() {
    let expected = fixture("expected.json")["task_receipts"].clone();
    let db = db();
    db.with_conn(|c| {
        job(c, "render-1", &[], true);
        let mut tokens = std::collections::HashMap::new();
        let mut answers = Vec::new();
        for event in fixture("task-receipts.json").as_array().unwrap() {
            let text = |k: &str| event[k].as_str().unwrap_or_default().to_string();
            match text("type").as_str() {
                "claim" => {
                    fall_silent(c);
                    tokens.insert(
                        text("node_id"),
                        take(c, "render-1", &text("node_id"), false)?,
                    );
                }
                "cancel" => {
                    cancel_job(c, "render-1", "owner")?;
                }
                _ => {
                    let key = text("idempotency_key");
                    let receipt = hand_in(
                        c,
                        "render-1",
                        &tokens[&text("node_id")],
                        &key,
                        &text("artifact_digest"),
                    );
                    let mut answer = serde_json::to_value(&receipt)?;
                    answer["idempotency_key"] = key.into();
                    answers.push(answer);
                }
            }
        }
        assert_eq!(Value::Array(answers), expected);
        let made: Vec<_> = list_task_links(c, "render-1")?
            .into_iter()
            .filter(|l| l.direction == DIRECTION_PRODUCED)
            .collect();
        assert_eq!(made.len(), 1, "a resend attaches nothing");
        assert_eq!(
            get_task(c, "render-1")?.unwrap().status,
            STATUS_READY_FOR_REVIEW
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_render_cut_off_at_60_percent_resumes_or_restarts() {
    let db = db();
    db.with_conn(|c| {
        job(c, "render-1", &["r1/room.width"], true);
        record_fact(c, "r1/room.width", Some("as:r1-width-1"), "ekifo", "owner")?;
        let first = take(c, "render-1", "node-a", false)?;
        let saved = CheckpointIn {
            reference: "Exports/2027-01/render-1.part".into(),
            digest: DIGEST_A.into(),
            progress_percent: Some(60),
            bytes_moved: 1000,
        };
        let receipt = job_checkpoint(c, "render-1", Claimer::Token(&first), &saved)?;
        assert_eq!(receipt.status, "accepted");
        fall_silent(c);
        assert_eq!(queue(c), ["render-1"], "safe to repeat, so offered again");

        let resume = job_view(c, "render-1")?.unwrap().resume.unwrap();
        assert_eq!(resume.verdict, "resume");
        assert_eq!(resume.checkpoint.progress_percent, Some(60));

        record_fact(c, "r1/room.width", Some("as:r1-width-2"), "ekifo", "owner")?;
        let resume = job_view(c, "render-1")?.unwrap().resume.unwrap();
        assert_eq!(resume.verdict, "restart", "the width it drew has changed");

        let second = take(c, "render-1", "node-b", false)?;
        let late = job_checkpoint(c, "render-1", Claimer::Token(&first), &saved)?;
        assert_eq!(late.reason, Some("stale_fencing_token"));
        assert_eq!(
            hand_in(c, "render-1", &second, "k2", DIGEST_A).status,
            "accepted"
        );
        assert!(!job_view(c, "render-1")?.unwrap().out_of_date);
        record_fact(c, "r1/room.width", Some("as:r1-width-3"), "ekifo", "owner")?;
        assert!(job_view(c, "render-1")?.unwrap().out_of_date);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_result_made_from_facts_that_changed_is_refused() {
    let db = db();
    db.with_conn(|c| {
        job(c, "t", &["r1/room.width"], true);
        record_fact(c, "r1/room.width", Some("1"), "tape", "owner")?;
        let token = take(c, "t", "a", false)?;
        record_fact(c, "r1/room.width", Some("2"), "tape", "owner")?;
        assert_eq!(
            hand_in(c, "t", &token, "k", DIGEST_A).reason,
            Some("inputs_changed")
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_job_waits_for_its_facts_and_a_new_one_wakes_it() {
    let db = db();
    db.with_conn(|c| {
        job(c, "layout", &["r1/room.height"], true);
        assert!(queue(c).is_empty());
        let refused = take(c, "layout", "a", false).unwrap_err().to_string();
        assert!(
            refused.contains("r1/room.height has not been recorded"),
            "{refused}"
        );
        let woke = record_fact(c, "r1/room.height", Some("as:1"), "tape", "owner")?;
        assert_eq!(woke, ["LAB-001"]);
        assert_eq!(queue(c), ["layout"]);
        record_fact(c, "r1/room.height", None, "tape", "owner")?;
        assert!(queue(c).is_empty());
        let said: Vec<String> = list_comments(c, "layout")?
            .into_iter()
            .map(|c| c.body)
            .collect();
        assert_eq!(
            said,
            [
                "This work is waiting: r1/room.height has not been recorded.",
                "This work can start now.",
                "This work is waiting: r1/room.height was withdrawn.",
            ]
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_lost_step_that_is_not_safe_to_repeat_waits_for_the_owner() {
    let db = db();
    db.with_conn(|c| {
        job(c, "send", &[], false);
        let first = take(c, "send", "a", false)?;
        assert!(
            take(c, "send", "b", true).is_err(),
            "no taking it over either"
        );
        fall_silent(c);
        expire_stale_leases(c, TTL)?;
        assert!(queue(c).is_empty());
        let refused = take(c, "send", "b", false).unwrap_err().to_string();
        assert!(refused.contains("not safe to repeat"), "{refused}");

        reconcile_job(c, "send", Reconcile::Retry)?;
        fall_silent(c);
        assert_eq!(queue(c), ["send"]);
        take(c, "send", "b", false)?;
        assert_eq!(
            hand_in(c, "send", &first, "k1", DIGEST_A).reason,
            Some("stale_fencing_token")
        );
        assert!(
            reconcile_job(c, "send", Reconcile::Retry).is_err(),
            "nothing is lost now"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_step_handed_back_is_not_lost() {
    let db = db();
    db.with_conn(|c| {
        job(c, "send", &[], false);
        let token = take(c, "send", "a", false)?;
        release(c, &token, Some(STATUS_TO_DO), "not started", TTL)?;
        assert_eq!(queue(c), ["send"]);
        take(c, "send", "b", false)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_helper_session_is_fenced_like_any_other_claim() {
    let db = db();
    db.with_conn(|c| {
        job(c, "t", &[], true);
        let token = take(c, "t", "a", false)?;
        open_for_session(c, "t", "hs-1", "hs-1", "codex", "", "")?;
        assert_eq!(
            hand_in(c, "t", &token, "k", DIGEST_A).reason,
            Some("stale_fencing_token")
        );
        let result = ResultIn {
            key: "k2".into(),
            digest: DIGEST_A.into(),
            ..Default::default()
        };
        let receipt = job_result(c, "t", Claimer::Session("hs-1"), &result, TTL)?;
        assert_eq!(receipt.status, "accepted");
        assert!(job_result(c, "t", Claimer::Session("hs-2"), &result, TTL).is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn measuring_the_wall_shows_what_it_opens_and_hides_what_the_caller_cannot_see() {
    let dimensions = fixture("expected.json")["layouts"]["layout-b"]["blocked_by"].clone();
    assert_eq!(dimensions, serde_json::json!(["room.height"]));
    let db = db();
    db.with_conn(|c| {
        job(c, "layout-b", &["r1/room.height"], true);
        job(c, "fit-shelf", &["r1/room.height", "r1/door.width"], true);
        task(c, "materials", Some(30));
        task(c, "review", Some(15));
        task(c, "notes-only", None);
        add_dependency(c, "materials", "layout-b", "test")?;
        add_dependency(c, "review", "materials", "test")?;
        assert!(
            add_dependency(c, "layout-b", "review", "test").is_err(),
            "no cycles"
        );
        for id in ["layout-b", "notes-only"] {
            add_task_link(
                c,
                id,
                LINK_VAULT_NOTE,
                "Notebooks/lab/r1.md",
                "",
                None,
                "test",
            )?;
        }

        let all = unblocks(c, None, None)?;
        assert_eq!(all[0].fact, "r1/room.height");
        assert_eq!(all[0].blocked_outcomes, 4);
        assert_eq!(all[1].fact, "r1/door.width");

        let height = &unblocks(c, Some("r1/room.height"), None)?[0];
        assert_eq!(height.evidence, "never_recorded");
        let review = height
            .later
            .iter()
            .find(|l| l.task.title == "review")
            .unwrap();
        assert_eq!(review.path.len(), 3, "layout, materials, review");
        assert_eq!(height.possibly_related.len(), 1);
        assert_eq!(height.possibly_related[0].title, "notes-only");
        let shelf = height
            .direct
            .iter()
            .find(|d| d.task.title == "fit-shelf")
            .unwrap();
        assert_eq!(shelf.also_needs, ["r1/door.width"]);

        let only: std::collections::HashSet<String> = ["layout-b".to_string()].into();
        let seen = &unblocks(c, Some("r1/room.height"), Some(&only))?[0];
        assert_eq!(seen.blocked_outcomes, 1);
        assert!(seen.later.is_empty() && seen.possibly_related.is_empty());

        record_fact(c, "r1/room.height", Some("as:1"), "tape", "owner")?;
        let known = &unblocks(c, Some("r1/room.height"), None)?[0];
        assert_eq!((known.evidence, known.blocked_outcomes), ("known", 0));
        Ok(())
    })
    .unwrap();
}
