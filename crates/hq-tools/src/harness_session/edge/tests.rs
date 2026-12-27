use super::machine::{
    Ci, CoderDone, CoderRun, Limits, ModelUnavailable, NothingChanged, Publish, Pushed, Steps,
    SyntaxRejected,
};
use super::*;
use crate::harness_session::failover::Kind;
use async_trait::async_trait;
use hq_db::tasks as t;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Default)]
struct Script {
    ci: Mutex<VecDeque<Ci>>,
    ci_after: Option<Ci>,
    code_runs: Mutex<Vec<CoderRun>>,
    code_results: Mutex<VecDeque<Result<CoderDone>>>,
    publishes: AtomicUsize,
    /// How many publishes the syntax gate refuses before one goes through.
    syntax_rejects: AtomicUsize,
    clones: AtomicUsize,
    models: Vec<String>,
    clone_error: Option<String>,
    gate: Option<Arc<tokio::sync::Notify>>,
    resumed: Mutex<Vec<(String, String)>>,
    /// The branch each clone was asked for.
    bases: Mutex<Vec<Option<String>>>,
    /// The coder changes no file, so the publish finds nothing.
    unchanged: bool,
    /// Where the clone is put, for a run whose files are really written.
    checkout: Option<PathBuf>,
    /// What each coder run writes into the checkout, as (path, text).
    writes: Vec<(String, String)>,
    /// What the failed format check printed.
    format_report: String,
}

fn done(model: &str) -> CoderDone {
    CoderDone {
        summary: "edited two files".into(),
        model: model.into(),
        tokens_in: 1000,
        tokens_out: 200,
        cost_usd: 0.01,
    }
}

#[async_trait]
impl Steps for Script {
    async fn clone_repo(
        &self,
        workspace: &str,
        _repo: &str,
        base: Option<&str>,
    ) -> Result<PathBuf> {
        self.bases.lock().unwrap().push(base.map(str::to_string));
        self.clones.fetch_add(1, Ordering::SeqCst);
        match &self.clone_error {
            Some(e) => bail!("{e}"),
            None => Ok(self
                .checkout
                .clone()
                .unwrap_or_else(|| format!("/scratch/edge-work/{workspace}/o/r").into())),
        }
    }
    async fn resume_branch(
        &self,
        _checkout: &std::path::Path,
        branch: &str,
        sha: &str,
    ) -> Result<()> {
        self.resumed
            .lock()
            .unwrap()
            .push((branch.into(), sha.into()));
        Ok(())
    }
    fn models(&self) -> Vec<String> {
        self.models.clone()
    }
    async fn code(&self, run: CoderRun) -> Result<CoderDone> {
        let model = run.model.clone().unwrap_or_else(|| "router".into());
        for (path, text) in &self.writes {
            let file = run.checkout.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        self.code_runs.lock().unwrap().push(run);
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        self.code_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(done(&model)))
    }
    async fn publish(&self, p: Publish<'_>) -> Result<String> {
        self.publishes.fetch_add(1, Ordering::SeqCst);
        assert!(!p.branch.starts_with("hq/"), "github_write adds the prefix");
        let refused = self
            .syntax_rejects
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if self.unchanged {
            return Err(NothingChanged {
                commit: "abc".into(),
            }
            .into());
        }
        if refused {
            return Err(SyntaxRejected {
                report: "src/a.rs:2:11: syntax error: unexpected `=`".into(),
            }
            .into());
        }
        Ok("https://github.com/example/app/pull/7".into())
    }
    fn pushed(&self, _workspace: &str) -> Option<Pushed> {
        let n = self.publishes.load(Ordering::SeqCst);
        Some(Pushed {
            commit: Some(format!("{n:040}")),
            parsed: 1,
            changed: 1,
        })
    }
    async fn format_report(&self, _repo: &str, _branch: &str) -> Result<String> {
        Ok(self.format_report.clone())
    }
    async fn ci(&self, _repo: &str, branch: &str) -> Result<Ci> {
        assert!(!branch.is_empty());
        Ok(self
            .ci
            .lock()
            .unwrap()
            .pop_front()
            .or(self.ci_after)
            .unwrap_or(Ci::Passed))
    }
    async fn ci_tail(&self, _repo: &str, _branch: &str) -> Result<String> {
        Ok("Job build failed at step test:\nerror[E0425]: cannot find value `x`\n".into())
    }
}

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn limits() -> Limits {
    Limits {
        max_fixes: 3,
        poll: Duration::from_millis(1),
        max_polls: 5,
        max_syntax_fixes: 2,
        max_format_fixes: 2,
        scope_poll: Duration::from_millis(1),
        scope_max_polls: 400,
    }
}

fn task(db: &Database) -> String {
    db.with_conn(|c| {
        let init = crate::task_placement::find_or_create_initiative(c, "personal", None, "Inbox")?;
        let task = t::create_task(
            c,
            "tk-edge-1",
            &init.id,
            &t::NewTask {
                title: "Fix the plant log",
                description: "Repository: example/app\n\nThe log drops the last line.",
                priority: None,
                due_date: None,
                start_date: None,
                parent_task_id: None,
                tags: &[],
                assignees: &[],
                created_by: "test",
                external_id: None,
                estimate_minutes: None,
                long_horizon: false,
            },
        )?;
        Ok(task.display_id)
    })
    .unwrap()
}

