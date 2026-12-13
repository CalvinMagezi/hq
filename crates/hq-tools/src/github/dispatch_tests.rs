use super::*;
use crate::ask::{AskRunner, AskStart, RunnerCell};
use crate::github::app::{AppRecord, Store};
use crate::github::repos::SCAN_FILE;
use std::sync::{Mutex, OnceLock};

/// Records each question and leaves the reply running, as a real chat would while it works.
struct Recorder {
    db: Arc<Database>,
    questions: Mutex<Vec<String>>,
    untrusted: Mutex<Vec<bool>>,
    models: Mutex<Vec<Option<String>>>,
    budgets: Mutex<Vec<Option<f64>>>,
    presets: Mutex<Vec<bool>>,
    jobs: Mutex<Vec<Option<crate::ask::AskJob>>>,
}

#[async_trait::async_trait]
impl AskRunner for Recorder {
    async fn start(&self, req: &AskStart<'_>) -> Result<String> {
        let meta = json!({"source": {"kind": "mcp", "caller": req.caller}});
        self.db.with_conn(|c| {
            hq_db::chat::add_message_with_meta(c, req.thread_id, "user", req.question, Some(&meta))
                .map(|_| ())
        })?;
        self.questions
            .lock()
            .unwrap()
            .push(req.question.to_string());
        self.untrusted.lock().unwrap().push(req.untrusted);
        self.models
            .lock()
            .unwrap()
            .push(req.model.map(str::to_string));
        self.budgets.lock().unwrap().push(req.budget_usd);
        self.presets.lock().unwrap().push(req.worker_preset);
        self.jobs.lock().unwrap().push(req.job.cloned());
        Ok(format!("turn-{}", req.ask_id))
    }

    async fn turn_active(&self, _thread_id: &str) -> bool {
        true
    }
}

fn chat(db: &Arc<Database>) -> (RunnerCell, Arc<Recorder>) {
    let recorder = Arc::new(Recorder {
        db: db.clone(),
        questions: Mutex::new(Vec::new()),
        untrusted: Mutex::new(Vec::new()),
        models: Mutex::new(Vec::new()),
        budgets: Mutex::new(Vec::new()),
        presets: Mutex::new(Vec::new()),
        jobs: Mutex::new(Vec::new()),
    });
    let cell: RunnerCell = Arc::new(OnceLock::new());
    let as_dyn: Arc<dyn AskRunner> = recorder.clone();
    cell.set(as_dyn).ok();
    (cell, recorder)
}

/// Shadows the real entry point so these tests never read the developer's own App.
async fn dispatch(db: Arc<Database>, config: &HqConfig, runner: RunnerCell) -> Result<Outcome> {
    let nowhere = std::env::temp_dir().join(format!("hq-no-app-{}", uuid::Uuid::new_v4().simple()));
    let app = AppClient::new(Store::at(nowhere), "http://127.0.0.1:1/")?;
    dispatch_with(db, config, runner, &app).await
}

struct Connected {
    _dir: tempfile::TempDir,
    app: AppClient,
}

fn connected(confirmed: bool, needs_reconnect: bool, secrets: &[&str]) -> Connected {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("github"));
    store
        .save_record(&AppRecord {
            app_id: 1,
            client_id: "Iv-test".into(),
            slug: "hq-coder-abc".into(),
            owner_login: "o".into(),
            owner_id: 42,
            owner_name: None,
            installation_id: Some(9),
            repository_selection: Some("selected".into()),
            needs_reconnect,
            first_task_confirmed: confirmed,
        })
        .unwrap();
    let scanned = json!([{"repo": "o/r", "private": true, "default_branch": "main",
        "protected": false, "has_ci": true, "secrets": secrets, "previews": [], "unchecked": false}]);
    store
        .write_private(SCAN_FILE, scanned.to_string().as_bytes())
        .unwrap();
    let app = AppClient::new(store, "http://127.0.0.1:1/").unwrap();
    Connected { _dir: dir, app }
}

fn by_default() -> HqConfig {
    HqConfig::default()
}

