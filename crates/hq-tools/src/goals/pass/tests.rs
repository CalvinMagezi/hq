use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_db::goals;
use hq_db::tasks as t;
use serde_json::{Value, json};

use super::super::crew::{CheckJob, Crew, Job, NotStarted, Planner, Reviewed};
use super::super::has_open_card;
use super::super::reach::Brought;
use super::super::tests::{World, guests, world};
use super::{Env, run};

/// Helpers that claim their step as HQ would, and a reviewer that passes a result only when its
/// link belongs to it.
struct Hands {
    db: std::sync::Arc<hq_db::Database>,
    jobs: Mutex<Vec<Job>>,
    leases: Mutex<Vec<String>>,
    stopped: Mutex<Vec<String>>,
    reviews: AtomicUsize,
    reviewer_off: Mutex<bool>,
    /// Every start fails.
    broken: Mutex<bool>,
    /// No lane has room for another helper.
    full: Mutex<bool>,
    /// Computers that start nothing.
    away: Mutex<Vec<String>>,
    /// Since when the helpers have waited at a prompt.
    waiting: Mutex<Option<i64>>,
    /// What the waiting helpers ask.
    asking: Mutex<Option<String>>,
    /// Since when the helpers' screens have not changed.
    quiet: Mutex<Option<i64>>,
    /// The limit or sign-in failure the helpers' screens end in.
    failed: Mutex<Option<&'static str>>,
    /// The helpers changed nothing.
    clean: Mutex<bool>,
    /// The computers that could take a moved step.
    ready: Mutex<Vec<String>>,
    /// Which folders are on which computer. `None`: every folder is everywhere.
    have: Mutex<Option<Vec<(String, String)>>>,
    /// A project cannot be cloned, and why.
    no_clone: Mutex<Option<&'static str>>,
    /// Every time a project was asked to be made ready.
    asked_for: Mutex<Vec<(String, String)>>,
}

impl Hands {
    fn new(w: &World) -> Self {
        Self {
            db: w.db.clone(),
            jobs: Mutex::default(),
            leases: Mutex::default(),
            stopped: Mutex::default(),
            reviews: AtomicUsize::new(0),
            reviewer_off: Mutex::new(false),
            broken: Mutex::default(),
            full: Mutex::default(),
            away: Mutex::default(),
            waiting: Mutex::default(),
            asking: Mutex::default(),
            quiet: Mutex::default(),
            failed: Mutex::default(),
            clean: Mutex::default(),
            ready: Mutex::default(),
            have: Mutex::default(),
            no_clone: Mutex::default(),
            asked_for: Mutex::default(),
        }
    }
}

#[async_trait]
impl Crew for Hands {
    async fn start(&self, job: &Job) -> Result<String, NotStarted> {
        if *self.broken.lock().unwrap() {
            return Err(NotStarted::Failed("the helper program is not there".into()));
        }
        if *self.full.lock().unwrap() {
            return Err(NotStarted::Wait("no lane has room".into()));
        }
        if let Some(h) = &job.host
            && self.away.lock().unwrap().contains(h)
        {
            // What a research start on an unreachable computer says.
            return Err(NotStarted::Wait(format!("no agent can take this on {h}")));
        }
        if let (Some(h), Some(cwd), Some(have)) =
            (&job.host, &job.cwd, self.have.lock().unwrap().as_ref())
            && !have.contains(&(h.clone(), cwd.clone()))
        {
            return Err(NotStarted::Failed(format!("{cwd} does not exist")));
        }
        let session = format!("helper-{}", self.jobs.lock().unwrap().len() + 1);
        let who = t::LeaseIdentity {
            actor: &session,
            harness: "codex",
            external_session_ref: &session,
            host: "",
            cwd: "",
            branch: "",
        };
        let claimed = self
            .db
            .with_conn(|c| t::claim(c, &job.task_id, &who, 1800, false))
            .map_err(|e| NotStarted::Failed(e.to_string()))?;
        self.leases.lock().unwrap().push(claimed.token);
        self.jobs.lock().unwrap().push(job.clone());
        Ok(session)
    }

    async fn stop(&self, session: &str) {
        self.stopped.lock().unwrap().push(session.into());
        // Stopping a real helper ends its hold on the step.
        let n: Option<usize> = session.strip_prefix("helper-").and_then(|n| n.parse().ok());
        let lease = n.and_then(|n| self.leases.lock().unwrap().get(n - 1).cloned());
        if let Some(lease) = lease {
            let _ = self
                .db
                .with_conn(|c| t::release(c, &lease, None, "stopped", 1800));
        }
    }

    async fn alive(&self, session: &str) -> bool {
        !self.stopped.lock().unwrap().iter().any(|s| s == session)
    }

    async fn waiting_since(&self, _session: &str) -> Option<i64> {
        *self.waiting.lock().unwrap()
    }

    async fn quiet_since(&self, _session: &str) -> Option<i64> {
        *self.quiet.lock().unwrap()
    }

    async fn lane_failure(&self, _session: &str) -> Option<&'static str> {
        *self.failed.lock().unwrap()
    }

    async fn untouched(&self, _session: &str) -> bool {
        *self.clean.lock().unwrap()
    }

    async fn asking(&self, _session: &str) -> Option<String> {
        self.asking.lock().unwrap().clone()
    }

    async fn computers(&self, _skill: &str, _repo: Option<&str>) -> Vec<String> {
        self.ready.lock().unwrap().clone()
    }

    async fn bring(&self, host: &str, folder: &str, _repo: &str) -> Result<Brought, String> {
        self.asked_for
            .lock()
            .unwrap()
            .push((host.into(), folder.into()));
        if let Some(why) = *self.no_clone.lock().unwrap() {
            return Err(why.into());
        }
        // Each computer has its own home.
        let name = folder.rsplit('/').next().unwrap_or_default();
        let there = (host.to_string(), format!("/work/{host}/{name}"));
        let mut have = self.have.lock().unwrap();
        let have = have.get_or_insert_default();
        let cloned = !have.contains(&there);
        if cloned {
            have.push(there.clone());
        }
        Ok(Brought {
            folder: there.1,
            cloned,
        })
    }

    async fn review(&self, check: &CheckJob) -> Reviewed {
        self.reviews.fetch_add(1, Ordering::SeqCst);
        if *self.reviewer_off.lock().unwrap() {
            return Reviewed::Unavailable("no lane has room".into());
        }
        let name = check.title.split_whitespace().last().unwrap_or_default();
        let fits = !check.title.starts_with("Guest")
            || check
                .evidence
                .iter()
                .any(|e| e.words().ends_with(&format!("/{name}")));
        if fits {
            Reviewed::Pass { by: "other".into() }
        } else {
            Reviewed::Fail {
                by: "other".into(),
                why: "the link is about someone else".into(),
            }
        }
    }
}

#[derive(Default)]
struct Mind {
    replies: Mutex<Vec<String>>,
    calls: AtomicUsize,
    /// What it was shown, each time.
    shown: Mutex<Vec<String>>,
}

#[async_trait]
impl Planner for Mind {
    async fn ask(&self, _rules: &str, input: &str) -> Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.shown.lock().unwrap().push(input.to_string());
        let mut replies = self.replies.lock().unwrap();
        Ok(if replies.is_empty() {
            json!({"steps": []}).to_string()
        } else {
            replies.remove(0)
        })
    }
}