async fn start(db: &Arc<Database>, script: Arc<Script>, args: Value) -> Result<String> {
    let env = Env {
        steps: script,
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with(db, &args, env).await?;
    Ok(report["session_id"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn the_coder_reads_the_prompt_the_task_and_the_criteria_not_only_the_goal() {
    let db = db();
    let task = task(&db);
    let script = Arc::new(Script::default());
    let id = start(
        &db,
        script.clone(),
        json!({
            "repo": "example/app",
            "task_id": task,
            "goal": "Fix the plant log",
            "prompt": "Flush the writer in src/log.rs before it is dropped.",
            "done_criteria": "a test reads the last line back",
        }),
    )
    .await
    .unwrap();
    finished(&id).await;
    let told = script.code_runs.lock().unwrap()[0].goal.clone();
    assert!(told.starts_with("Fix the plant log"), "{told}");
    for part in [
        "Flush the writer in src/log.rs",
        "The log drops the last line.",
        "Done when: a test reads the last line back",
    ] {
        assert!(told.contains(part), "missing {part:?} in {told}");
    }
    let goal = db
        .with_conn(|c| registry::get(c, &id))
        .unwrap()
        .unwrap()
        .goal
        .unwrap();
    assert!(
        goal.ends_with("Fix the plant log"),
        "the goal still names the work: {goal}"
    );
}

async fn finished(id: &str) {
    for _ in 0..400 {
        if !is_driving(id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("session {id} never finished");
}

fn edge(db: &Database, id: &str) -> hq_db::edge_sessions::EdgeRow {
    db.with_conn(|c| hq_db::edge_sessions::get(c, id))
        .unwrap()
        .unwrap()
}

fn events(db: &Database, id: &str) -> Vec<(String, String)> {
    db.with_conn(|c| {
        Ok(hq_db::session_events::newest(c, &[id.to_string()], 200)?
            .into_iter()
            .map(|e| (e.kind, e.detail.unwrap_or_default()))
            .collect())
    })
    .unwrap()
}

fn phases(db: &Database, id: &str) -> Vec<String> {
    events(db, id)
        .into_iter()
        .filter(|(k, _)| k == "phase")
        .map(|(_, d)| {
            serde_json::from_str::<Value>(&d).unwrap()["phase"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn task_of(db: &Database, display: &str) -> t::Task {
    db.with_conn(|c| Ok(t::get_task(c, display)?.unwrap()))
        .unwrap()
}

fn prompt_args(extra: Value) -> Value {
    let mut a =
        json!({ "harness": "hq-edge", "repo": "example/app", "prompt": "Fix the plant log" });
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

#[tokio::test]
async fn a_passing_run_walks_every_phase_and_hands_the_task_over_with_its_pull_request_and_spend() {
    let db = db();
    let display = task(&db);
    let script = Arc::new(Script::default());
    let id = start(
        &db,
        script.clone(),
        prompt_args(json!({ "task_id": display })),
    )
    .await
    .unwrap();
    finished(&id).await;

    assert_eq!(
        phases(&db, &id),
        ["cloning", "editing", "publishing", "waiting_ci"]
    );
    let row = edge(&db, &id);
    assert_eq!(row.phase, "ready_for_review");
    assert_eq!(
        row.pr_url.as_deref(),
        Some("https://github.com/example/app/pull/7")
    );
    assert_eq!((row.tokens_in, row.tokens_out), (1000, 200));
    assert!((row.cost_usd - 0.01).abs() < 1e-9);
    assert_eq!(row.blocked_reason, None);
    // Only editing called the model; cloning, publishing and CI did not.
    assert_eq!(script.code_runs.lock().unwrap().len(), 1);
    assert_eq!(script.clones.load(Ordering::SeqCst), 1);

    let task = task_of(&db, &display);
    assert_eq!(task.status, t::STATUS_READY_FOR_REVIEW);
    let links = db.with_conn(|c| t::list_task_links(c, &display)).unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.kind == "pr" && l.reference == "example/app#7")
    );
    // The registry row is a real, settled session on host local.
    let session = db.with_conn(|c| registry::get(c, &id)).unwrap().unwrap();
    assert_eq!(
        (session.harness.as_str(), session.host.as_str()),
        ("hq-edge", "local")
    );
    assert_eq!(session.status, registry::STATUS_EXITED);
    assert_eq!(session.mission_id.as_deref(), Some(task.id.as_str()));
}

#[tokio::test]
async fn a_ci_failure_feeds_only_the_failing_tail_to_a_fix_and_publishes_again() {
    let db = db();
    let script = Arc::new(Script {
        ci: Mutex::new(VecDeque::from([Ci::Running, Ci::Failed, Ci::Passed])),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;

    assert_eq!(
        phases(&db, &id),
        [
            "cloning",
            "editing",
            "publishing",
            "waiting_ci",
            "diagnosing_ci",
            "fixing_ci",
            "publishing",
            "waiting_ci"
        ]
    );
    let runs = script.code_runs.lock().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].ci_tail, None);
    let tail = runs[1].ci_tail.as_deref().unwrap();
    assert!(tail.contains("cannot find value `x`"));
    assert_eq!(runs[1].attempt, 1);
    assert_eq!(script.publishes.load(Ordering::SeqCst), 2);
    let row = edge(&db, &id);
    assert_eq!(
        (row.phase.as_str(), row.fix_attempts),
        ("ready_for_review", 1)
    );
    assert_eq!(row.tokens_in, 2000, "both runs are charged");
    let attempts: Vec<_> = events(&db, &id)
        .into_iter()
        .filter(|(k, _)| k == "fix_attempt")
        .collect();
    assert_eq!(attempts.len(), 1);
    assert!(attempts[0].1.contains("\"attempt\":1"));
}

#[tokio::test]
async fn a_refused_syntax_check_sends_the_report_to_the_coder_before_anything_is_pushed() {
    let db = db();
    let script = Arc::new(Script {
        syntax_rejects: AtomicUsize::new(1),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;

    assert_eq!(
        phases(&db, &id),
        [
            "cloning",
            "editing",
            "publishing",
            "editing",
            "publishing",
            "waiting_ci"
        ]
    );
    let runs = script.code_runs.lock().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].syntax, None);
    assert!(runs[1].syntax.as_deref().unwrap().contains("src/a.rs:2:11"));
    assert_eq!(runs[1].ci_tail, None);
    assert_eq!(script.publishes.load(Ordering::SeqCst), 2);
    let row = edge(&db, &id);
    assert_eq!(
        (row.phase.as_str(), row.fix_attempts),
        ("ready_for_review", 0),
        "a syntax repair is not a CI fix"
    );
    let rejected: Vec<_> = events(&db, &id)
        .into_iter()
        .filter(|(k, _)| k == "syntax_rejected")
        .collect();
    assert_eq!(rejected.len(), 1);
}

#[tokio::test]
async fn a_syntax_error_the_coder_cannot_repair_blocks_with_the_report() {
    let db = db();
    let script = Arc::new(Script {
        syntax_rejects: AtomicUsize::new(10),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;

    let row = edge(&db, &id);
    assert_eq!(row.phase, "blocked");
    let reason = row.blocked_reason.unwrap();
    assert!(reason.contains("nothing was pushed"), "{reason}");
    assert!(reason.contains("src/a.rs:2:11"), "{reason}");
    // One edit plus two repairs, and three refused pushes.
    assert_eq!(script.code_runs.lock().unwrap().len(), 3);
    assert_eq!(script.publishes.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn when_fixes_run_out_the_exact_failure_is_the_blocked_reason_and_never_a_done_task() {
    let db = db();
    let display = task(&db);
    let script = Arc::new(Script {
        ci_after: Some(Ci::Failed),
        ..Default::default()
    });
    let id = start(
        &db,
        script.clone(),
        prompt_args(json!({ "task_id": display })),
    )
    .await
    .unwrap();
    finished(&id).await;

    let row = edge(&db, &id);
    assert_eq!(row.phase, "blocked");
    assert_eq!(row.fix_attempts, 3);
    let reason = row.blocked_reason.unwrap();
    assert_eq!(
        reason,
        format!(
            "CI still fails on hq/{} after 3 fix attempts",
            display.to_lowercase()
        )
    );
    // One edit plus three fixes.
    assert_eq!(script.code_runs.lock().unwrap().len(), 4);
    let task = task_of(&db, &display);
    assert_eq!(task.status, t::STATUS_BLOCKED);
    assert_eq!(task.blocked_reason.as_deref(), Some(reason.as_str()));
    assert_ne!(task.status, t::STATUS_COMPLETE);
    // The spend is kept even though it did not end well.
    assert_eq!(row.tokens_in, 4000);
}

#[tokio::test]
async fn a_clone_error_is_reported_word_for_word() {
    let db = db();
    let script = Arc::new(Script {
        clone_error: Some("GitHub returned 404 Not Found for example/app".into()),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;
    let row = edge(&db, &id);
    assert_eq!(row.phase, "blocked");
    assert_eq!(
        row.blocked_reason.as_deref(),
        Some("GitHub returned 404 Not Found for example/app")
    );
    assert!(
        script.code_runs.lock().unwrap().is_empty(),
        "no tokens before a checkout exists"
    );
    assert!(
        events(&db, &id)
            .iter()
            .any(|(k, d)| k == "blocked" && d.contains("404"))
    );
}

#[tokio::test]
async fn ci_that_never_settles_blocks_with_the_check_count() {
    let db = db();
    let script = Arc::new(Script {
        ci_after: Some(Ci::Running),
        ..Default::default()
    });
    let id = start(&db, script, prompt_args(json!({}))).await.unwrap();
    finished(&id).await;
    let reason = edge(&db, &id).blocked_reason.unwrap();
    assert!(reason.contains("still running after 5 checks"), "{reason}");
}

#[tokio::test]
async fn a_commit_with_no_ci_is_ready_for_review_and_says_so() {
    let db = db();
    let script = Arc::new(Script {
        ci_after: Some(Ci::None),
        ..Default::default()
    });
    let id = start(&db, script, prompt_args(json!({}))).await.unwrap();
    finished(&id).await;
    assert_eq!(edge(&db, &id).phase, "ready_for_review");
    assert!(
        events(&db, &id)
            .iter()
            .any(|(k, d)| k == "ci" && d.contains("none"))
    );
}

#[tokio::test]
async fn stop_cancels_a_running_coder_and_hands_the_task_back() {
    let db = db();
    let display = task(&db);
    let gate = Arc::new(tokio::sync::Notify::new());
    let script = Arc::new(Script {
        gate: Some(gate),
        ..Default::default()
    });
    let id = start(
        &db,
        script.clone(),
        prompt_args(json!({ "task_id": display })),
    )
    .await
    .unwrap();
    for _ in 0..200 {
        if !script.code_runs.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(edge(&db, &id).phase, "editing");
    assert_eq!(task_of(&db, &display).status, t::STATUS_IN_PROGRESS);

    let report = crate::harness_session::stop(&db, &id).unwrap();
    assert_eq!(report["status"], "stopped");
    assert!(!is_driving(&id));
    let row = edge(&db, &id);
    assert_eq!(row.phase, "stopped");
    assert_eq!(
        row.blocked_reason.as_deref(),
        Some("stopped on request during editing")
    );
    assert_eq!(task_of(&db, &display).status, t::STATUS_TO_DO);
    let session = db.with_conn(|c| registry::get(c, &id)).unwrap().unwrap();
    assert_eq!(session.status, registry::STATUS_STOPPED);
    assert_eq!(script.publishes.load(Ordering::SeqCst), 0);
    // Stopping twice is harmless.
    assert_eq!(
        crate::harness_session::stop(&db, &id).unwrap()["already_finished"],
        true
    );
}

#[tokio::test]
async fn a_message_sent_mid_flight_reaches_the_next_coder_turn_once() {
    let db = db();
    let script = Arc::new(Script {
        ci: Mutex::new(VecDeque::from([Ci::Failed, Ci::Passed])),
        ..Default::default()
    });
    // Queue before the machine reaches its first edit by sending right after the spawn.
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    let reply = crate::harness_session::send(
        &db,
        &id,
        "use tabs, not spaces",
        None,
        crate::harness_session::answer::Answerer::Owner,
    );
    // The machine may already have taken its first turn on a fast run; both orders are valid.
    let first_had_it = reply.is_ok() && {
        finished(&id).await;
        script.code_runs.lock().unwrap()[0]
            .steering
            .contains(&"The owner: use tabs, not spaces".to_string())
    };
    finished(&id).await;
    let runs = script.code_runs.lock().unwrap();
    let carriers = runs.iter().filter(|r| !r.steering.is_empty()).count();
    if reply.is_ok() {
        assert_eq!(carriers, 1, "taken exactly once");
        assert!(first_had_it || runs[1].steering == ["The owner: use tabs, not spaces"]);
    }
}

#[tokio::test]
async fn steering_sent_while_the_coder_runs_goes_to_the_following_turn_and_a_finished_session_refuses()
 {
    let db = db();
    let gate = Arc::new(tokio::sync::Notify::new());
    let script = Arc::new(Script {
        gate: Some(gate.clone()),
        ci: Mutex::new(VecDeque::from([Ci::Failed, Ci::Passed])),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    for _ in 0..200 {
        if !script.code_runs.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let sent = send(&db, &id, "also add a test", false).unwrap();
    assert_eq!(sent["pending"], 1);
    assert_eq!(sent["applies"], "after the current coder turn");
    gate.notify_one();
    for _ in 0..200 {
        if script.code_runs.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    gate.notify_one();
    finished(&id).await;
    let runs = script.code_runs.lock().unwrap();
    assert!(runs[0].steering.is_empty());
    assert_eq!(runs[1].steering, ["The owner: also add a test"]);
    assert!(events(&db, &id).iter().any(|(k, _)| k == "steering_queued"));
    assert!(
        events(&db, &id)
            .iter()
            .any(|(k, _)| k == "steering_applied")
    );
    assert!(
        send(&db, &id, "more", false)
            .unwrap_err()
            .to_string()
            .contains("has finished")
    );
}

#[tokio::test]
async fn a_model_resting_in_lane_health_is_skipped_and_the_router_order_is_kept() {
    let db = db();
    hq_db::lane_health::record_cooldown(
        &db,
        "local",
        &machine::model_lane("model-a"),
        "quota",
        "limit",
        None,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    let script = Arc::new(Script {
        models: vec!["model-a".into(), "model-b".into(), "model-c".into()],
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;
    let runs = script.code_runs.lock().unwrap();
    assert_eq!(runs[0].model.as_deref(), Some("model-b"));
    assert_eq!(edge(&db, &id).model.as_deref(), Some("model-b"));
}

#[tokio::test]
async fn a_refused_model_is_rested_and_the_next_one_runs() {
    let db = db();
    let script = Arc::new(Script {
        models: vec!["model-a".into(), "model-b".into()],
        code_results: Mutex::new(VecDeque::from([Err(anyhow::Error::new(
            ModelUnavailable {
                model: "model-a".into(),
                kind: Kind::Quota,
                message: "429".into(),
            },
        ))])),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;
    let tried: Vec<_> = script
        .code_runs
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.model.clone().unwrap())
        .collect();
    assert_eq!(tried, ["model-a", "model-b"]);
    let resting = hq_db::lane_health::active_for(
        &db,
        "local",
        &machine::model_lane("model-a"),
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    assert_eq!(resting.unwrap().kind, "quota");
    assert_eq!(edge(&db, &id).phase, "ready_for_review");
    assert!(events(&db, &id).iter().any(|(k, _)| k == "lane_cooldown"));
}

#[tokio::test]
async fn when_every_model_is_resting_the_session_blocks_and_names_them() {
    let db = db();
    for m in ["model-a", "model-b"] {
        hq_db::lane_health::record_cooldown(
            &db,
            "local",
            &machine::model_lane(m),
            "auth",
            "refused",
            None,
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
    }
    let script = Arc::new(Script {
        models: vec!["model-a".into(), "model-b".into()],
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;
    let reason = edge(&db, &id).blocked_reason.unwrap();
    assert!(
        reason.contains("every coder model is resting")
            && reason.contains("model-a")
            && reason.contains("model-b"),
        "{reason}"
    );
    assert!(script.code_runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unreadable_lane_health_row_stops_the_session_instead_of_passing_as_healthy() {
    let db = db();
    // A row the reader cannot decode (text where a timestamp belongs) for model-a's lane only,
    // so the session's own start check still passes and the failure is in the coder step.
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO lane_health (host, harness, cooldown_until, reason, kind, updated_at) \
             VALUES ('local', ?1, 'garbage', 'r', 'quota', 0)",
            [machine::model_lane("model-a")],
        )?;
        Ok(())
    })
    .unwrap();
    let script = Arc::new(Script {
        models: vec!["model-a".into(), "model-b".into()],
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    finished(&id).await;
    let reason = edge(&db, &id).blocked_reason.unwrap();
    assert!(reason.contains("could not read the health"), "{reason}");
    assert!(script.code_runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_repository_comes_from_the_argument_the_task_or_the_prompt() {
    let db = db();
    let display = task(&db);
    let id = start(
        &db,
        Arc::new(Script::default()),
        json!({ "harness": "hq-edge", "task_id": display }),
    )
    .await
    .unwrap();
    assert_eq!(edge(&db, &id).repo, "example/app");
    finished(&id).await;
    assert_eq!(
        repo_for(
            &json!({ "prompt": "please fix https://github.com/octo/widgets.git soon" }),
            ""
        )
        .unwrap(),
        "octo/widgets"
    );
    assert!(repo_for(&json!({ "prompt": "fix the thing" }), "").is_err());
    assert!(repo_for(&json!({ "repo": "not a repo" }), "").is_err());
    for bad in ["o/..", "o/.hidden", "-o/r", "o/r/x"] {
        assert!(repo_for(&json!({ "repo": bad }), "").is_err(), "{bad}");
    }
}

#[tokio::test]
async fn a_repository_the_owner_did_not_allow_and_a_remote_host_are_refused_before_anything_exists()
{
    let db = db();
    let refused = start(
        &db,
        Arc::new(Script::default()),
        prompt_args(json!({ "repo": "other/thing" })),
    )
    .await
    .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("not a repository HQ may publish to")
    );
    let remote = start(
        &db,
        Arc::new(Script::default()),
        prompt_args(json!({ "host": "laptop" })),
    )
    .await
    .unwrap_err();
    assert!(remote.to_string().contains("\"local\" only"));
    assert!(
        db.with_conn(|c| registry::list(c, None, 10))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_resting_hq_edge_lane_refuses_a_start() {
    let db = db();
    hq_db::lane_health::record_cooldown(
        &db,
        "local",
        HARNESS,
        "quota",
        "limit",
        None,
        chrono::Utc::now().timestamp(),
    )
    .unwrap();
    let err = start(&db, Arc::new(Script::default()), prompt_args(json!({})))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("hq-edge is resting"));
}

#[tokio::test]
async fn the_session_shows_in_list_status_and_events_through_the_ordinary_tools() {
    let db = db();
    let gate = Arc::new(tokio::sync::Notify::new());
    let script = Arc::new(Script {
        gate: Some(gate.clone()),
        ..Default::default()
    });
    let id = start(&db, script.clone(), prompt_args(json!({})))
        .await
        .unwrap();
    for _ in 0..200 {
        if !script.code_runs.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let listed = crate::harness_session::list_live(&db, &Default::default()).unwrap();
    assert!(listed.iter().any(|(row, live)| row.id == id
        && matches!(live, Some(crate::harness_session::Liveness::Alive(_)))));
    let status = crate::harness_session::status(&db, &id).unwrap();
    assert_eq!(status["edge"]["phase"], "editing");
    assert_eq!(status["edge"]["driving"], true);
    let feed = crate::harness_session::events::read(
        &db,
        &crate::harness_session::events::Scope::Sessions(vec![id.clone()]),
        &Default::default(),
        None,
        50,
    )
    .unwrap();
    let kinds: Vec<_> = feed["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_string())
        .collect();
    assert!(
        kinds.contains(&"spawned".to_string()) && kinds.contains(&"phase".to_string()),
        "{kinds:?}"
    );
    gate.notify_one();
    finished(&id).await;
    let after = crate::harness_session::status(&db, &id).unwrap();
    assert_eq!(after["edge"]["phase"], "ready_for_review");
    assert_eq!(
        after["edge"]["pr_url"],
        "https://github.com/example/app/pull/7"
    );
}

#[tokio::test]
async fn a_takeover_continues_the_named_branch_at_its_commit_and_keeps_the_one_pull_request() {
    let db = db();
    let script = Arc::new(Script::default());
    let pr = "https://github.com/example/app/pull/3";
    let id = start(
        &db,
        script.clone(),
        prompt_args(json!({ "branch": "hq/tk-9", "start_sha": "abc1234def", "pr_url": pr })),
    )
    .await
    .unwrap();
    finished(&id).await;
    let row = edge(&db, &id);
    assert_eq!(row.branch, "hq/tk-9");
    assert_eq!(row.start_sha.as_deref(), Some("abc1234def"));
    assert_eq!(
        *script.resumed.lock().unwrap(),
        [("hq/tk-9".to_string(), "abc1234def".to_string())]
    );
    // The session published to that same branch, so GitHub updates the pull request that exists.
    assert_eq!(script.publishes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_takeover_with_a_foreign_branch_commit_or_pull_request_is_refused() {
    let db = db();
    for extra in [
        json!({ "branch": "main" }),
        json!({ "branch": "hq/../x" }),
        json!({ "branch": "hq/tk-9", "start_sha": "not-hex" }),
        json!({ "start_sha": "abc1234" }),
        json!({ "branch": "hq/tk-9", "pr_url": "https://github.com/other/repo/pull/1" }),
        json!({ "branch": "hq/tk-9", "pr_url": "https://github.com/example/app/pull/x" }),
    ] {
        let err = start(&db, Arc::new(Script::default()), prompt_args(extra.clone()))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("must") || err.contains("needs"),
            "{extra}: {err}"
        );
    }
}

#[tokio::test]
async fn a_takeover_that_cannot_reach_its_branch_blocks_with_the_reason() {
    struct NoResume(Script);
    let db = db();
    // The default `resume_branch` refuses; a plain session never calls it.
    #[async_trait]
    impl Steps for NoResume {
        async fn clone_repo(&self, w: &str, r: &str, _base: Option<&str>) -> Result<PathBuf> {
            self.0.clone_repo(w, r, _base).await
        }
        fn models(&self) -> Vec<String> {
            vec![]
        }
        async fn code(&self, run: CoderRun) -> Result<CoderDone> {
            self.0.code(run).await
        }
        async fn publish(&self, p: Publish<'_>) -> Result<String> {
            self.0.publish(p).await
        }
        async fn ci(&self, r: &str, b: &str) -> Result<Ci> {
            self.0.ci(r, b).await
        }
        async fn ci_tail(&self, r: &str, b: &str) -> Result<String> {
            self.0.ci_tail(r, b).await
        }
    }
    let env = Env {
        steps: Arc::new(NoResume(Script::default())),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with(
        &db,
        &prompt_args(json!({ "branch": "hq/tk-9", "start_sha": "abc1234" })),
        env,
    )
    .await
    .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    finished(&id).await;
    let row = edge(&db, &id);
    assert_eq!(row.phase, "blocked");
    assert!(
        row.blocked_reason
            .unwrap()
            .contains("could not continue hq/tk-9"),
    );
}

#[tokio::test]
async fn coder_emitting_local_build_needed_after_publish_escalates_immediately_at_block_time() {
    use super::escalate::{Escalator, reason};
    use std::sync::Mutex;

    struct RecordingEscalator {
        promoted: Mutex<Vec<(String, String)>>,
    }
    #[async_trait]
    impl Escalator for RecordingEscalator {
        async fn reachable_host(&self) -> Option<String> {
            Some("laptop".into())
        }
        async fn promote(&self, session_id: &str, host: &str) -> Result<Value> {
            self.promoted
                .lock()
                .unwrap()
                .push((session_id.into(), host.into()));
            Ok(json!({ "handover": "moved", "to_session": "hs-laptop-42" }))
        }
    }

    let db = db();
    let task = task(&db);
    let script = Script::default();
    // First edit succeeds and publishes a PR, CI fails, then the fix coder emits local_build_needed.
    *script.ci.lock().unwrap() = vec![Ci::Failed].into();
    *script.code_results.lock().unwrap() = vec![
        Ok(CoderDone {
            summary: "initial edit".into(),
            model: "m".into(),
            tokens_in: 10,
            tokens_out: 5,
            cost_usd: 0.01,
        }),
        Ok(CoderDone {
            summary: reason("needs Xcode to build iOS target"),
            model: "m".into(),
            tokens_in: 10,
            tokens_out: 5,
            cost_usd: 0.01,
        }),
    ]
    .into();
    let esc = Arc::new(RecordingEscalator {
        promoted: Mutex::default(),
    });
    let env = Env {
        steps: Arc::new(script),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with_escalator(
        &db,
        &json!({ "repo": "example/app", "task_id": task, "prompt": "fix iOS build" }),
        env,
        Some(esc.clone()),
    )
    .await
    .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    finished(&id).await;
    // Machine escalated immediately at block time without waiting for supervisor sweep.
    let calls = esc.promoted.lock().unwrap().clone();
    assert_eq!(calls, vec![(id.clone(), "laptop".into())]);
    let row = edge(&db, &id);
    assert_eq!(row.phase, "handed_over");
}

#[tokio::test]
async fn coder_emitting_local_build_needed_before_publish_parks_for_branch_without_publishing() {
    use super::escalate::{Escalator, WAITING_ON_BRANCH, reason};
    use std::sync::Mutex;

    struct NeverPromote {
        calls: Mutex<usize>,
    }
    #[async_trait]
    impl Escalator for NeverPromote {
        async fn reachable_host(&self) -> Option<String> {
            Some("laptop".into())
        }
        async fn promote(&self, _session_id: &str, _host: &str) -> Result<Value> {
            *self.calls.lock().unwrap() += 1;
            Ok(json!({ "handover": "moved", "to_session": "hs-x" }))
        }
    }

    let db = db();
    let task_id = task(&db);
    let script = Script::default();
    *script.code_results.lock().unwrap() = vec![Ok(CoderDone {
        summary: reason("requires local macOS SDK"),
        model: "m".into(),
        tokens_in: 10,
        tokens_out: 5,
        cost_usd: 0.01,
    })]
    .into();
    let esc = Arc::new(NeverPromote {
        calls: Mutex::new(0),
    });
    let env = Env {
        steps: Arc::new(script),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with_escalator(
        &db,
        &json!({ "repo": "example/app", "task_id": task_id, "prompt": "build macOS app" }),
        env,
        Some(esc.clone()),
    )
    .await
    .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    finished(&id).await;
    assert_eq!(*esc.calls.lock().unwrap(), 0);
    let row = edge(&db, &id);
    assert_eq!(row.phase, "blocked");
    assert!(row.pr_url.is_none());
    let t = db
        .with_conn(|c| hq_db::tasks::get_task(c, &task_id))
        .unwrap()
        .unwrap();
    assert_eq!(t.waiting_on.as_deref(), Some(WAITING_ON_BRANCH));
}

#[tokio::test]
async fn live_activity_logs_are_served_by_tail_log_and_logs_since_with_cursor() {
    let db = db();
    let gate = Arc::new(tokio::sync::Notify::new());
    let script = Script {
        gate: Some(gate.clone()),
        ci: Mutex::new(vec![Ci::Running, Ci::Passed].into()),
        ..Default::default()
    };
    let env = Env {
        steps: Arc::new(script),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with(
        &db,
        &json!({ "repo": "example/app", "prompt": "fix the plant log" }),
        env,
    )
    .await
    .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();

    // Wait until the machine reaches `editing` and pauses on the gate.
    for _ in 0..200 {
        if edge(&db, &id).phase == "editing" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // While running, `logs_since` with "" returns timestamped activity lines and a cursor.
    let first = crate::harness_session::logs_since(&db, &id, "", 50).unwrap();
    assert_eq!(first["source"], "live");
    let first_lines: Vec<String> = first["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        first_lines.iter().any(|l| l.contains("cloning")),
        "expected cloning phase in live logs: {first_lines:?}"
    );
    assert!(
        first_lines.iter().any(|l| l.contains("editing")),
        "expected editing phase in live logs: {first_lines:?}"
    );
    let cursor = first["next"].as_str().unwrap().to_string();
    assert!(!cursor.is_empty());

    // Calling again immediately with `cursor` returns no duplicate lines.
    let empty = crate::harness_session::logs_since(&db, &id, &cursor, 50).unwrap();
    assert_eq!(empty["lines"].as_array().unwrap().len(), 0);
    assert_eq!(empty["next"], cursor);

    // Let the machine finish publishing and CI.
    gate.notify_one();
    finished(&id).await;

    // `tail_log` returns the full activity log including publish + CI + ready_for_review.
    let tail = crate::harness_session::tail_log(&db, &id, 100).unwrap();
    let tail_lines: Vec<String> = tail["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        tail_lines.iter().any(|l| l.contains("publishing")),
        "expected publishing phase: {tail_lines:?}"
    );
    assert!(
        tail_lines
            .iter()
            .any(|l| l.contains("https://github.com/example/app/pull/7")),
        "expected PR url in publish log: {tail_lines:?}"
    );
    assert!(
        tail_lines
            .iter()
            .any(|l| l.contains("ci") && l.contains("passed")),
        "expected CI summary in logs: {tail_lines:?}"
    );
    assert!(
        tail_lines.iter().any(|l| l.contains("ready_for_review")),
        "expected ready_for_review line: {tail_lines:?}"
    );
    // Also persisted as the session snapshot for post-restart reads.
    let snap = db
        .with_conn(|c| registry::last_snapshot(c, &id))
        .unwrap()
        .unwrap_or_default();
    assert!(
        snap.contains("ready_for_review"),
        "snapshot missing logs: {snap}"
    );
}

#[tokio::test]
async fn terminal_states_set_edge_terminal_wake_on_watched_sessions() {
    let db = db();
    let thread = db
        .with_conn(|c| Ok(hq_db::chat::create_thread(c, "EdgeWake", "user", "user")?.thread_id))
        .unwrap();
    let watch = || {
        Some(crate::harness_session::NewWatch {
            thread: &thread,
            drive: true,
        })
    };

    // 1. ready_for_review
    let env = Env {
        steps: Arc::new(Script::default()),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let report = spawn_with_watch(
        &db,
        &json!({
            "repo": "example/app",
            "goal": "Fix the plant log truncation bug in src/log.rs",
            "done_criteria": "Unit test passes and CI is green on the pull request"
        }),
        env,
        watch(),
    )
    .await
    .unwrap();
    let ready_id = report["session_id"].as_str().unwrap().to_string();
    finished(&ready_id).await;
    let ready_row = db
        .with_conn(|c| registry::get(c, &ready_id))
        .unwrap()
        .unwrap();
    assert_eq!(
        ready_row.pm_wake.as_deref(),
        Some(registry::WAKE_EDGE_TERMINAL),
        "ready_for_review must set WAKE_EDGE_TERMINAL"
    );

    // 2. blocked (clone failure)
    let env_fail = Env {
        steps: Arc::new(Script {
            clone_error: Some("out-of-scope edit in .github/workflows/ci.yml".into()),
            ..Default::default()
        }),
        allowed_repos: vec!["example/app".into()],
        limits: limits(),
    };
    let fail_report = spawn_with_watch(
        &db,
        &json!({
            "repo": "example/app",
            "goal": "Fix the plant log truncation bug in src/log.rs",
            "done_criteria": "Unit test passes and CI is green on the pull request"
        }),
        env_fail,
        watch(),
    )
    .await
    .unwrap();
    let blocked_id = fail_report["session_id"].as_str().unwrap().to_string();
    finished(&blocked_id).await;
    let blocked_row = db
        .with_conn(|c| registry::get(c, &blocked_id))
        .unwrap()
        .unwrap();
    assert_eq!(
        blocked_row.pm_wake.as_deref(),
        Some(registry::WAKE_EDGE_TERMINAL),
        "blocked must set WAKE_EDGE_TERMINAL"
    );
}

fn machine_with_gate(db: &Arc<Database>, gate: Arc<progress::NetworkGate>) -> Machine {
    db.with_conn(|c| {
        hq_db::edge_sessions::insert(
            c,
            "hs-edge-gate",
            "example/app",
            "hq/gate",
            None,
            "cloning",
            3,
        )
    })
    .unwrap();
    Machine {
        db: db.clone(),
        steps: Arc::new(Script::default()),
        limits: limits(),
        session_id: "hs-edge-gate".into(),
        escalator: None,
        network: gate,
    }
}

#[tokio::test]
async fn a_failure_after_the_network_drops_waits_and_retries_the_operation() {
    let db = db();
    let gate = Arc::new(progress::NetworkGate::default());
    let m = Arc::new(machine_with_gate(&db, gate.clone()));
    let calls = Arc::new(AtomicUsize::new(0));
    let (m2, g2, c2) = (m.clone(), gate.clone(), calls.clone());
    let run = tokio::spawn(async move {
        m2.online_retry(Phase::Cloning, || {
            let (g, c) = (g2.clone(), c2.clone());
            async move {
                if c.fetch_add(1, Ordering::SeqCst) == 0 {
                    g.set_online(false);
                    bail!("connection reset by peer");
                }
                Ok(7)
            }
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "paused, not retried yet");
    assert!(!run.is_finished());
    gate.set_online(true);
    let out = run.await.unwrap();
    assert_eq!(out.ok().unwrap().unwrap(), 7);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_failure_while_online_is_reported_not_retried() {
    let db = db();
    let m = machine_with_gate(&db, Arc::new(progress::NetworkGate::default()));
    let calls = AtomicUsize::new(0);
    let out = m
        .online_retry(Phase::Publishing, || async {
            calls.fetch_add(1, Ordering::SeqCst);
            bail!("422 unprocessable") as Result<()>
        })
        .await;
    assert!(out.ok().unwrap().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_run_that_changes_nothing_reports_what_it_found_instead_of_blocking() {
    let db = db();
    let display = task(&db);
    let script = Arc::new(Script {
        unchanged: true,
        ..Script::default()
    });
    script.code_results.lock().unwrap().push_back(Ok(CoderDone {
        summary: "The form skips the check at app/form.ts:12.".into(),
        ..done("m")
    }));
    let id = start(
        &db,
        script.clone(),
        prompt_args(json!({ "task_id": display })),
    )
    .await
    .unwrap();
    finished(&id).await;
    let row = edge(&db, &id);
    assert_eq!(row.phase, "ready_for_review");
    assert_eq!(row.blocked_reason, None);
    assert_eq!(row.pr_url, None);
    assert_eq!(
        row.report.as_deref(),
        Some("The form skips the check at app/form.ts:12.")
    );
    assert!(!events(&db, &id).iter().any(|(k, _)| k == "blocked"));
    assert_eq!(task_of(&db, &display).status, t::STATUS_READY_FOR_REVIEW);
    assert_eq!(view(&db, &id).unwrap()["report"], row.report.unwrap());
}

#[tokio::test]
async fn work_that_names_another_branch_starts_only_once_it_says_which_to_start_from() {
    let db = db();
    let script = Arc::new(Script::default());
    let ask = json!({ "goal": "Fix the gate on branch feat/website-final-spec" });
    let e = start(&db, script.clone(), prompt_args(ask.clone()))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("base: \"feat/website-final-spec\""), "{e}");
    assert_eq!(script.clones.load(Ordering::SeqCst), 0);

    let mut args = prompt_args(ask);
    args["base"] = json!("feat/website-final-spec");
    let id = start(&db, script.clone(), args).await.unwrap();
    finished(&id).await;
    assert_eq!(
        script.bases.lock().unwrap().as_slice(),
        [Some("feat/website-final-spec".to_string())]
    );
    assert_eq!(
        script.code_runs.lock().unwrap()[0].source,
        "example/app at `feat/website-final-spec`"
    );
}

#[test]
fn only_a_branch_named_as_one_is_read_from_the_text() {
    for (text, want) in [
        ("audit origin/staging today", Some("staging")),
        (
            "verify the branch `fix/login-redirect`.",
            Some("fix/login-redirect"),
        ),
        ("push a new branch hq/fix-login", None),
        ("branch protection is off; fix feat of the parser", None),
        ("fix the login", None),
    ] {
        assert_eq!(branch_in(text).as_deref(), want, "{text}");
    }
    let base = |v: Value| base_for(&v, &["see branch feat/x"]);
    assert_eq!(base(json!({ "base": "default" })).unwrap(), None);
    assert!(base(json!({ "base": "../x" })).is_err());
}

#[path = "repair_tests.rs"]
mod repair;
