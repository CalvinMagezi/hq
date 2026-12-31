use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use hq_db::Database;
use hq_db::goals;
use hq_db::tasks as t;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

use super::answers::{Cx, act};
use super::checks::Probe;
use super::*;

/// A computer and a web that answer what a test tells them to.
#[derive(Default)]
pub(super) struct Fake {
    pub away: Mutex<bool>,
    pub dead_links: Mutex<Vec<String>>,
    pub exit: Mutex<i32>,
    pub hash: Mutex<String>,
}

#[async_trait]
impl Probe for Fake {
    async fn link(&self, url: &str) -> Result<(), String> {
        if self.dead_links.lock().unwrap().iter().any(|d| d == url) {
            Err(format!("{url} answered 404"))
        } else {
            Ok(())
        }
    }
    async fn run(
        &self,
        _host: Option<&str>,
        _cwd: &str,
        argv: &[String],
    ) -> Result<(i32, String), String> {
        if *self.away.lock().unwrap() {
            return Err("the computer did not answer".into());
        }
        if argv[0] == "sha256sum" {
            return Ok((0, format!("{}  file", self.hash.lock().unwrap())));
        }
        Ok((*self.exit.lock().unwrap(), String::new()))
    }
}

pub(super) struct World {
    pub db: Arc<Database>,
    pub vault: tempfile::TempDir,
    pub probe: Fake,
}

pub(super) fn world() -> World {
    World {
        db: Arc::new(Database::open_memory().unwrap()),
        vault: tempfile::tempdir().unwrap(),
        probe: Fake::default(),
    }
}

impl World {
    pub fn cx(&self) -> Cx<'_> {
        Cx {
            db: &self.db,
            vault: self.vault.path(),
            probe: &self.probe,
        }
    }

    pub fn tool(&self, name: &str) -> Box<dyn HqTool> {
        create_goal_tools(self.db.clone(), self.vault.path().to_path_buf())
            .into_iter()
            .find(|t| t.name() == name)
            .unwrap()
    }

    pub async fn owner(&self, name: &str, mut args: Value) -> anyhow::Result<Value> {
        args[crate::provenance::NATIVE_SESSION_ARG] = json!("session-1");
        args[crate::harness_session::job_card::SCOPE_ARG] = json!("web:main");
        self.tool(name).execute(args).await
    }

    pub fn goal(&self, id: &str) -> goals::Goal {
        self.db.with_conn(|c| goals::require(c, id)).unwrap()
    }

    pub async fn tap(&self, goal: &goals::Goal, kind: &str, picked: &str) -> anyhow::Result<Value> {
        let now = chrono::Utc::now().timestamp();
        act(
            &self.cx(),
            kind,
            &goal.id,
            goal.version,
            "",
            picked,
            "",
            now,
        )
        .await
    }

    /// Proposes `args` and taps Start.
    pub async fn started(&self, args: Value) -> String {
        let out = self.owner("goal_propose", args).await.unwrap();
        let id = out["goal_id"].as_str().unwrap().to_string();
        let out = self.tap(&self.goal(&id), "card", "start").await.unwrap();
        assert!(
            out["done"].as_str().unwrap().starts_with("Started"),
            "{out}"
        );
        id
    }
}

pub(super) fn guests(target: i64) -> Value {
    json!({
        "title": "A list of guests worth inviting onto the show",
        "why": "The show gets better guests and the host saves a week of searching",
        "area": "experiment",
        "done": [{"text": "the guests pass every check", "check": "count", "target": target}],
        "first_steps": [
            {"title": "Find guests in farming", "line": 1, "skill": "research"},
            {"title": "Draft the invitation", "line": 1, "skill": "writing", "waits_on": [1]}
        ],
        "ends_in_days": 30,
    })
}