#[test]
fn dispatch_is_on_by_default_and_arms_only_with_something_to_work_on() {
    let _active = worker_on();
    assert!(by_default().github_write.dispatch_tasks);
    let nowhere = tempfile::tempdir().unwrap();
    let empty = AppClient::new(
        Store::at(nowhere.path().join("github")),
        "http://127.0.0.1:1/",
    )
    .unwrap();
    assert!(!armed(&by_default(), &empty), "nothing connected");
    assert!(armed(&by_default(), &connected(true, false, &[]).app));
}

#[tokio::test]
async fn the_first_task_after_connecting_waits_for_the_owner() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    let c = connected(false, false, &[]);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);

    let held = dispatch_with(db.clone(), &by_default(), cell.clone(), &c.app)
        .await
        .unwrap();
    assert!(matches!(held, Outcome::AwaitingConfirmation(_)), "{held:?}");
    assert!(recorder.questions.lock().unwrap().is_empty());
    assert_eq!(task(&db, "tk-a").status, t::STATUS_TO_DO);
    let pending = hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending)
        .unwrap_or_default();
    let card = pending
        .iter()
        .find(|n| n.dedup_key.as_deref().is_some_and(is_first_task_key))
        .expect("first-task card emitted");
    assert_eq!(
        card.dedup_key.as_deref(),
        Some("edge-worker-dispatch-first-task#tk-a")
    );
    assert!(is_first_task_key(FIRST_TASK_KEY));
    assert!(!is_first_task_key("edge-worker-dispatch-first-task-other"));

    assert!(c.app.confirm_first_task().unwrap());
    let started = dispatch_with(db, &by_default(), cell, &c.app)
        .await
        .unwrap();
    assert!(matches!(started, Outcome::Started { .. }), "{started:?}");
}

#[tokio::test]
async fn a_flagged_repository_is_not_taken() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    let c = connected(true, false, &["FOO"]);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let outcome = dispatch_with(db, &by_default(), cell, &c.app)
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Idle);
    assert!(recorder.questions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_dead_connection_takes_nothing_even_with_a_config_list() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    let c = connected(true, true, &[]);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let outcome = dispatch_with(db, &on(), cell, &c.app).await.unwrap();
    assert_eq!(outcome, Outcome::Idle);
    assert!(recorder.questions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_config_list_does_not_narrow_the_apps_repositories() {
    let c = connected(true, false, &[]);
    let mut listed = by_default();
    listed.github_write.repos = vec!["o/other".into()];
    assert_eq!(allowed_repos(&listed, &c.app), ["o/r"]);
    assert_eq!(allowed_repos(&by_default(), &c.app), ["o/r"]);
}

fn no_chat() -> RunnerCell {
    Arc::new(OnceLock::new())
}

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'W')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db
}

fn add(db: &Database, id: &str, tags: &[&str], assignees: &[&str], priority: Option<&str>) {
    add_about(db, id, tags, assignees, priority, "Work in O/R, please.");
}

