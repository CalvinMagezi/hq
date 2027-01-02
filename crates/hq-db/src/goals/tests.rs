use super::*;
use crate::Database;
use crate::tasks as t;
use serde_json::json;

const NOW: i64 = 1_800_000_000;
const TTL: i64 = 600;

fn spec() -> Spec {
    Spec::parse(&json!({
        "title": "A list of 20 guests",
        "why": "Better episodes for listeners",
        "done": [{"text": "20 guests pass", "check": "count", "target": 20}],
        "ends_in_days": 30,
    }))
    .unwrap()
}

struct World {
    db: Database,
    goal: Goal,
}

fn world() -> World {
    let db = Database::open_memory().unwrap();
    let goal = db
        .with_conn(|c| {
            t::create_initiative(c, "in-1", "personal", None, "Goal", "goal", "GOAL")?;
            let goal = insert(c, &spec(), State::Ready, None, NOW)?;
            set_initiative(c, &goal.id, "in-1", "Notebooks/Goals/x.md")?;
            transition(c, &goal.id, &[State::Ready], State::Active, None, NOW)?;
            require(c, &goal.id)
        })
        .unwrap();
    World { db, goal }
}

impl World {
    fn task(&self, id: &str, item: bool) -> String {
        self.db
            .with_conn(|c| {
                let new = t::NewTask {
                    title: id,
                    created_by: "hq",
                    ..Default::default()
                };
                as_planner(|| t::create_task(c, id, "in-1", &new))?;
                add_task(
                    c,
                    &self.goal.id,
                    id,
                    1,
                    "research",
                    item,
                    "moves line 1",
                    NOW,
                )?;
                Ok(())
            })
            .unwrap();
        id.to_string()
    }

    fn claim(&self, id: &str, actor: &str) -> Result<t::Claimed> {
        let who = t::LeaseIdentity {
            actor,
            external_session_ref: actor,
            ..Default::default()
        };
        self.db.with_conn(|c| t::claim(c, id, &who, TTL, false))
    }
}

#[test]
fn a_save_after_the_goal_is_met_or_changed_is_refused() {
    let w = world();
    let id = w.task("tk-a", true);
    let held = w.claim(&id, "outside-agent").unwrap();
    let save = |token: &str| w.db.with_conn(|c| t::heartbeat(c, token, TTL).map(|_| ()));
    save(&held.token).unwrap();

    // The owner edits the goal while the agent works.
    w.db.with_conn(|c| set_spec(c, &w.goal.id, &spec(), State::Active, NOW))
        .unwrap();
    let err = save(&held.token).unwrap_err().to_string();
    assert!(err.contains("goal changed, read it again"), "{err}");
    let held = w.claim(&id, "outside-agent").unwrap();
    save(&held.token).unwrap();

    // Waiting on the owner does not stop finished work from being saved.
    w.db.with_conn(|c| {
        transition(
            c,
            &w.goal.id,
            &[State::Active],
            State::WaitingOnOwner,
            None,
            NOW,
        )
    })
    .unwrap();
    save(&held.token).unwrap();

    let closed =
        w.db.with_conn(|c| {
            transition(
                c,
                &w.goal.id,
                &[State::WaitingOnOwner],
                State::Met,
                None,
                NOW,
            )
        })
        .unwrap();
    assert!(closed);
    let err =
        w.db.with_conn(|c| t::release(c, &held.token, Some("ready_for_review"), "done", TTL))
            .unwrap_err()
            .to_string();
    assert_eq!(err, "goal met, stop");
    // A second close finds nothing to close.
    let again =
        w.db.with_conn(|c| transition(c, &w.goal.id, &[State::Active], State::Met, None, NOW))
            .unwrap();
    assert!(!again);
}

#[test]
fn nothing_past_the_fifth_item_starts_until_first_three_is_answered() {
    let w = world();
    w.db.with_conn(|c| set_cap_items(c, &w.goal.id, true))
        .unwrap();
    let ids: Vec<String> = (1..=7).map(|n| w.task(&format!("tk-{n}"), true)).collect();
    for (n, id) in ids.iter().take(5).enumerate() {
        w.claim(id, &format!("agent-{n}")).unwrap();
    }
    let err = w.claim(&ids[5], "agent-x").unwrap_err().to_string();
    assert!(err.contains("fifth item"), "{err}");
    let q = t::NextTaskQuery {
        assignee: "agent-x",
        include_unassigned: true,
        initiative_id: None,
        tag: None,
        no_code_work: false,
        resume_after_secs: None,
    };
    assert!(w.db.with_conn(|c| t::next_task(c, &q)).unwrap().is_none());
    w.db.with_conn(|c| set_first_three(c, &w.goal.id, "answered"))
        .unwrap();
    assert!(w.db.with_conn(|c| t::next_task(c, &q)).unwrap().is_some());
    w.claim(&ids[5], "agent-x").unwrap();
}

#[test]
fn a_step_waits_for_the_one_before_it_to_pass() {
    let w = world();
    let first = w.task("tk-first", false);
    let second = w.task("tk-second", false);
    w.db.with_conn(|c| t::add_dependency(c, &second, &first, "hq"))
        .unwrap();
    let err = w.claim(&second, "agent").unwrap_err().to_string();
    assert!(err.contains("waits on"), "{err}");
    w.claim(&first, "agent").unwrap();
}

#[test]
fn a_paused_goal_offers_and_accepts_nothing() {
    let w = world();
    let id = w.task("tk-a", false);
    w.db.with_conn(|c| transition(c, &w.goal.id, &[State::Active], State::Paused, None, NOW))
        .unwrap();
    let err = w.claim(&id, "agent").unwrap_err().to_string();
    assert_eq!(err, "goal paused, stop");
}

#[test]
fn only_the_planner_files_tasks_in_a_goal() {
    let w = world();
    let err =
        w.db.with_conn(|c| {
            let new = t::NewTask {
                title: "a task from outside",
                created_by: "goal-planner",
                ..Default::default()
            };
            t::create_task(c, "tk-x", "in-1", &new)
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("goal_post"), "{err}");
}

#[test]
fn a_helper_that_moved_to_another_agent_is_still_the_goals_helper() {
    let w = world();
    let task = w.task("tk-1", false);
    w.db.with_conn(|c| {
        add_helper(c, &w.goal.id, &task, "hs-old", "work", NOW)?;
        count_start(c, &w.goal.id)?;
        move_helper(c, "hs-old", "hs-new", NOW + 60)?;
        move_helper(c, "hs-nobodys", "hs-other", NOW + 60)?;
        let open: Vec<String> = helpers(c, &w.goal.id)?
            .into_iter()
            .map(|h| h.session_id)
            .collect();
        assert_eq!(open, ["hs-new"]);
        assert_eq!(require(c, &w.goal.id)?.starts_used, 1, "a move is no start");
        Ok(())
    })
    .unwrap();
}