struct Loop {
    w: World,
    hands: Hands,
    mind: Mind,
    config: HqConfig,
}

impl Loop {
    fn new() -> Self {
        let w = world();
        let hands = Hands::new(&w);
        Self {
            w,
            hands,
            mind: Mind::default(),
            config: HqConfig::default(),
        }
    }

    async fn pass_at(&self, later: i64) {
        let env = Env {
            db: &self.w.db,
            vault: self.w.vault.path(),
            config: &self.config,
            probe: &self.w.probe,
            planner: Some(&self.mind),
            crew: &self.hands,
            now: chrono::Utc::now().timestamp() + later,
        };
        run(&env).await.unwrap();
    }

    async fn pass(&self) {
        self.pass_at(0).await;
    }

    async fn find(&self, goal: &str, key: &str) -> Result<Value> {
        let url = format!("https://example.com/guest/{key}");
        self.w
            .owner(
                "goal_post",
                json!({
                    "goal_id": goal, "kind": "finding", "line": 1,
                    "body": format!("{key} farms and speaks well"),
                    "source": url, "evidence": [{"type": "link", "url": url}],
                    "item": {"key": key, "title": format!("Guest {key}")},
                }),
            )
            .await
    }

    /// The newest helper says it cannot go on.
    fn block(&self, reason: &str) {
        let lease = self.hands.leases.lock().unwrap().last().unwrap().clone();
        self.w
            .db
            .with_conn(|c| t::release(c, &lease, Some(t::STATUS_BLOCKED), reason, 1800))
            .unwrap();
    }

    fn status(&self, goal: &str, title: &str) -> String {
        let tasks = self.w.db.with_conn(|c| goals::tasks(c, goal)).unwrap();
        tasks
            .iter()
            .find(|t| t.title == title)
            .unwrap()
            .status
            .clone()
    }

    fn state(&self, goal: &str) -> String {
        self.w.goal(goal).state.as_str().to_string()
    }

    fn passed(&self, goal: &str) -> usize {
        let tasks = self.w.db.with_conn(|c| goals::tasks(c, goal)).unwrap();
        tasks
            .iter()
            .filter(|t| t.item && t.verified_at.is_some())
            .count()
    }

    fn open_card(&self, goal: &str, kind: &str) -> bool {
        has_open_card(&self.w.db, goal, kind, chrono::Utc::now().timestamp()).unwrap()
    }
}

#[tokio::test]
async fn work_is_handed_out_and_an_unchanged_goal_costs_no_model_call() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    assert_eq!(
        l.hands.jobs.lock().unwrap().len(),
        1,
        "the second step waits"
    );
    l.pass().await;
    l.pass().await;
    let before = l.mind.calls.load(Ordering::SeqCst);
    l.pass().await;
    l.pass().await;
    assert_eq!(l.mind.calls.load(Ordering::SeqCst), before);
    assert_eq!(l.state(&id), "active");
}

#[tokio::test]
async fn the_last_line_closes_the_goal_once_and_stops_every_helper() {
    let l = Loop::new();
    let id = l.w.started(guests(2)).await;
    l.pass().await;
    l.find(&id, "ada").await.unwrap();
    l.find(&id, "ben").await.unwrap();
    l.find(&id, "cyd").await.unwrap();
    l.pass().await;
    assert_eq!(l.state(&id), "met");
    let events = l.w.db.with_conn(|c| goals::events(c, &id, 100)).unwrap();
    assert!(
        events.iter().any(|e| e.kind == "spare"),
        "the third is kept aside"
    );
    assert_eq!(l.passed(&id), 2);
    assert_eq!(l.hands.stopped.lock().unwrap().len(), 1);
    assert!(l.open_card(&id, "met"));
    let refused = l.find(&id, "dee").await.unwrap_err().to_string();
    assert_eq!(refused, "goal met, stop");
    let jobs = l.hands.jobs.lock().unwrap().len();
    l.pass().await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), jobs);
}

#[tokio::test]
async fn nothing_is_done_without_a_reviewer_and_a_dead_link_needs_none() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    *l.hands.reviewer_off.lock().unwrap() = true;
    l.find(&id, "ada").await.unwrap();
    l.pass().await;
    assert_eq!(l.passed(&id), 0);
    *l.hands.reviewer_off.lock().unwrap() = false;

    l.w.probe
        .dead_links
        .lock()
        .unwrap()
        .push("https://example.com/guest/ben".into());
    l.find(&id, "ben").await.unwrap();
    let reviews = l.hands.reviews.load(Ordering::SeqCst);
    l.pass().await;
    assert_eq!(l.hands.reviews.load(Ordering::SeqCst), reviews);
    let tasks = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let ben = tasks.iter().find(|t| t.title == "Guest ben").unwrap();
    assert_eq!((ben.verified_at, ben.send_backs), (None, 1));
}

#[tokio::test]
async fn three_results_are_shown_and_no_sixth_item_starts_unanswered() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    for key in ["ada", "ben", "cyd", "dee", "eve"] {
        l.find(&id, key).await.unwrap();
    }
    l.pass().await;
    assert!(l.open_card(&id, "three"));
    l.find(&id, "fay").await.unwrap();
    l.pass().await;
    assert_eq!(l.passed(&id), 5);

    l.w.tap(&l.w.goal(&id), "three", "more").await.unwrap();
    l.pass().await;
    let events = l.w.db.with_conn(|c| goals::events(c, &id, 100)).unwrap();
    let planted = events.iter().find(|e| e.kind == "planted").unwrap();
    assert!(planted.text.contains("caught"), "{}", planted.text);
    assert_eq!(l.state(&id), "active");
}

#[tokio::test]
async fn dropping_a_goal_stops_its_helpers() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    l.w.owner("goal_control", json!({"goal_id": id, "action": "drop"}))
        .await
        .unwrap();
    l.pass().await;
    assert_eq!(l.hands.stopped.lock().unwrap().as_slice(), ["helper-1"]);
    assert_eq!(l.state(&id), "dropped");
}

#[tokio::test]
async fn a_step_outside_the_scope_asks_and_does_not_run() {
    let l = Loop::new();
    l.mind.replies.lock().unwrap().push(
        json!({"steps": [{"title": "Edit the site", "line": 1, "skill": "code", "repo": "owner/site"}]})
            .to_string(),
    );
    let mut args = guests(20);
    args["first_steps"] = json!([]);
    let id = l.w.started(args).await;
    l.pass().await;
    assert!(l.open_card(&id, "widen"));
    assert!(l.hands.jobs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_goal_says_who_is_on_it_and_when_nobody_is() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    let now = async || {
        let goal = l.w.owner("goal_get", json!({"goal_id": id})).await.unwrap();
        goal["now"].clone()
    };
    let before = now().await;
    assert_eq!(before["kind"], "idle");
    assert!(before["next"].is_string());

    l.pass().await;
    let working = now().await;
    assert_eq!(working["kind"], "working");
    assert!(working["working"][0]["step"].is_string());

    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, 1000))
        .unwrap();
    l.hands.stop("helper-1").await;
    l.w.db
        .with_conn(|c| goals::end_helper(c, "helper-1", chrono::Utc::now().timestamp()))
        .unwrap();
    assert_eq!(now().await["kind"], "out_of_starts");
}

