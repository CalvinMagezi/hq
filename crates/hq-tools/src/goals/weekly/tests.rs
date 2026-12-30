use hq_db::goals;
use hq_db::tasks as t;
use serde_json::json;

use super::super::tests::{guests, world};
use super::{WEEK, run};

const NOW: i64 = 2_000_000_000;

fn events(db: &hq_db::Database, id: &str, kind: &str) -> Vec<String> {
    db.with_conn(|c| goals::events(c, id, 100))
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kind)
        .map(|e| e.text)
        .collect()
}

/// A list with three tasks nobody has touched for a month.
fn quiet_list(db: &hq_db::Database, name: &str) {
    db.with_conn(|c| {
        t::create_space(c, "sp-1", "Home", "home")?;
        t::create_initiative(c, "in-1", "sp-1", None, name, "repairs", "HOME")?;
        for (i, title) in ["Paint the gate", "Fix the tap", "Sort the shed"]
            .into_iter()
            .enumerate()
        {
            let new = t::NewTask {
                title,
                ..Default::default()
            };
            t::create_task(c, &format!("tk-quiet-{i}"), "in-1", &new)?;
        }
        c.execute(
            "UPDATE tasks SET created_at = datetime('now', '-30 days'), \
             updated_at = datetime('now', '-30 days'), work_started_at = NULL",
            [],
        )?;
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn a_quiet_list_becomes_one_draft_idea_and_is_not_offered_twice() {
    let w = world();
    quiet_list(&w.db, "Repairs");
    run(&w.db, NOW).unwrap();
    run(&w.db, NOW + 60).unwrap();

    let all = w.db.with_conn(|c| goals::list(c, false)).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state.as_str(), "draft");
    let id = all[0].id.clone();
    let ideas = events(&w.db, &id, "proposed");
    assert_eq!(ideas.len(), 1);
    assert!(ideas[0].starts_with("Goal idea: Finish the open work in Repairs\n"));

    w.owner("goal_control", json!({"goal_id": id, "action": "drop"}))
        .await
        .unwrap();
    run(&w.db, NOW + 2 * WEEK).unwrap();
    let all = w.db.with_conn(|c| goals::list(c, false)).unwrap();
    assert_eq!(
        all.len(),
        1,
        "a list the owner turned down is not offered again"
    );
}

#[tokio::test]
async fn an_agents_draft_waits_its_turn_and_one_idea_a_week_is_the_most() {
    let w = world();
    let spec = hq_core::goal::Spec::draft("Ring the suppliers", "They owe quotes.", "");
    let draft =
        w.db.with_conn(|c| goals::insert(c, &spec, hq_core::goal::State::Draft, None, NOW))
            .unwrap();
    let second =
        w.db.with_conn(|c| goals::insert(c, &spec, hq_core::goal::State::Draft, None, NOW))
            .unwrap();
    run(&w.db, NOW).unwrap();
    run(&w.db, NOW + WEEK - 1).unwrap();
    assert_eq!(events(&w.db, &draft.id, "proposed").len(), 1);
    assert!(events(&w.db, &second.id, "proposed").is_empty());
    run(&w.db, NOW + WEEK).unwrap();
    assert_eq!(events(&w.db, &second.id, "proposed").len(), 1);
}

#[tokio::test]
async fn a_finished_task_is_spot_checked_once_a_week() {
    let w = world();
    let id = w.started(guests(20)).await;
    run(&w.db, NOW).unwrap();
    assert!(
        events(&w.db, &id, "spot_check").is_empty(),
        "nothing is finished yet"
    );

    let task = w.db.with_conn(|c| goals::tasks(c, &id)).unwrap()[0].clone();
    w.db.with_conn(|c| {
        let proof = json!({"items": [{"type": "link", "url": "https://example.com/ada"}]});
        goals::set_evidence(c, &task.task_id, &proof)?;
        goals::set_verified(c, &task.task_id, Some(NOW))
    })
    .unwrap();
    run(&w.db, NOW + 1).unwrap();
    run(&w.db, NOW + 2).unwrap();
    let checks = events(&w.db, &id, "spot_check");
    assert_eq!(checks.len(), 1);
    assert_eq!(
        hq_core::goal::spot_check_task(&checks[0]),
        Some(task.display_id.as_str())
    );
    assert!(checks[0].ends_with("Proof: https://example.com/ada"));
    run(&w.db, NOW + 1 + WEEK).unwrap();
    assert_eq!(events(&w.db, &id, "spot_check").len(), 2);
}

#[tokio::test]
async fn an_idea_is_set_up_from_chat_by_its_id() {
    let w = world();
    quiet_list(&w.db, "Repairs");
    run(&w.db, NOW).unwrap();
    let id = w.db.with_conn(|c| goals::list(c, false)).unwrap()[0]
        .id
        .clone();
    let out = w
        .owner("goal_propose", json!({"stage": "interview", "goal_id": id}))
        .await
        .unwrap();
    assert_eq!(out["state"], "clarifying");
    assert_eq!(out["goal_id"], id.as_str());
    assert_eq!(w.db.with_conn(|c| goals::list(c, false)).unwrap().len(), 1);
}