fn add_about(
    db: &Database,
    id: &str,
    tags: &[&str],
    assignees: &[&str],
    priority: Option<&str>,
    description: &str,
) {
    let tags: Vec<String> = tags.iter().map(|s| s.to_string()).collect();
    let assignees: Vec<String> = assignees.iter().map(|s| s.to_string()).collect();
    db.with_conn(|c| {
        t::create_task(
            c,
            id,
            "in-1",
            &t::NewTask {
                title: id,
                description,
                tags: &tags,
                assignees: &assignees,
                priority,
                created_by: "test",
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();
}

fn set_status(db: &Database, id: &str, status: &str) {
    let patch = t::TaskPatch {
        status: Some(status.into()),
        ..Default::default()
    };
    db.with_conn(|c| t::update_task(c, id, &patch, None))
        .unwrap();
}

fn task(db: &Database, id: &str) -> t::Task {
    db.with_conn(|c| t::get_task(c, id)).unwrap().unwrap()
}

fn next(db: &Database) -> Option<String> {
    db.with_conn(|c| candidates(c, &["o/r".to_string()]))
        .unwrap()
        .into_iter()
        .next()
        .map(|t| t.id)
}

fn on() -> HqConfig {
    let mut config = HqConfig::default();
    config.github_write.repos = vec!["o/r".into()];
    config.github_write.dispatch_tasks = true;
    config
}

fn worker_on() -> crate::skill_model::shipped::ActiveGuard {
    crate::skill_model::shipped::set_active_for_this_thread(Some(&[WORKER_SKILL]))
}

fn claim(db: &Database, id: &str) {
    db.with_conn(|c| {
        let who = t::LeaseIdentity {
            actor: "hq",
            harness: "native",
            external_session_ref: "hq",
            ..Default::default()
        };
        t::claim(c, id, &who, 900, false).map(|_| ())
    })
    .unwrap();
}

fn settle_all(db: &Database, error: &str) {
    db.with_conn(|c| asks::fail_all_pending(c, error)).unwrap();
}

#[test]
fn the_most_urgent_free_worker_task_is_taken() {
    let db = db();
    add(&db, "tk-other", &["chores"], &[], Some("urgent"));
    add(
        &db,
        "tk-theirs",
        &[DISPATCH_TAG],
        &["someone"],
        Some("urgent"),
    );
    add(
        &db,
        "tk-shared",
        &[DISPATCH_TAG],
        &["someone", HQ_ASSIGNEE],
        Some("urgent"),
    );
    add(&db, "tk-low", &[DISPATCH_TAG], &[], Some("low"));
    add(
        &db,
        "tk-high",
        &[DISPATCH_TAG],
        &[HQ_ASSIGNEE],
        Some("high"),
    );
    assert_eq!(next(&db).as_deref(), Some("tk-high"));
    set_status(&db, "tk-high", t::STATUS_READY_FOR_REVIEW);
    assert_eq!(next(&db).as_deref(), Some("tk-low"));
}

#[test]
fn a_blocked_task_is_not_taken() {
    let db = db();
    add(&db, "tk-first", &["chores"], &[], None);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    db.with_conn(|c| t::add_dependency(c, "tk-a", "tk-first", "test"))
        .unwrap();
    assert!(next(&db).is_none());
}

#[test]
fn the_repository_must_be_named_as_a_whole_word() {
    let db = db();
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let elsewhere = db
        .with_conn(|c| candidates(c, &["someone/else".to_string()]))
        .unwrap();
    assert!(elsewhere.is_empty());
    assert!(
        next(&db).is_some(),
        "the repository match ignores case and a full stop"
    );
    for near_miss in ["Fix o/r2 please", "See xo/r", "In o/r-other", "o/rbar"] {
        let db = self::db();
        add_about(&db, "tk-b", &[DISPATCH_TAG], &[], None, near_miss);
        assert!(next(&db).is_none(), "{near_miss}");
    }
    let db = self::db();
    add_about(
        &db,
        "tk-c",
        &[DISPATCH_TAG],
        &[],
        None,
        "repo: https://github.com/x (o/r)",
    );
    assert!(next(&db).is_some());
}

#[tokio::test]
async fn dispatch_stays_off_without_the_switch_an_active_worker_skill_or_a_chat() {
    let db = Arc::new(db());
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let (cell, _) = chat(&db);
    let mut no_switch = on();
    no_switch.github_write.dispatch_tasks = false;
    let active = worker_on();
    assert_eq!(
        dispatch(db.clone(), &no_switch, cell.clone())
            .await
            .unwrap(),
        Outcome::Off
    );
    assert_eq!(
        dispatch(db.clone(), &on(), no_chat()).await.unwrap(),
        Outcome::Off,
        "no chat to work in"
    );
    drop(active);
    let _inactive = crate::skill_model::shipped::set_active_for_this_thread(Some(&[]));
    assert_eq!(dispatch(db, &on(), cell).await.unwrap(), Outcome::Off);
}

#[tokio::test]
async fn a_task_is_asked_about_once_and_the_worker_waits_for_the_reply() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    assert_eq!(
        dispatch(db.clone(), &on(), cell.clone()).await.unwrap(),
        Outcome::Idle
    );
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    add(&db, "tk-b", &[DISPATCH_TAG], &[], None);
    let first = dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    let Outcome::Started { task, .. } = first else {
        panic!("expected a start, got {first:?}");
    };
    let question = recorder.questions.lock().unwrap()[0].clone();
    assert_eq!(
        question,
        format!(
            "Load the {WORKER_SKILL} skill with load_skill and follow it to work HQ task {task} end to end."
        )
    );
    assert_eq!(*recorder.models.lock().unwrap(), [None], "the chat's chain");
    assert_eq!(
        *recorder.untrusted.lock().unwrap(),
        [true],
        "the reply starts under the untrusted-content policy"
    );
    // An edit before the reply claims the task does not start a second one.
    db.with_conn(|c| t::add_comment(c, "tk-a", "owner", "also this", None))
        .unwrap();
    set_status(&db, "tk-a", t::STATUS_TO_DO);
    let again = dispatch(db, &on(), cell).await.unwrap();
    assert!(matches!(again, Outcome::Busy(_)), "{again:?}");
    assert_eq!(recorder.questions.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_reply_that_ended_without_the_task_parks_it_and_the_queue_moves_on() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], Some("high"));
    add(&db, "tk-b", &[DISPATCH_TAG], &[], Some("low"));
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    settle_all(&db, "provider error");
    let next = dispatch(db.clone(), &on(), cell).await.unwrap();
    assert!(matches!(next, Outcome::Started { .. }), "{next:?}");
    assert_eq!(recorder.questions.lock().unwrap().len(), 2);
    let parked = task(&db, "tk-a");
    assert_eq!(parked.status, t::STATUS_BLOCKED);
    assert!(parked.tags.iter().any(|g| g == PARKED_TAG));
    assert!(
        parked
            .blocked_reason
            .unwrap_or_default()
            .contains("provider error")
    );
}

#[tokio::test]
async fn a_task_the_worker_left_in_progress_is_parked_once_its_lease_is_gone() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, _) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    claim(&db, "tk-a");
    settle_all(&db, "the reply ended");
    let held = dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    assert_eq!(held, Outcome::Busy(task(&db, "tk-a").display_id));
    db.with_conn(|c| {
        c.execute(
            "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', '-1 day')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        dispatch(db.clone(), &on(), cell).await.unwrap(),
        Outcome::Idle
    );
    assert_eq!(task(&db, "tk-a").status, t::STATUS_BLOCKED);
    let notes = hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending)
        .unwrap_or_default();
    assert!(
        notes.iter().any(|n| n.source_task == INBOX_SOURCE),
        "the owner is told"
    );
}

#[tokio::test]
async fn a_task_the_owner_moved_to_in_progress_is_left_alone() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, _) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    set_status(&db, "tk-a", t::STATUS_IN_PROGRESS);
    for _ in 0..2 {
        let tick = dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
        assert!(matches!(tick, Outcome::Busy(_)), "{tick:?}");
    }
    assert_eq!(task(&db, "tk-a").status, t::STATUS_IN_PROGRESS);
}