#[tokio::test]
async fn a_code_step_asks_for_a_computer_that_can_build_it() {
    let l = Loop::new();
    let mut args = guests(20);
    args["first_steps"] = json!([{
        "title": "Add the parser", "line": 1, "skill": "code",
        "acceptance": ["cargo test passes"]
    }]);
    l.w.started(args).await;
    l.pass().await;
    assert_eq!(l.hands.jobs.lock().unwrap()[0].needs, ["cargo"]);
}

#[tokio::test]
async fn rounds_that_move_nothing_stop_new_steps_and_ask_once() {
    let l = Loop::new();
    let mut args = guests(20);
    args["first_steps"] = json!([{"title": "Look around", "line": 1, "skill": "research"}]);
    let id = l.w.started(args).await;
    *l.hands.full.lock().unwrap() = true;
    for n in 0..6 {
        l.w.db
            .with_conn(|c| goals::set_plan_due(c, &id, true))
            .unwrap();
        l.pass_at(n).await;
    }
    assert_eq!(l.mind.calls.load(Ordering::SeqCst), 3);
    assert_eq!(l.w.goal(&id).hold_new.as_deref(), Some("no progress"));
    assert!(l.open_card(&id, "blocked"));
}

#[tokio::test]
async fn a_changed_check_file_fails_the_line_and_says_why() {
    let l = Loop::new();
    *l.w.probe.hash.lock().unwrap() = "aaa".into();
    let id =
        l.w.started(json!({
            "title": "Every open pull request has a verdict",
            "why": "Nothing merges unread",
            "area": "experiment",
            "done": [{"text": "the check script passes", "check": "command",
                      "cwd": "/work/site", "argv": ["./check.sh"], "frozen": ["check.sh"]}],
            "in_scope": {"folders": ["/work/site"]},
            "ends_in_days": 30,
        }))
        .await;
    *l.w.probe.hash.lock().unwrap() = "bbb".into();
    l.pass().await;
    let lines = l.w.db.with_conn(|c| goals::lines(c, &id)).unwrap();
    assert!(!lines[0].passed);
    assert!(lines[0].detail.contains("changed since the goal started"));
    // With nothing to hand out it asks, and is never taken for met.
    assert_eq!(l.state(&id), "waiting_on_owner");
}

#[tokio::test]
async fn a_computer_that_is_away_leaves_a_done_part_done() {
    let l = Loop::new();
    *l.w.probe.hash.lock().unwrap() = "aaa".into();
    let id =
        l.w.started(json!({
            "title": "The check script stays green",
            "why": "A broken build is found the same day",
            "area": "experiment",
            "done": [
                {"text": "the check script passes", "check": "command",
                 "cwd": "/work/site", "argv": ["./check.sh"], "frozen": ["check.sh"]},
                {"text": "the guests pass every check", "check": "count", "target": 3},
            ],
            "in_scope": {"folders": ["/work/site"]},
            "ends_in_days": 30,
        }))
        .await;
    let first = async || l.w.db.with_conn(|c| goals::lines(c, &id)).unwrap()[0].clone();
    l.pass().await;
    assert!(first().await.passed);

    *l.w.probe.away.lock().unwrap() = true;
    // Two looks that cannot run, each far enough on to be due again.
    l.pass_at(7 * 3600).await;
    l.pass_at(14 * 3600).await;
    let line = first().await;
    assert!(line.passed && line.value == 1 && line.paused, "{line:?}");
    let history = l.w.db.with_conn(|c| goals::events(c, &id, 100)).unwrap();
    assert!(history.iter().all(|e| e.kind != "line_false"));

    *l.w.probe.away.lock().unwrap() = false;
    *l.w.probe.exit.lock().unwrap() = 1;
    l.pass_at(48 * 3600).await;
    assert!(!first().await.passed, "a check that ran and said no counts");
}

#[tokio::test]
async fn an_ended_charter_is_renewed_with_the_same_scope_and_a_pause_holds() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    let scope = hq_db::goals::charter_scope(&id);
    let now = chrono::Utc::now().timestamp();
    let first = hq_db::charters::active_for_scope(&l.w.db, &scope, now)
        .unwrap()
        .unwrap();
    hq_db::charters::end_scope(&l.w.db, &scope, hq_core::charter::EndWhy::Stopped, now).unwrap();
    l.pass().await;
    let next = hq_db::charters::active_for_scope(&l.w.db, &scope, now + 1)
        .unwrap()
        .unwrap();
    assert_ne!(first.id, next.id);

    assert_eq!(
        super::super::answers::pause_all(&l.w.db, "Stop everything").unwrap(),
        1
    );
    l.pass().await;
    assert_eq!(l.state(&id), "paused");
    assert_eq!(l.hands.stopped.lock().unwrap().len(), 1);
    assert!(
        hq_db::charters::active_for_scope(&l.w.db, &scope, now + 2)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_stuck_step_gets_another_helper_and_only_then_the_owner() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    let step = "Find guests in farming";
    l.pass().await;
    let task = l.hands.jobs.lock().unwrap()[0].task_id.clone();
    let seen =
        l.w.db
            .with_conn(|c| goals::claim_context(c, &task))
            .unwrap();
    assert_eq!(seen.unwrap()["goal_id"], json!(id), "read with the claim");
    l.block("the directory asks for a sign-in");
    l.pass().await;
    assert!(!l.open_card(&id, "blocked"), "another way comes first");
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2, "another helper");

    l.block("the second source is gone");
    l.pass().await;
    assert!(l.open_card(&id, "blocked"));
    assert_eq!(l.status(&id, step), "blocked");
    l.pass().await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2, "asked once");

    l.w.tap(&l.w.goal(&id), "blocked", "retry").await.unwrap();
    assert_eq!(l.status(&id, step), "to_do");
    l.pass().await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_step_passed_records_who_did_it() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    l.find(&id, "ada").await.unwrap();
    l.pass().await;
    let tasks = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let ada = tasks.iter().find(|t| t.title == "Guest ada").unwrap();
    assert_eq!(ada.evidence["checked_by"], "other");
}

#[tokio::test]
async fn rounds_planned_while_a_helper_works_do_not_hold_the_goal() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    for n in 0..8 {
        l.w.db
            .with_conn(|c| goals::set_plan_due(c, &id, true))
            .unwrap();
        l.pass_at(n).await;
    }
    assert_eq!(l.w.goal(&id).hold_new, None);
}

#[tokio::test]
async fn a_held_goal_whose_card_was_cleared_asks_again() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.w.db
        .with_conn(|c| goals::set_hold_new(c, &id, Some("no progress")))
        .unwrap();
    assert!(!l.open_card(&id, "blocked"));
    l.pass().await;
    assert!(l.open_card(&id, "blocked"));
    assert!(l.hands.jobs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_helper_gone_without_a_word_gives_its_step_to_another() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let lease = l.hands.leases.lock().unwrap()[0].clone();
    l.w.db
        .with_conn(|c| t::release(c, &lease, None, "cut off", 1800))
        .unwrap();
    l.hands.stopped.lock().unwrap().push("helper-1".into());
    l.pass_at(1).await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    assert_eq!(l.status(&id, "Find guests in farming"), "in_progress");
}

