use super::*;
use hq_core::ask::Answer;
use hq_core::briefs::Slot;
use hq_db::owner_asks;
use std::sync::Arc;

fn state() -> (tempfile::TempDir, Arc<WsState>) {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
    (dir, state)
}

fn idle_tasks(state: &WsState, n: usize) {
    state
        .db
        .with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-p", "personal", None, "Park", "park", "PARK")?;
            for i in 0..n {
                let id = format!("tk-p{i}");
                hq_db::tasks::create_task(
                    c,
                    &id,
                    "in-p",
                    &hq_db::tasks::NewTask {
                        title: "Old work",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                c.execute(
                    "UPDATE tasks SET status = 'in_progress', \
                     updated_at = datetime('now', '-30 days'), \
                     created_at = datetime('now', '-30 days') WHERE id = ?1",
                    [&id],
                )?;
            }
            Ok(())
        })
        .unwrap();
}

fn status(state: &WsState, id: &str) -> String {
    state
        .db
        .with_conn(|c| Ok(hq_db::tasks::get_task(c, id)?.unwrap().status))
        .unwrap()
}

fn pick(question: &str, option: &str) -> Answers {
    let mut a = Answers::new();
    a.insert(
        question.to_string(),
        Answer {
            options: vec![option.to_string()],
            other: None,
        },
    );
    a
}

fn raise(state: &WsState, slot: Slot, stale: usize, ids: &[String]) -> Ask {
    let now = Utc::now();
    hq_tools::briefs::asks::raise_for(&state.db, slot, "2026-12-19", stale, ids, now);
    let kind = if slot == Slot::Morning { PARK } else { NIGHT };
    let key = asks::key(
        kind,
        "2026-12-19",
        if slot == Slot::Morning { &[] } else { ids },
    );
    owner_asks::get_by_key(&state.db, &key).unwrap().unwrap()
}

#[tokio::test]
async fn the_park_ask_moves_idle_tasks_only_when_the_owner_says_park() {
    let (_d, st) = state();
    idle_tasks(&st, 4);
    let ask = raise(&st, Slot::Morning, 4, &[]);
    let said = after_answer(&st, &ask, &pick("park", "later")).await;
    assert!(said.is_none());
    assert_eq!(status(&st, "tk-p0"), "in_progress");
    let said = after_answer(&st, &ask, &pick("park", "park"))
        .await
        .unwrap();
    assert_eq!(said["parked"], 4);
    for i in 0..4 {
        assert_eq!(status(&st, &format!("tk-p{i}")), "to_do");
    }
}

#[tokio::test]
async fn the_night_ask_checks_the_tasks_again_and_hands_back_one_sentence_or_a_reason() {
    let (_d, st) = state();
    // No task is ready, so the owner is told so and nothing is offered to send.
    let ids = vec!["INB-1".to_string()];
    let ask = raise(&st, Slot::Evening, 0, &ids);
    let said = after_answer(&st, &ask, &pick("night", "go")).await.unwrap();
    assert!(said.get("send").is_none(), "{said}");
    assert!(said["refused"].as_str().is_some(), "{said}");
    // "Rest tonight" does nothing at all.
    assert!(
        after_answer(&st, &ask, &pick("night", "rest"))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn an_ask_that_is_not_the_briefs_is_left_alone() {
    let (_d, st) = state();
    let ask = Ask {
        id: "a".into(),
        scope: "web:t1".into(),
        dedup_key: "owner-approval:web:t1:ask_owner:a".into(),
        item_id: None,
        title: "x".into(),
        context: String::new(),
        urgency: "today".into(),
        risk: "R0".into(),
        task_id: None,
        initiative_id: None,
        confidence: None,
        questions_json: "[]".into(),
        default_after_json: None,
        answers_json: None,
        snoozed_until: None,
        created_at: 0,
        answered_at: None,
        expires_at: 0,
    };
    assert!(
        after_answer(&st, &ask, &pick("park", "park"))
            .await
            .is_none()
    );
}