#[test]
fn a_github_url_names_its_repository() {
    for text in [
        "https://github.com/O/R",
        "see https://github.com/o/r/issues/3.",
        "clone github.com/o/r.git",
    ] {
        let db = self::db();
        add_about(&db, "tk-u", &[DISPATCH_TAG], &[], None, text);
        assert!(next(&db).is_some(), "{text}");
    }
    let db = self::db();
    add_about(
        &db,
        "tk-v",
        &[DISPATCH_TAG],
        &[],
        None,
        "https://github.com/o/r2",
    );
    assert!(next(&db).is_none());
}

#[test]
fn scoped_connections_cannot_queue_work_or_rewrite_queued_tasks() {
    let queue = vec![DISPATCH_TAG.to_uppercase()];
    let other = vec!["chores".to_string()];
    assert!(refuse_queue_write(true, Some(&queue), &[], false).is_err());
    assert!(refuse_queue_write(true, None, &queue, true).is_err());
    assert!(
        refuse_queue_write(true, Some(&queue), &queue, false).is_ok(),
        "already queued"
    );
    assert!(refuse_queue_write(true, Some(&other), &other, true).is_ok());
    assert!(
        refuse_queue_write(false, Some(&queue), &[], true).is_ok(),
        "the owner may"
    );
}