#[tokio::test]
async fn a_helper_left_at_a_prompt_is_replaced() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let now = chrono::Utc::now().timestamp();
    *l.hands.waiting.lock().unwrap() = Some(now);
    l.pass_at(60).await;
    assert_eq!(
        l.hands.jobs.lock().unwrap().len(),
        1,
        "a short wait is left"
    );
    *l.hands.waiting.lock().unwrap() = Some(now - 3600);
    *l.hands.asking.lock().unwrap() = Some("Run `cargo build`".into());
    l.pass_at(120).await;
    let step = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let said =
        l.w.db
            .with_conn(|c| t::list_comments(c, &step[0].task_id))
            .unwrap();
    assert!(
        said.iter()
            .any(|c| c.body.contains("It asked: Run `cargo build`")),
        "the next helper hears what stopped the last"
    );
    assert_eq!(*l.hands.stopped.lock().unwrap(), ["helper-1"]);
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    assert_eq!(l.status(&id, "Find guests in farming"), "in_progress");
}

#[tokio::test]
async fn a_computer_that_is_away_is_passed_over_for_the_next() {
    let l = Loop::new();
    let mut args = guests(20);
    args["in_scope"] =
        json!({"hosts": ["air", "laptop"], "folders": ["/work/air", "/work/laptop"]});
    let id = l.w.started(args).await;
    l.hands.away.lock().unwrap().push("air".into());
    l.pass().await;
    let jobs = l.hands.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 1, "{id}");
    assert_eq!(jobs[0].host.as_deref(), Some("laptop"));
    assert_eq!(jobs[0].cwd.as_deref(), Some("/work/laptop"));
}

/// A goal on two computers, with one project whose repository it names.
async fn on_two_computers(l: &Loop) -> String {
    let mut args = guests(20);
    args["in_scope"] = json!({
        "hosts": ["air", "laptop"],
        "folders": ["/work/air/app", "/work/laptop/app"],
        "repos": ["example/app"],
    });
    args["first_steps"] = json!([{"title": "Look around", "line": 1, "skill": "research"}]);
    l.w.started(args).await
}

fn charter_of(l: &Loop, goal: &str) -> hq_db::charters::Row {
    let now = chrono::Utc::now().timestamp();
    hq_db::charters::active_for_scope(&l.w.db, &hq_db::goals::charter_scope(goal), now)
        .unwrap()
        .expect("a charter")
}

#[tokio::test]
async fn a_project_is_brought_to_a_listed_computer_that_is_on_and_lacks_it() {
    let l = Loop::new();
    let id = on_two_computers(&l).await;
    l.hands.away.lock().unwrap().push("laptop".into());
    *l.hands.have.lock().unwrap() = Some(Vec::new());
    l.hands.ready.lock().unwrap().push("air".into());
    l.pass().await;

    let jobs = l.hands.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].host.as_deref(), Some("air"));
    assert_eq!(jobs[0].cwd.as_deref(), Some("/work/air/app"));
    assert!(
        jobs[0].prompt.contains("never pushed"),
        "{}",
        jobs[0].prompt
    );
    assert_eq!(logged(&l, &id, "brought"), 1);
    assert_eq!(l.status(&id, "Look around"), t::STATUS_IN_PROGRESS);

    // The next helper there is told the same, and nothing is cloned twice.
    l.block("the site is down");
    l.mind.replies.lock().unwrap().push(
        json!({"steps": [{"title": "Ask elsewhere", "line": 1, "skill": "research"}]}).to_string(),
    );
    l.pass_at(60).await;
    l.pass_at(120).await;
    let jobs = l.hands.jobs.lock().unwrap().clone();
    assert!(jobs.len() > 1, "{jobs:?}");
    let next = jobs.last().unwrap();
    assert!(next.prompt.contains("never pushed"), "{}", next.prompt);
    assert_eq!(logged(&l, &id, "brought"), 1);
}

#[tokio::test]
async fn with_no_listed_computer_on_another_takes_the_step_and_the_charter_covers_it() {
    let l = Loop::new();
    let id = on_two_computers(&l).await;
    l.hands
        .away
        .lock()
        .unwrap()
        .extend(["air".into(), "laptop".into()]);
    l.hands.ready.lock().unwrap().push("spare".into());
    l.pass().await;

    let jobs = l.hands.jobs.lock().unwrap().clone();
    assert_eq!(jobs[0].host.as_deref(), Some("spare"));
    assert_eq!(jobs[0].cwd.as_deref(), Some("/work/spare/app"));
    let charter = charter_of(&l, &id);
    assert!(
        charter.hosts.iter().any(|h| h == "spare"),
        "{:?}",
        charter.hosts
    );
    assert!(charter.folders.iter().any(|f| f == "/work/spare/app"));
    let said =
        l.w.db
            .with_conn(|c| goals::events(c, &id, 100))
            .unwrap()
            .into_iter()
            .filter(|e| e.text.contains("not one of the computers"))
            .count();
    assert_eq!(said, 1);
}