#[tokio::test]
async fn a_dictated_goal_reaches_a_card_and_one_tap_starts_it() {
    let w = world();
    let draft = w
        .owner(
            "goal_propose",
            json!({"stage": "interview", "title": "Find guests for the show"}),
        )
        .await
        .unwrap();
    let id = draft["goal_id"].as_str().unwrap().to_string();
    let mut args = guests(20);
    args["goal_id"] = json!(id);
    w.owner("goal_propose", args).await.unwrap();
    let goal = w.goal(&id);
    assert_eq!(goal.state.as_str(), "ready");
    let now = chrono::Utc::now().timestamp();
    assert!(has_open_card(&w.db, &id, "card", now).unwrap());
    assert!(w.db.with_conn(|c| goals::tasks(c, &id)).unwrap().is_empty());

    w.tap(&goal, "card", "start").await.unwrap();
    let goal = w.goal(&id);
    assert_eq!(goal.state.as_str(), "active");
    let tasks = w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    assert_eq!(tasks.len(), 2);
    let charter = hq_db::charters::active_for_scope(&w.db, &charter_scope(&id), now)
        .unwrap()
        .expect("a charter for the goal");
    assert!(charter.tasks.contains(goal.initiative_id.as_ref().unwrap()));
    let note = std::fs::read_to_string(w.vault.path().join(goal.note_path.unwrap())).unwrap();
    assert!(note.contains("Done when"), "{note}");

    // The second step waits for the first.
    let err =
        w.db.with_conn(|c| {
            let who = t::LeaseIdentity {
                actor: "outside-agent",
                ..Default::default()
            };
            t::claim(c, &tasks[1].display_id, &who, 600, false)
        })
        .unwrap_err()
        .to_string();
    assert!(err.contains("waits on"), "{err}");
}

#[tokio::test]
async fn nobody_but_the_owners_chat_puts_a_card_up() {
    let w = world();
    let mut args = guests(5);
    args["actor"] = json!("some-agent");
    let out = w.tool("goal_propose").execute(args).await.unwrap();
    assert_eq!(out["state"], "draft");
    let now = chrono::Utc::now().timestamp();
    let id = out["goal_id"].as_str().unwrap();
    assert!(!has_open_card(&w.db, id, "card", now).unwrap());
}

#[tokio::test]
async fn a_second_goal_about_the_same_thing_is_pushed_back() {
    let w = world();
    w.started(guests(5)).await;
    let err = w
        .owner("goal_propose", guests(7))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("overlaps goal-1"), "{err}");
}

#[tokio::test]
async fn a_widening_tap_on_an_old_card_does_nothing() {
    let w = world();
    let out = w.owner("goal_propose", guests(5)).await.unwrap();
    let old = w.goal(out["goal_id"].as_str().unwrap());
    let mut args = guests(6);
    args["goal_id"] = json!(old.id);
    w.owner("goal_propose", args).await.unwrap();
    let err = w.tap(&old, "card", "start").await.unwrap_err().to_string();
    assert!(err.contains("changed since"), "{err}");
    assert_eq!(w.goal(&old.id).state.as_str(), "ready");
}

#[tokio::test]
async fn steering_refuses_stale_work_and_drop_ends_the_charter() {
    let w = world();
    let id = w.started(guests(5)).await;
    let task = w.db.with_conn(|c| goals::tasks(c, &id)).unwrap()[0].clone();
    let held =
        w.db.with_conn(|c| {
            let who = t::LeaseIdentity {
                actor: "outside-agent",
                ..Default::default()
            };
            t::claim(c, &task.display_id, &who, 600, false)
        })
        .unwrap();
    w.owner(
        "goal_control",
        json!({"goal_id": id, "action": "steer", "text": "less tech, more farmers"}),
    )
    .await
    .unwrap();
    let post = json!({"kind": "handoff", "task": task.display_id, "body": "Found six farmers."});
    let err = w
        .tool("goal_post")
        .execute(post)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("goal changed, read it again"), "{err}");
    let err =
        w.db.with_conn(|c| t::heartbeat(c, &held.token, 600))
            .unwrap_err()
            .to_string();
    assert!(err.contains("goal changed"), "{err}");

    w.owner("goal_control", json!({"goal_id": id, "action": "drop"}))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let charter = hq_db::charters::active_for_scope(&w.db, &charter_scope(&id), now).unwrap();
    assert!(charter.is_none());
}