#[tokio::test]
async fn a_parked_task_set_back_to_do_is_skipped_until_the_tag_is_removed() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    settle_all(&db, "provider error");
    assert_eq!(
        dispatch(db.clone(), &on(), cell.clone()).await.unwrap(),
        Outcome::Idle
    );
    set_status(&db, "tk-a", t::STATUS_TO_DO);
    assert_eq!(
        dispatch(db.clone(), &on(), cell.clone()).await.unwrap(),
        Outcome::Idle
    );
    assert_eq!(
        recorder.questions.lock().unwrap().len(),
        1,
        "the same text is not run again"
    );
    let unparked = t::TaskPatch {
        tags: Some(vec![DISPATCH_TAG.into()]),
        ..Default::default()
    };
    db.with_conn(|c| t::update_task(c, "tk-a", &unparked, None))
        .unwrap();
    // The owner unparks later than the park; timestamps have one-second resolution.
    db.with_conn(|c| {
        c.execute(
            "UPDATE tasks SET updated_at = datetime('now', '+1 minute') WHERE id = 'tk-a'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let again = dispatch(db, &on(), cell).await.unwrap();
    assert!(matches!(again, Outcome::Started { .. }), "{again:?}");
}

#[test]
fn a_restricted_caller_cannot_change_a_queued_tasks_tags() {
    let parked = vec![DISPATCH_TAG.to_string(), PARKED_TAG.to_string()];
    let queue = vec![DISPATCH_TAG.to_string()];
    assert!(
        refuse_queue_write(true, Some(&queue), &parked, false).is_err(),
        "unparking"
    );
    assert!(refuse_queue_write(true, Some(&[]), &queue, false).is_err());
    let reordered = vec![PARKED_TAG.to_uppercase(), DISPATCH_TAG.to_string()];
    assert!(refuse_queue_write(true, Some(&reordered), &parked, false).is_ok());
    assert!(
        refuse_queue_write(false, Some(&queue), &parked, false).is_ok(),
        "the owner may"
    );
}

#[tokio::test]
async fn the_driver_runs_on_the_configured_dispatch_model() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let mut config = on();
    config.github_write.dispatch_model = Some("anthropic-haiku".into());
    dispatch(db, &config, cell).await.unwrap();
    assert_eq!(
        *recorder.models.lock().unwrap(),
        [Some("anthropic-haiku".to_string())]
    );
}

#[tokio::test]
async fn every_task_runs_under_the_configured_budget() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let mut config = on();
    config.github_write.task_budget_usd = 0.2;
    dispatch(db, &config, cell).await.unwrap();
    assert_eq!(*recorder.budgets.lock().unwrap(), [Some(0.2)]);
    assert_eq!(
        *recorder.presets.lock().unwrap(),
        [true],
        "every queued task runs as the worker"
    );
}

fn declared(name: &str) -> hq_core::config::BackendsConfig {
    hq_core::config::BackendsConfig {
        primary: name.into(),
        backends: vec![hq_core::config::BackendEntry {
            name: name.into(),
            kind: hq_core::config::BackendKind::GithubCopilotCli,
            endpoint: None,
            credential_env: None,
            model: None,
            effort: None,
            wire: Default::default(),
            enabled: true,
            unix_socket: None,
            prompted_tools: false,
        }],
        ..Default::default()
    }
}

fn job_row<'a>(id: &'a str, budget_usd: f64, model: Option<&'a str>) -> coder_jobs::NewJob<'a> {
    coder_jobs::NewJob {
        task_id: id,
        repo: "o/r",
        budget_usd,
        credit_cap: None,
        model,
        origin_thread: None,
        budget_firm: false,
    }
}