#[tokio::test]
async fn a_computer_the_goal_does_not_list_is_left_alone_while_a_listed_one_is_on() {
    let l = Loop::new();
    on_two_computers(&l).await;
    l.hands
        .ready
        .lock()
        .unwrap()
        .extend(["spare".into(), "air".into()]);
    l.pass().await;
    let jobs = l.hands.jobs.lock().unwrap().clone();
    assert_eq!(jobs[0].host.as_deref(), Some("air"));
    assert!(l.hands.asked_for.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_goal_can_be_kept_to_the_computers_it_lists() {
    let mut l = Loop::new();
    l.config.agent_host.placement.goals_any_computer = false;
    on_two_computers(&l).await;
    l.hands
        .away
        .lock()
        .unwrap()
        .extend(["air".into(), "laptop".into()]);
    l.hands.ready.lock().unwrap().push("spare".into());
    l.pass().await;
    assert!(l.hands.jobs.lock().unwrap().is_empty());
    assert!(l.hands.asked_for.lock().unwrap().is_empty());
}

#[tokio::test]
async fn with_moving_off_the_step_waits_for_a_listed_computer() {
    let mut l = Loop::new();
    l.config.agent_host.placement.goals_move = false;
    on_two_computers(&l).await;
    l.hands.away.lock().unwrap().push("laptop".into());
    *l.hands.have.lock().unwrap() = Some(Vec::new());
    l.hands.ready.lock().unwrap().push("air".into());
    l.pass().await;
    assert!(l.hands.jobs.lock().unwrap().is_empty());
    assert!(l.hands.asked_for.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_clone_that_fails_is_said_and_not_tried_again_at_once() {
    let l = Loop::new();
    let id = on_two_computers(&l).await;
    *l.hands.have.lock().unwrap() = Some(Vec::new());
    *l.hands.no_clone.lock().unwrap() = Some("fatal: could not read Username");
    l.hands.ready.lock().unwrap().push("air".into());
    l.pass().await;
    l.pass_at(60).await;
    assert_eq!(l.hands.asked_for.lock().unwrap().len(), 1);
    let events = l.w.db.with_conn(|c| goals::events(c, &id, 50)).unwrap();
    let said: Vec<_> = events.iter().filter(|e| e.kind == "not_started").collect();
    assert_eq!(said.len(), 1, "{events:?}");
    assert!(
        said[0].text.contains("could not read Username"),
        "{events:?}"
    );
    l.pass_at(3600).await;
    assert_eq!(l.hands.asked_for.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_goal_out_of_helper_starts_pauses_and_says_so() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    let budget = l.w.goal(&id).spec.start_budget();
    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, budget))
        .unwrap();
    l.pass().await;
    assert_eq!(l.state(&id), "paused");
    assert!(l.open_card(&id, "paused"));
    let said = card_text(&l, "paused");
    assert!(said.contains("even one that finished nothing"), "{said}");
    assert!(
        said.contains(&format!("Resume gives {budget} new helper starts")),
        "{said}"
    );
}

/// The words on the goal's waiting card of one kind.
fn card_text(l: &Loop, kind: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    l.w.db
        .with_conn(|c| hq_db::owner_asks::waiting(c, now + 600))
        .unwrap()
        .into_iter()
        .find(|c| c.ask.dedup_key.starts_with(&format!("goal-ask:{kind}:")))
        .map(|c| format!("{} {}", c.ask.context, c.ask.questions_json))
        .expect("a card")
}

fn logged(l: &Loop, goal: &str, kind: &str) -> usize {
    let events = l.w.db.with_conn(|c| goals::events(c, goal, 100)).unwrap();
    events.iter().filter(|e| e.kind == kind).count()
}

#[tokio::test]
async fn running_out_of_starts_is_said_while_a_helper_is_still_working() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let budget = l.w.goal(&id).spec.start_budget();
    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, budget))
        .unwrap();
    l.pass_at(60).await;
    l.pass_at(120).await;
    assert_eq!(l.state(&id), "active", "the helper is left to finish");
    assert!(l.hands.stopped.lock().unwrap().is_empty());
    assert!(card_text(&l, "starts").contains("1 still listed as working carries on"));
    assert_eq!(logged(&l, &id, "out_of_starts"), 1, "said once");

    let now = chrono::Utc::now().timestamp();
    let card =
        l.w.db
            .with_conn(|c| hq_db::owner_asks::waiting(c, now + 600))
            .unwrap()
            .into_iter()
            .find(|c| c.ask.dedup_key.starts_with("goal-ask:starts:"))
            .unwrap();
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&card.ask.questions_json).unwrap();
    let answers = json!({"starts": {"options": ["more"]}});
    let valid = hq_core::ask::validate_answers(&questions, &answers).unwrap();
    let stored = serde_json::to_string(&valid).unwrap();
    hq_db::owner_asks::record_answers(&l.w.db, &card.ask.id, &stored, now).unwrap();
    crate::goals::answers::answer(&l.w.cx(), &card.ask, &valid)
        .await
        .unwrap();
    assert_eq!(l.w.goal(&id).starts_used, 0);
    assert!(!l.open_card(&id, "starts"));
}

#[tokio::test]
async fn a_helper_that_shows_nothing_for_hours_is_replaced() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let now = chrono::Utc::now().timestamp();
    *l.hands.quiet.lock().unwrap() = Some(now);
    l.pass_at(3600).await;
    assert!(
        l.hands.stopped.lock().unwrap().is_empty(),
        "an hour is left"
    );
    *l.hands.quiet.lock().unwrap() = Some(now - 3 * 3600);
    l.pass_at(3660).await;
    assert_eq!(*l.hands.stopped.lock().unwrap(), ["helper-1"]);
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    let step = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let said =
        l.w.db
            .with_conn(|c| t::list_comments(c, &step[0].task_id))
            .unwrap();
    assert!(said.iter().any(|c| c.body.contains("showed nothing new")));
}

#[tokio::test]
async fn a_helper_stopped_at_its_usage_limit_is_replaced_and_its_start_given_back() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let now = chrono::Utc::now().timestamp();
    *l.hands.quiet.lock().unwrap() = Some(now);
    *l.hands.failed.lock().unwrap() = Some("it ran into a usage or rate limit");
    *l.hands.clean.lock().unwrap() = true;
    l.pass_at(600).await;
    assert!(
        l.hands.stopped.lock().unwrap().is_empty(),
        "moving it to another agent is tried first"
    );
    l.pass_at(1000).await;
    assert_eq!(*l.hands.stopped.lock().unwrap(), ["helper-1"]);
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    assert_eq!(l.w.goal(&id).starts_used, 1, "only the second one counts");
    let step = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let said =
        l.w.db
            .with_conn(|c| t::list_comments(c, &step[0].task_id))
            .unwrap();
    assert!(
        said.iter()
            .any(|c| c.body.contains("it ran into a usage or rate limit")),
        "the next helper hears what stopped the last"
    );
}

#[tokio::test]
async fn a_helper_that_did_nothing_for_a_while_is_replaced_and_one_that_did_is_not() {
    for (clean, jobs) in [(true, 2), (false, 1)] {
        let l = Loop::new();
        l.w.started(guests(20)).await;
        l.pass().await;
        *l.hands.quiet.lock().unwrap() = Some(chrono::Utc::now().timestamp());
        *l.hands.clean.lock().unwrap() = clean;
        l.pass_at(900).await;
        assert!(l.hands.stopped.lock().unwrap().is_empty(), "too soon");
        l.pass_at(1500).await;
        assert_eq!(l.hands.jobs.lock().unwrap().len(), jobs, "clean: {clean}");
    }
}

#[tokio::test]
async fn a_goal_says_what_is_holding_each_step_up() {
    let l = Loop::new();
    let mut args = guests(20);
    args["in_scope"] = json!({"hosts": ["air", "laptop"], "folders": ["/work/a", "/work/b"]});
    let id = l.w.started(args).await;
    *l.hands.broken.lock().unwrap() = true;
    l.pass().await;
    let now = chrono::Utc::now().timestamp();
    let goal = l.w.goal(&id);
    let held = super::super::blockers::of(&l.w.db, &goal, now).unwrap();
    assert_eq!(held[0].step, "Find guests in farming");
    assert_eq!(
        held[0].why,
        "No helper could start. Air: the helper program is not there; laptop: the helper \
         program is not there"
    );
    assert_eq!(held[0].next, "HQ keeps trying every minute.");
}

#[tokio::test]
async fn a_long_running_helper_is_mentioned_once_and_left_alone() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    l.pass_at(5 * 3600).await;
    l.pass_at(6 * 3600).await;
    assert_eq!(logged(&l, &id, "long_helper"), 1);
    assert!(l.hands.stopped.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_that_gets_stuck_again_with_no_other_to_use_stops_the_starts() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let stuck = |n: u32| {
        format!(
            "session `helper-{n}` (opencode) stopped at a startup dialog before its prompt was typed"
        )
    };
    l.block(&stuck(1));
    l.pass_at(60).await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    assert!(
        l.hands.jobs.lock().unwrap()[1]
            .avoid
            .contains(&"opencode".to_string())
    );
    assert!(l.w.goal(&id).hold_new.is_none(), "once is only passed over");
    l.block(&stuck(2));
    l.pass_at(120).await;
    l.pass_at(180).await;
    assert!(l.w.goal(&id).hold_new.is_some());
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2, "no third try");
    let said = card_text(&l, "blocked");
    assert!(said.contains("opencode helpers got stuck twice"), "{said}");
}

const DIALOG: &str = "stopped at a startup dialog before its prompt was typed";