#[tokio::test]
async fn the_interview_stops_at_two_cards_or_six_questions() {
    let w = world();
    w.owner(
        "goal_propose",
        json!({"stage": "interview", "title": "Find guests"}),
    )
    .await
    .unwrap();
    let refusal = |asked| {
        w.db.with_conn(|c| goals::interview_refusal(c, "web:main", asked))
            .unwrap()
    };
    assert!(refusal(3).is_none());
    assert!(refusal(7).is_some());
}

#[tokio::test]
async fn a_question_is_answered_once_and_a_repeated_source_is_not_added() {
    let w = world();
    let id = w.started(guests(20)).await;
    let post = |body: serde_json::Value| w.owner("goal_post", body);
    let asked =
        post(json!({"goal_id": id, "kind": "question", "line": 1, "body": "Which region first?"}))
            .await
            .unwrap();
    let q = asked["posted"].as_i64().unwrap();
    post(json!({"goal_id": id, "kind": "handoff", "line": 1, "body": "The north first.", "answers": q}))
        .await
        .unwrap();
    let again = post(
        json!({"goal_id": id, "kind": "handoff", "line": 1, "body": "No, the west.", "answers": q}),
    )
    .await
    .unwrap_err();
    assert!(again.to_string().contains("was answered"), "{again}");
    let two = post(json!({"goal_id": id, "kind": "question", "line": 1, "body": "Who? And when?"}))
        .await
        .unwrap_err();
    assert!(two.to_string().contains("one question"), "{two}");

    let finding = |body: &str| {
        json!({"goal_id": id, "kind": "finding", "line": 1, "body": body,
               "source": "https://example.com/list/", "evidence": [{"type": "count", "n": 4}]})
    };
    let first = post(finding("Four names on the page")).await.unwrap();
    let second = post(finding("I found four names there")).await.unwrap();
    assert_eq!(first["posted"], second["posted"]);
    assert_eq!(second["already_there"], true);
}

/// A computer where the helper's worktree is gone and its branch holds one file.
struct Cleaned;

#[async_trait]
impl Probe for Cleaned {
    async fn link(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    async fn run(
        &self,
        _host: Option<&str>,
        _cwd: &str,
        argv: &[String],
    ) -> Result<(i32, String), String> {
        let held = argv[0] == "git" && argv.last().unwrap() == "hq/x-001:src/a.rs";
        Ok((if held { 0 } else { 1 }, String::new()))
    }
}

#[tokio::test]
async fn a_file_named_in_a_helpers_worktree_counts_from_its_branch() {
    use super::checks::{Untested, Worktree, evidence};
    use hq_core::goal::Evidence;

    let vault = tempfile::tempdir().unwrap();
    let spec: hq_core::goal::Spec = serde_json::from_value(json!({
        "title": "Shop", "why": "Sales", "area": "personal", "done": [],
        "in_scope": {"folders": ["/work/shop"]},
        "ends_in_days": 7, "review_every_days": 1, "helpers_at_once": 1,
        "owner_reserve_percent": 20.0,
    }))
    .unwrap();
    let made = [Worktree {
        path: "/hq/worktrees/shop/s1".into(),
        branch: "hq/x-001".into(),
    }];
    let file = |path: &str| Evidence::File {
        host: None,
        path: path.into(),
    };
    let check = async |ev: Evidence| evidence(&Cleaned, vault.path(), &spec, &made, &ev).await;

    assert_eq!(
        check(file("/hq/worktrees/shop/s1/src/a.rs")).await,
        Ok(true)
    );
    let Err(Untested::False(why)) = check(file("/hq/worktrees/shop/s1/src/b.rs")).await else {
        panic!("a file the branch does not hold passed");
    };
    assert!(why.contains("commit it first"), "{why}");
    // Another helper's worktree and a way out of this one stay outside.
    for path in [
        "/hq/worktrees/shop/s2/src/a.rs",
        "/hq/worktrees/shop/s1/../s2/src/a.rs",
    ] {
        let Err(Untested::False(why)) = check(file(path)).await else {
            panic!("{path} passed");
        };
        assert!(why.contains("outside the goal's folders"), "{why}");
    }
}