#[tokio::test]
async fn a_job_runs_on_its_own_budget_and_model_and_carries_what_it_spent() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    db.with_conn(|c| {
        coder_jobs::ensure(c, &job_row("tk-a", 2.0, Some("copilot")))?;
        coder_jobs::add_spend(c, "tk-a", 0.5)
    })
    .unwrap();
    let mut config = on();
    config.backends = declared("copilot");
    dispatch(db.clone(), &config, cell).await.unwrap();
    assert_eq!(*recorder.budgets.lock().unwrap(), [Some(2.0)]);
    assert_eq!(
        *recorder.models.lock().unwrap(),
        [Some("copilot".to_string())]
    );
    let job = recorder.jobs.lock().unwrap()[0].clone().unwrap();
    assert_eq!((job.spent_usd, job.budget_usd), (0.5, 2.0));
    let row = db
        .with_conn(|c| coder_jobs::get(c, "tk-a"))
        .unwrap()
        .unwrap();
    assert_eq!(row.attempts, 1);
}

#[tokio::test]
async fn a_job_with_no_money_left_waits_without_a_turn() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    db.with_conn(|c| {
        coder_jobs::ensure(
            c,
            &coder_jobs::NewJob {
                budget_firm: true,
                ..job_row("tk-a", 0.1, None)
            },
        )?;
        coder_jobs::add_spend(c, "tk-a", 0.1)
    })
    .unwrap();
    dispatch(db.clone(), &on(), cell).await.unwrap();
    assert!(recorder.questions.lock().unwrap().is_empty());
    let held = task(&db, "tk-a");
    assert_eq!(held.status, t::STATUS_BLOCKED);
    assert!(held.blocked_reason.unwrap().contains("budget"));
}

#[tokio::test]
async fn a_job_stopped_by_its_limit_waits_at_once_with_the_reason() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, _) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    claim(&db, "tk-a");
    db.with_conn(|c| {
        // The owner named this budget, so HQ keeps to it.
        coder_jobs::set_limits(c, "tk-a", Some(0.5), None)?;
        coder_jobs::add_spend(c, "tk-a", 0.5)?;
        coder_jobs::set_stop_reason(c, "tk-a", coder_jobs::STOP_BUDGET)
    })
    .unwrap();
    settle_all(&db, "the reply ended");
    assert_eq!(
        dispatch(db.clone(), &on(), cell).await.unwrap(),
        Outcome::Idle,
        "no wait for the lease"
    );
    let held = task(&db, "tk-a");
    assert_eq!(held.status, t::STATUS_BLOCKED);
    assert!(held.blocked_reason.unwrap().contains("budget"));
}

fn money_job(db: &Database, id: &str, firm: bool, spent: f64, budget: f64) {
    add(db, id, &[DISPATCH_TAG], &[], None);
    db.with_conn(|c| {
        coder_jobs::ensure(
            c,
            &coder_jobs::NewJob {
                budget_firm: firm,
                ..job_row(id, budget, None)
            },
        )?;
        coder_jobs::add_spend(c, id, spent)
    })
    .unwrap();
}

fn job_of(db: &Database, id: &str) -> coder_jobs::Job {
    db.with_conn(|c| coder_jobs::get(c, id)).unwrap().unwrap()
}

#[tokio::test]
async fn a_budget_hq_manages_is_raised_a_step_and_the_job_starts() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    money_job(&db, "tk-a", false, 0.5, 0.5);
    dispatch(db.clone(), &on(), cell).await.unwrap();
    assert_eq!(
        recorder.questions.lock().unwrap().len(),
        1,
        "it was asked about"
    );
    assert_eq!(job_of(&db, "tk-a").budget_usd, 1.0);
    let notes = db.with_conn(|c| t::list_comments(c, "tk-a")).unwrap();
    assert!(notes.iter().any(|n| {
        n.body
            .contains("raised this job's budget from $0.50 to $1.00")
    }));
    // The job the run got carries the new limit.
    assert_eq!(
        recorder.jobs.lock().unwrap()[0].clone().unwrap().budget_usd,
        1.0
    );
}