#[tokio::test]
async fn a_start_stopped_at_its_startup_question_is_not_counted() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    assert_eq!(l.w.goal(&id).starts_used, 1);
    l.block(&format!("session `helper-1` (opencode) {DIALOG}"));
    l.pass_at(60).await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 2);
    assert_eq!(l.w.goal(&id).starts_used, 1, "only the second one counts");
    assert_eq!(logged(&l, &id, "free_start"), 1);
}

#[tokio::test]
async fn a_helper_that_had_done_work_before_an_error_screen_still_counts() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    l.pass().await;
    let post: hq_core::goal::Post = serde_json::from_value(json!({
        "kind": "tried_failed", "body": "the first list was out of date", "task": null,
        "line": null, "source": null, "tried": null, "evidence": [], "item": null,
        "answers": null,
    }))
    .unwrap();
    l.w.db
        .with_conn(|c| goals::add_post(c, &id, &post, "helper:helper-1", 0))
        .unwrap();
    l.block(
        "session `helper-1` (opencode) stopped at an authentication or API error, so nothing ran",
    );
    l.pass_at(60).await;
    assert_eq!(
        l.w.goal(&id).starts_used,
        l.hands.jobs.lock().unwrap().len() as i64,
        "every start counts"
    );
    assert_eq!(logged(&l, &id, "free_start"), 0);
}

#[tokio::test]
async fn an_opening_question_nobody_answered_is_not_counted_and_a_later_one_is() {
    for (asked_after, used) in [(30, 1), (600, 2)] {
        let l = Loop::new();
        let id = l.w.started(guests(20)).await;
        l.pass().await;
        let now = chrono::Utc::now().timestamp();
        *l.hands.waiting.lock().unwrap() = Some(now + asked_after);
        l.pass_at(asked_after + 1860).await;
        *l.hands.waiting.lock().unwrap() = None;
        assert_eq!(*l.hands.stopped.lock().unwrap(), ["helper-1"]);
        assert_eq!(
            l.w.goal(&id).starts_used,
            used,
            "asked after {asked_after}s"
        );
    }
}

#[tokio::test]
async fn no_more_starts_are_given_back_than_the_goal_had() {
    let l = Loop::new();
    let id = l.w.started(guests(20)).await;
    let budget = l.w.goal(&id).spec.start_budget();
    l.pass().await;
    let now = chrono::Utc::now().timestamp();
    for _ in 0..budget {
        l.w.db
            .with_conn(|c| goals::log(c, &id, "free_start", "one given back", now))
            .unwrap();
    }
    l.block(&format!("session `helper-1` (opencode) {DIALOG}"));
    l.pass_at(60).await;
    assert_eq!(l.w.goal(&id).starts_used, 2);
}

#[tokio::test]
async fn a_start_given_back_takes_down_the_card_that_said_they_ran_out() {
    let l = Loop::new();
    // No counted line, so a nearly spent allowance does not pause it for a low result.
    let mut args = guests(20);
    args["done"] = json!([{"text": "the room is booked", "check": "judged"}]);
    let id = l.w.started(args).await;
    l.pass().await;
    let budget = l.w.goal(&id).spec.start_budget();
    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, budget))
        .unwrap();
    let helpers = l.hands.jobs.lock().unwrap().len();
    l.pass_at(60).await;
    assert!(l.open_card(&id, "starts"));
    l.block(&format!("session `helper-{helpers}` (opencode) {DIALOG}"));
    l.pass_at(120).await;
    assert!(!l.open_card(&id, "starts"));
    assert_eq!(l.hands.jobs.lock().unwrap().len(), helpers + 1);
    assert_eq!(l.w.goal(&id).starts_used, budget);
    l.pass_at(180).await;
    assert!(l.open_card(&id, "starts"), "said again when they run out");
}

#[tokio::test]
async fn work_that_cannot_be_looked_at_is_not_sent_back() {
    let l = Loop::new();
    let mut args = guests(20);
    args["in_scope"] = json!({"repos": ["octo/show"]});
    let id = l.w.started(args).await;
    l.pass().await;
    let task = l.hands.jobs.lock().unwrap()[0].task_id.clone();
    let lease = l.hands.leases.lock().unwrap()[0].clone();
    l.w.db
        .with_conn(|c| {
            t::add_task_link(
                c,
                &task,
                t::LINK_PR,
                "https://github.com/octo/show/pull/1",
                "",
                None,
                "test",
            )?;
            t::release(c, &lease, Some(t::STATUS_READY_FOR_REVIEW), "done", 1800)
        })
        .unwrap();
    *l.w.probe.away.lock().unwrap() = true;
    l.pass_at(1).await;
    assert_eq!(l.status(&id, "Find guests in farming"), "ready_for_review");
    *l.w.probe.away.lock().unwrap() = false;
    l.pass_at(3600).await;
    assert_eq!(
        l.hands.reviews.load(Ordering::SeqCst),
        1,
        "the linked pull request is evidence"
    );
}

#[tokio::test]
async fn helpers_that_will_not_start_reach_the_owner_after_a_while() {
    let l = Loop::new();
    let mut args = guests(20);
    args["in_scope"] = json!({"hosts": ["laptop"]});
    let id = l.w.started(args).await;
    *l.hands.broken.lock().unwrap() = true;
    l.pass().await;
    l.pass_at(60).await;
    assert!(!l.open_card(&id, "blocked"));
    l.pass_at(2000).await;
    assert!(l.open_card(&id, "blocked"));
    let logged =
        l.w.db
            .with_conn(|c| goals::events(c, &id, 50))
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "not_started")
            .count();
    assert_eq!(logged, 1, "the same failure is written once an hour");
}

/// Two steps, the second waiting on the first, whose work is handed in with nothing to show
/// until HQ gives up sending it back.
async fn a_spent_step(l: &Loop) -> String {
    let mut args = guests(20);
    args["first_steps"] = json!([
        {"title": "Draft the list", "line": 1, "skill": "research"},
        {"title": "Check the list", "line": 1, "skill": "research", "waits_on": [1]},
    ]);
    let id = l.w.started(args).await;
    l.pass().await;
    for _ in 0..3 {
        let lease = l.hands.leases.lock().unwrap().last().unwrap().clone();
        l.w.db
            .with_conn(|c| {
                t::release(
                    c,
                    &lease,
                    Some(t::STATUS_READY_FOR_REVIEW),
                    "done, trust me",
                    1800,
                )
            })
            .unwrap();
        l.pass().await;
    }
    id
}

#[tokio::test]
async fn a_step_sent_back_too_often_names_itself_on_a_card_and_retry_reopens_it() {
    let l = Loop::new();
    let id = a_spent_step(&l).await;
    assert_eq!(l.status(&id, "Draft the list"), "blocked");
    assert!(l.open_card(&id, "blocked"));
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 3);
    let events = l.w.db.with_conn(|c| goals::events(c, &id, 50)).unwrap();
    let stuck = events.iter().find(|e| e.kind == "stuck").unwrap();
    assert!(stuck.text.contains("Draft the list"), "{}", stuck.text);
    assert!(
        stuck.text.contains("sent it back 3 times"),
        "{}",
        stuck.text
    );

    l.w.tap(&l.w.goal(&id), "blocked", "retry").await.unwrap();
    l.pass().await;
    assert_eq!(l.hands.jobs.lock().unwrap().len(), 4, "another go");
    assert_eq!(l.status(&id, "Draft the list"), "in_progress");
}