#[tokio::test]
async fn a_budget_the_owner_named_waits_for_a_raise_and_is_never_parked() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    money_job(&db, "tk-a", true, 0.5, 0.5);
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    assert!(recorder.questions.lock().unwrap().is_empty());
    let held = task(&db, "tk-a");
    assert_eq!(held.status, t::STATUS_BLOCKED);
    assert!(held.blocked_reason.unwrap().starts_with(WAITING_FOR_BUDGET));
    assert!(
        !held.tags.iter().any(|g| g.eq_ignore_ascii_case(PARKED_TAG)),
        "no tag for the owner to remove by hand"
    );
    // Held, not retried on every tick.
    dispatch(db.clone(), &on(), cell).await.unwrap();
    assert!(recorder.questions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_managed_budget_at_the_owners_ceiling_waits_too() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, _) = chat(&db);
    let mut config = on();
    config.github_write.task_budget_max_usd = 1.0;
    money_job(&db, "tk-a", false, 1.0, 1.0);
    dispatch(db.clone(), &config, cell).await.unwrap();
    let held = task(&db, "tk-a");
    assert_eq!(held.status, t::STATUS_BLOCKED);
    assert!(held.blocked_reason.unwrap().contains("without you"));
    assert_eq!(job_of(&db, "tk-a").budget_usd, 1.0);
}

#[tokio::test]
async fn a_run_that_stopped_for_money_goes_on_when_hq_may_raise_it() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, _) = chat(&db);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    dispatch(db.clone(), &on(), cell.clone()).await.unwrap();
    claim(&db, "tk-a");
    db.with_conn(|c| {
        coder_jobs::add_spend(c, "tk-a", 0.5)?;
        coder_jobs::set_stop_reason(c, "tk-a", coder_jobs::STOP_BUDGET)
    })
    .unwrap();
    // A cut-off marker, so the test does not depend on the task changing within one second.
    settle_all(&db, asks::RESTART_REASON);
    dispatch(db.clone(), &on(), cell).await.unwrap();
    let job = job_of(&db, "tk-a");
    assert_eq!(job.budget_usd, 1.0);
    assert_eq!(job.stop_reason, None);
    let after = task(&db, "tk-a");
    assert_ne!(
        after.status,
        t::STATUS_BLOCKED,
        "{:?}",
        after.blocked_reason
    );
}

#[tokio::test]
async fn start_now_begins_work_immediately_and_does_not_double_start_against_a_tick() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    let c = connected(true, false, &[]);
    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);

    // While a tick holds TICK, start_now must not double-start.
    {
        let _tick_held = TICK.lock().await;
        let held = start_now(db.clone(), &by_default(), cell.clone(), &c.app)
            .await
            .unwrap();
        assert_eq!(held, Outcome::Idle);
        assert!(recorder.questions.lock().unwrap().is_empty());
    }

    // Once free, start_now starts the job in the same call.
    let started = start_now(db.clone(), &by_default(), cell, &c.app)
        .await
        .unwrap();
    assert!(matches!(started, Outcome::Started { .. }), "{started:?}");
    assert_eq!(recorder.questions.lock().unwrap().len(), 1);
    assert_eq!(job_of(&db, "tk-a").attempts, 1);
}

#[tokio::test]
async fn a_stale_manual_in_progress_task_does_not_block_the_queue_forever() {
    let _active = worker_on();
    let db = Arc::new(db());
    let (cell, recorder) = chat(&db);
    add(&db, "tk-manual", &[DISPATCH_TAG], &[], None);
    set_status(&db, "tk-manual", t::STATUS_IN_PROGRESS);
    // Age it past the lease TTL with no ask and no lease.
    db.with_conn(|c| {
        c.execute(
            "UPDATE tasks SET updated_at = datetime('now', '-1 day') WHERE id = 'tk-manual'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    add(&db, "tk-next", &[DISPATCH_TAG], &[], None);

    let next_display = task(&db, "tk-next").display_id;
    let tick = dispatch(db.clone(), &on(), cell).await.unwrap();
    assert!(
        matches!(tick, Outcome::Started { ref task, .. } if task == &next_display),
        "{tick:?}"
    );
    assert_eq!(recorder.questions.lock().unwrap().len(), 1);
    assert_eq!(
        task(&db, "tk-manual").status,
        t::STATUS_IN_PROGRESS,
        "owner's manual task is left untouched"
    );
}

#[test]
fn waiting_on_reports_every_queued_reason() {
    let db = Arc::new(db());
    let (live_runner, _) = chat(&db);
    let empty_runner: RunnerCell = Arc::new(OnceLock::new());
    let ok_app = connected(true, false, &[]);
    let unconfirmed_app = connected(false, false, &[]);
    let flagged_app = connected(true, false, &["DEPLOY_KEY"]);
    let nowhere = tempfile::tempdir().unwrap();
    let no_app = AppClient::new(
        Store::at(nowhere.path().join("github")),
        "http://127.0.0.1:1/",
    )
    .unwrap();

    add(&db, "tk-a", &[DISPATCH_TAG], &[], None);
    let tk = task(&db, "tk-a");

    // 1. Switch off
    let mut off = by_default();
    off.github_write.dispatch_tasks = false;
    let why = db
        .with_conn(|c| Ok(waiting_on(c, &off, &live_runner, &ok_app.app, &tk, None)))
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("switched off")),
        "{why:?}"
    );

    // 2. Skill not active (without worker_on guard)
    let _inactive = crate::skill_model::shipped::set_active_for_this_thread(Some(&[]));
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &ok_app.app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("not active")),
        "{why:?}"
    );
    drop(_inactive);

    let _active = worker_on();

    // 3. No runner
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &empty_runner,
                &ok_app.app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("no chat runner")),
        "{why:?}"
    );

    // 4. First-task confirmation
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &unconfirmed_app.app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("first-task")),
        "{why:?}"
    );

    // 5. Repository needs yes
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &flagged_app.app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("Allow card")),
        "{why:?}"
    );

    // 6. Repository not allowed
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &no_app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("not allowed")),
        "{why:?}"
    );

    // 7. Busy with another task
    add(&db, "tk-busy", &[DISPATCH_TAG], &[], None);
    set_status(&db, "tk-busy", t::STATUS_IN_PROGRESS);
    let busy_display = task(&db, "tk-busy").display_id;
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &ok_app.app,
                &tk,
                None,
            ))
        })
        .unwrap();
    assert!(
        why.as_deref()
            .is_some_and(|w| w.contains(&format!("busy with {busy_display}"))),
        "{why:?}"
    );
    set_status(&db, "tk-busy", t::STATUS_COMPLETE);

    // 8. Not due until
    db.with_conn(|c| {
        coder_jobs::ensure(
            c,
            &coder_jobs::NewJob {
                task_id: "tk-a",
                repo: "o/r",
                budget_usd: 0.5,
                credit_cap: None,
                model: None,
                origin_thread: None,
                budget_firm: false,
            },
        )?;
        coder_jobs::requeue(c, "tk-a", 600)
    })
    .unwrap();
    let job = job_of(&db, "tk-a");
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &ok_app.app,
                &tk,
                Some(&job),
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("not due until")),
        "{why:?}"
    );

    // 9. Budget
    db.with_conn(|c| coder_jobs::set_stop_reason(c, "tk-a", coder_jobs::STOP_BUDGET))
        .unwrap();
    let job = job_of(&db, "tk-a");
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &ok_app.app,
                &tk,
                Some(&job),
            ))
        })
        .unwrap();
    assert!(
        why.as_deref()
            .is_some_and(|w| w.contains(WAITING_FOR_BUDGET)),
        "{why:?}"
    );

    // 10. Parked
    park(&db, &tk, "stopped by test").unwrap();
    let parked_tk = task(&db, "tk-a");
    let why = db
        .with_conn(|c| {
            Ok(waiting_on(
                c,
                &by_default(),
                &live_runner,
                &ok_app.app,
                &parked_tk,
                Some(&job),
            ))
        })
        .unwrap();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("parked")),
        "{why:?}"
    );
}