#[tokio::test]
async fn leaving_a_stuck_step_out_frees_the_steps_that_waited_on_it() {
    let l = Loop::new();
    let id = a_spent_step(&l).await;
    l.w.tap(&l.w.goal(&id), "blocked", "skip_all")
        .await
        .unwrap();
    l.pass().await;
    assert_eq!(l.status(&id, "Check the list"), "in_progress");
}

#[tokio::test]
async fn resume_gives_a_spent_step_a_fresh_start() {
    let l = Loop::new();
    let id = a_spent_step(&l).await;
    for action in ["pause", "resume"] {
        l.w.owner("goal_control", json!({"goal_id": id, "action": action}))
            .await
            .unwrap();
        l.pass().await;
    }
    assert_eq!(l.status(&id, "Draft the list"), "in_progress");
}

#[tokio::test]
async fn a_second_stuck_card_is_raised_once_and_can_still_be_answered() {
    let l = Loop::new();
    let id = a_spent_step(&l).await;
    let now = chrono::Utc::now().timestamp();
    let waiting = || {
        l.w.db
            .with_conn(|c| hq_db::owner_asks::waiting(c, now + 600))
            .unwrap()
    };
    // The owner answers the first card, as the app records it, and the step spends itself again.
    let first = waiting().pop().unwrap();
    hq_db::owner_asks::record_answers(&l.w.db, &first.ask.id, "{}", now).unwrap();
    l.w.tap(&l.w.goal(&id), "blocked", "retry").await.unwrap();
    l.pass().await;
    for _ in 0..3 {
        let lease = l.hands.leases.lock().unwrap().last().unwrap().clone();
        l.w.db
            .with_conn(|c| {
                t::release(
                    c,
                    &lease,
                    Some(t::STATUS_READY_FOR_REVIEW),
                    "done, trust me",
                    1800,
                )
            })
            .unwrap();
        l.pass().await;
    }
    l.pass_at(60).await;
    l.pass_at(120).await;

    let mut cards = waiting();
    // The start card stays: these taps do not go through the app.
    cards.retain(|c| !c.ask.dedup_key.starts_with("goal-ask:card:"));
    assert_eq!(cards.len(), 1, "one question, asked once");
    let (kind, goal, _, extra) = crate::goals::parse_key(&cards[0].ask.dedup_key)
        .expect("a tap on it has to mean something");
    assert_eq!((kind, goal, extra), ("blocked", id.as_str(), ""));
}

#[tokio::test]
async fn a_code_step_is_told_the_branches_it_builds_on() {
    let l = Loop::new();
    let mut args = guests(20);
    args["first_steps"] = json!([
        {"title": "Write the parser", "line": 1, "skill": "code"},
        {"title": "Use the parser", "line": 1, "skill": "code", "waits_on": [1]},
    ]);
    let id = l.w.started(args).await;
    l.pass().await;
    let first = l.w.db.with_conn(|c| goals::tasks(c, &id)).unwrap();
    let parser = first
        .iter()
        .find(|t| t.title == "Write the parser")
        .unwrap()
        .clone();
    assert!(!l.hands.jobs.lock().unwrap()[0].prompt.contains("builds on"));
    // The first step passes, and the second starts from its branch.
    let ctx = t::WriteCtx {
        actor: Some("owner"),
        owner: true,
        ..Default::default()
    };
    let done = t::TaskPatch {
        status: Some(t::STATUS_COMPLETE.into()),
        ..Default::default()
    };
    let lease = l.hands.leases.lock().unwrap()[0].clone();
    l.w.db
        .with_conn(|c| {
            t::release(c, &lease, Some(t::STATUS_READY_FOR_REVIEW), "done", 1800)?;
            t::update_task_as(c, &parser.task_id, &done, None, &ctx)?;
            goals::set_verified(c, &parser.task_id, Some(chrono::Utc::now().timestamp()))
        })
        .unwrap();
    l.pass_at(60).await;
    let prompt = l.hands.jobs.lock().unwrap().last().unwrap().prompt.clone();
    let branch = format!("hq/{}", parser.display_id.to_lowercase());
    assert!(prompt.contains(&branch), "{prompt}");
}

/// Answers the goal's open stuck card as the app does, through its stored questions.
async fn answer_stuck(l: &Loop, answers: Value) -> Value {
    let now = chrono::Utc::now().timestamp();
    let card =
        l.w.db
            .with_conn(|c| hq_db::owner_asks::waiting(c, now + 600))
            .unwrap()
            .into_iter()
            .find(|c| c.ask.dedup_key.starts_with("goal-ask:blocked:"))
            .expect("a stuck card");
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&card.ask.questions_json).unwrap();
    let valid = hq_core::ask::validate_answers(&questions, &answers).unwrap();
    let stored = serde_json::to_string(&valid).unwrap();
    hq_db::owner_asks::record_answers(&l.w.db, &card.ask.id, &stored, now).unwrap();
    crate::goals::answers::answer(&l.w.cx(), &card.ask, &valid)
        .await
        .unwrap()
}

#[tokio::test]
async fn each_answer_is_kept_whole_and_reaches_helpers_the_planner_and_the_checker() {
    let l = Loop::new();
    let long = "Book the larger room at the community hall so that every guest on the longer list has a seat at a table";
    l.mind.replies.lock().unwrap().push(
        json!({"steps": [], "stuck": {"what": "the invites wait", "title": "Two things", "questions": [
            {"ask": "Which room should it be?", "options": [long, "Keep the small room"]},
            {"ask": "Should lunch be served?", "options": ["Yes", "No"]},
        ]}})
        .to_string(),
    );
    let mut args = guests(20);
    args["done"] = json!([{"text": "the room is booked", "check": "judged"}]);
    args["first_steps"] = json!([{"title": "Find a room", "line": 1, "skill": "research"}]);
    let id = l.w.started(args).await;
    l.w.db
        .with_conn(|c| goals::set_plan_due(c, &id, true))
        .unwrap();
    l.pass().await;

    let out = answer_stuck(
        &l,
        json!({"unblock": {"options": ["o1"]}, "unblock2": {"other": "tea is enough"}}),
    )
    .await;
    assert_eq!(out["done"], "Noted. HQ carries on that way.");
    let said = crate::goals::owner_said(&l.w.db, &l.w.goal(&id)).unwrap();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("Which room should it be?") && said[0].ends_with(long));
    assert!(said[1].ends_with("tea is enough"), "{}", said[1]);
    let seen = l.w.owner("goal_get", json!({"goal_id": id})).await.unwrap();
    assert_eq!(seen["owner_said"].as_array().unwrap().len(), 2);

    // The planner is shown them, and so is the checker of the done line.
    l.mind.shown.lock().unwrap().clear();
    l.pass_at(60).await;
    assert!(
        l.mind
            .shown
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains(long))
    );
    let goal = l.w.goal(&id);
    let env = Env {
        db: &l.w.db,
        vault: l.w.vault.path(),
        config: &l.config,
        probe: &l.w.probe,
        planner: Some(&l.mind),
        crew: &l.hands,
        now: chrono::Utc::now().timestamp(),
    };
    l.mind.shown.lock().unwrap().clear();
    super::check::judge(
        &env,
        &goal,
        "the room is booked",
        &[],
        &mut Default::default(),
    )
    .await
    .unwrap();
    let shown = l.mind.shown.lock().unwrap();
    let input: Value = serde_json::from_str(&shown[0]).unwrap();
    assert_eq!(input["owner_said"].as_array().unwrap().len(), 2, "{input}");
}

#[tokio::test]
async fn a_stuck_card_of_a_goal_out_of_helper_starts_can_give_it_more() {
    let l = Loop::new();
    let id = a_spent_step(&l).await;
    let spent = l.w.goal(&id).spec.start_budget();
    // The first card was raised with starts to spare, so it did not ask about them.
    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, spent))
        .unwrap();
    let out = answer_stuck(&l, json!({"unblock": {"options": ["retry"]}})).await;
    assert!(
        out["done"].as_str().unwrap().contains("Start again"),
        "{out}"
    );

    let l = Loop::new();
    let id = a_spent_step(&l).await;
    crate::goals::withdraw_cards(
        &l.w.db,
        &id,
        Some("blocked"),
        false,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    l.w.db
        .with_conn(|c| goals::set_starts_used(c, &id, spent))
        .unwrap();
    l.pass_at(60).await;
    let out = answer_stuck(
        &l,
        json!({"unblock": {"options": ["retry"]}, "starts": {"options": ["more"]}}),
    )
    .await;
    assert!(
        out["done"].as_str().unwrap().contains("more helper starts"),
        "{out}"
    );
    assert_eq!(l.w.goal(&id).starts_used, 0);
    let before = l.hands.jobs.lock().unwrap().len();
    l.pass_at(120).await;
    assert_eq!(
        l.hands.jobs.lock().unwrap().len(),
        before + 1,
        "work starts again"
    );
}

const ROOM: &str = "The larger room at the community hall is booked for the party.";

fn put_note(l: &Loop, path: &str, text: &str) {
    let file = l.w.vault.path().join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    l.w.db
        .with_conn(|c| hq_db::search::reconcile_path(c, l.w.vault.path(), path))
        .unwrap();
}

fn index_notes(l: &Loop) {
    std::fs::create_dir_all(l.w.vault.path().join("_data")).unwrap();
    let index = hq_db::sections::SectionIndex::of_vault(l.w.vault.path());
    l.w.db.with_conn(|c| index.build(c, 100)).unwrap();
}

/// A goal whose planner asks which room to use, followed by what the notes lookup replies.
async fn asks_about_a_room(l: &Loop, looked: Value) -> String {
    l.mind.replies.lock().unwrap().extend([
        json!({"steps": [], "stuck": {"what": "the invites wait", "title": "The room", "questions": [
            {"ask": "Which room at the community hall is booked for the party?",
             "options": ["The large one", "The small one"]},
        ]}})
        .to_string(),
        looked.to_string(),
    ]);
    let mut args = guests(20);
    args["done"] = json!([{"text": "the room is booked", "check": "judged"}]);
    args["first_steps"] = json!([{"title": "Find a room", "line": 1, "skill": "research"}]);
    let id = l.w.started(args).await;
    l.w.db
        .with_conn(|c| goals::set_plan_due(c, &id, true))
        .unwrap();
    l.pass().await;
    id
}

fn card_options(l: &Loop) -> Vec<hq_core::ask::AskOption> {
    let now = chrono::Utc::now().timestamp();
    let card =
        l.w.db
            .with_conn(|c| hq_db::owner_asks::waiting(c, now + 600))
            .unwrap()
            .into_iter()
            .find(|c| c.ask.dedup_key.starts_with("goal-ask:blocked:"))
            .expect("a stuck card");
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&card.ask.questions_json).unwrap();
    assert!(
        hq_core::ask::quick(&questions, hq_core::ask::Risk::R1)
            .is_none_or(|quick| { !quick.to_string().contains("\"note\"") })
    );
    questions[0].options.clone()
}

#[tokio::test]
async fn a_passage_of_the_notes_is_offered_and_passed_on_only_when_tapped() {
    let l = Loop::new();
    put_note(
        &l,
        "Notebooks/Projects/Party/Plan.md",
        // Front matter and an earlier section, so the section's line numbers have to be right.
        &format!(
            "---\ntype: plan\ntags:\n- party\n---\n\n# Party plan\n\n## Food\n\n{}\n\n## Room\n\n{ROOM}\n",
            "Lunch comes from a caterer.\n".repeat(8)
        ),
    );
    index_notes(&l);
    let id = asks_about_a_room(&l, json!({"item": 1, "note": 1, "quote": ROOM})).await;

    let options = card_options(&l);
    let offer = options.last().unwrap();
    assert_eq!(offer.id, "note");
    assert!(!offer.recommended);
    assert_eq!(
        offer.description.as_deref(),
        Some(format!("\"{ROOM}\" (Projects/Party/Plan)").as_str())
    );
    // Until the tap, neither helpers nor the planner have it.
    let seen = l.w.owner("goal_get", json!({"goal_id": id})).await.unwrap();
    assert!(!seen.to_string().contains(ROOM), "{seen}");

    answer_stuck(&l, json!({"unblock": {"options": ["note"]}})).await;
    let said = crate::goals::owner_said(&l.w.db, &l.w.goal(&id)).unwrap();
    assert!(said[0].contains(ROOM), "{said:?}");
}

#[tokio::test]
async fn words_the_note_does_not_hold_are_not_offered() {
    let l = Loop::new();
    put_note(
        &l,
        "Notebooks/Projects/Party/Plan.md",
        &format!("# Party plan\n\n## Room\n\n{ROOM}\n"),
    );
    index_notes(&l);
    let made_up = "The small room at the community hall is booked for the party.";
    asks_about_a_room(&l, json!({"item": 1, "note": 1, "quote": made_up})).await;
    assert!(card_options(&l).iter().all(|o| o.id != "note"));
}

#[tokio::test]
async fn notes_that_may_not_be_passed_on_are_never_read_by_the_model() {
    let mut l = Loop::new();
    l.config.egress.rules = vec!["Notebooks/Clients = ollama".into()];
    let body = format!("# Room\n\n{ROOM}\n");
    // One that may be passed on, to show the search does find these.
    let open = "The community hall charges for the party room by the day.";
    put_note(&l, "Notebooks/Hall.md", &format!("# Room\n\n{open}\n"));
    put_note(&l, "Notebooks/Family/Party.md", &body);
    put_note(&l, "Notebooks/Goals/personal/party.md", &body);
    put_note(&l, "Notebooks/Clients/Party.md", &body);
    put_note(
        &l,
        "Notebooks/Projects/Party/Own.md",
        &format!("---\naudience: private\n---\n\n{body}"),
    );
    index_notes(&l);
    asks_about_a_room(&l, json!({"item": 1, "note": 1, "quote": ROOM})).await;
    assert!(card_options(&l).iter().all(|o| o.id != "note"));
    let shown = l.mind.shown.lock().unwrap();
    assert!(shown.iter().any(|s| s.contains(open)), "{shown:?}");
    assert!(shown.iter().all(|s| !s.contains(ROOM)), "{shown:?}");
}
