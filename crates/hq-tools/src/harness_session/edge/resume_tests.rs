//! Crash and network-drop resume from the SQLite checkpoints, the offline queue and the
//! `bytes_transferred` telemetry. A "crash" here is the driving task dying mid-step while the
//! registry still says running, which is what a restarted process finds.

use super::machine::{Ci, CoderDone, CoderRun, Limits, Publish, Steps};
use super::*;
use async_trait::async_trait;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// What outlives a crash: the scratch disk and the counters.
struct World {
    root: PathBuf,
    clones: AtomicUsize,
    codes: AtomicUsize,
    publishes: AtomicUsize,
    ci_calls: AtomicUsize,
    /// What `src/feature.rs` held when a fix started.
    seen_on_fix: Mutex<Option<String>>,
}

impl World {
    fn new(root: &std::path::Path) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_path_buf(),
            clones: Default::default(),
            codes: Default::default(),
            publishes: Default::default(),
            ci_calls: Default::default(),
            seen_on_fix: Default::default(),
        })
    }
}

/// One process's steps over the shared world.
struct Rig {
    world: Arc<World>,
    code_gate: Option<Arc<tokio::sync::Notify>>,
    ci_gate: Option<Arc<tokio::sync::Notify>>,
    ci: Mutex<VecDeque<Ci>>,
    publish_fails: AtomicBool,
}

impl Rig {
    fn new(world: &Arc<World>) -> Self {
        Self {
            world: world.clone(),
            code_gate: None,
            ci_gate: None,
            ci: Default::default(),
            publish_fails: AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl Steps for Rig {
    async fn clone_repo(
        &self,
        workspace: &str,
        _repo: &str,
        _base: Option<&str>,
    ) -> Result<PathBuf> {
        self.world.clones.fetch_add(1, Ordering::SeqCst);
        let dir = self.world.root.join(workspace).join("app");
        std::fs::create_dir_all(dir.join("src"))?;
        std::fs::write(dir.join("README.md"), "# app\n")?;
        Ok(dir)
    }
    async fn clone_bytes(&self, _workspace: &str) -> u64 {
        4096
    }
    fn models(&self) -> Vec<String> {
        Vec::new()
    }
    async fn code(&self, run: CoderRun) -> Result<CoderDone> {
        self.world.codes.fetch_add(1, Ordering::SeqCst);
        let file = run.checkout.join("src/feature.rs");
        if run.attempt > 0 {
            *self.world.seen_on_fix.lock().unwrap() = std::fs::read_to_string(&file).ok();
        }
        // Written before the gate: a crash while waiting leaves a half-done edit on disk.
        std::fs::write(&file, format!("attempt {}", run.attempt))?;
        std::fs::write(run.checkout.join("README.md"), "# app\nedited\n")?;
        if let Some(gate) = &self.code_gate {
            gate.notified().await;
        }
        Ok(CoderDone {
            summary: "edited".into(),
            model: "m".into(),
            tokens_in: 1,
            tokens_out: 1,
            cost_usd: 0.0,
        })
    }
    async fn publish(&self, _p: Publish<'_>) -> Result<String> {
        if self.publish_fails.load(Ordering::SeqCst) {
            bail!("network is unreachable");
        }
        self.world.publishes.fetch_add(1, Ordering::SeqCst);
        Ok("https://github.com/example/app/pull/9".into())
    }
    async fn ci(&self, _repo: &str, _branch: &str) -> Result<Ci> {
        self.world.ci_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.ci_gate {
            gate.notified().await;
        }
        Ok(self.ci.lock().unwrap().pop_front().unwrap_or(Ci::Passed))
    }
    async fn ci_tail(&self, _repo: &str, _branch: &str) -> Result<String> {
        Ok("Job build failed at step test:\nerror\n".into())
    }
}

fn setup(rig: Rig) -> Env {
    Env {
        steps: Arc::new(rig),
        allowed_repos: vec!["example/app".into()],
        limits: Limits {
            max_fixes: 3,
            max_syntax_fixes: 2,
            max_format_fixes: 2,
            poll: Duration::from_millis(1),
            max_polls: 5,
            scope_poll: Duration::from_millis(1),
            scope_max_polls: 400,
        },
    }
}

fn args() -> Value {
    json!({ "harness": "hq-edge", "repo": "example/app", "prompt": "Fix the plant log" })
}

async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..600 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for {what}");
}

/// The driving task dies where it stands; nothing settles the session.
async fn crash(id: &str) {
    let entry = running().remove(id).expect("the session is being driven");
    entry.abort.abort();
    tokio::time::sleep(Duration::from_millis(30)).await;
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

fn row(db: &Database, id: &str) -> hq_db::edge_sessions::EdgeRow {
    let key = id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::get(c, &key))
        .unwrap()
        .unwrap()
}

fn checkpoint(db: &Database, id: &str) -> Option<hq_db::edge_checkpoints::Checkpoint> {
    let key = id.to_string();
    db.with_conn(move |c| hq_db::edge_checkpoints::load(c, &key))
        .unwrap()
}

#[tokio::test]
async fn a_crash_mid_editing_resumes_from_the_checkpoint_without_cloning_again() {
    let tmp = tempfile::tempdir().unwrap();
    let world = World::new(tmp.path());
    let db = Arc::new(Database::open_memory().unwrap());
    let mut first = Rig::new(&world);
    first.code_gate = Some(Arc::new(tokio::sync::Notify::new()));
    let report = spawn_with(&db, &args(), setup(first)).await.unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    until("the coder to start", || {
        world.codes.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(checkpoint(&db, &id).unwrap().phase, "editing");

    crash(&id).await;
    assert!(!is_driving(&id));
    assert_eq!(row(&db, &id).phase, "editing", "nothing settled it");

    let resumed = resume_interrupted(&db, || Ok(setup(Rig::new(&world))));
    assert_eq!(resumed, vec![id.clone()]);
    until("the resumed run to finish", || !is_driving(&id)).await;

    assert_eq!(row(&db, &id).phase, "ready_for_review");
    assert_eq!(world.clones.load(Ordering::SeqCst), 1, "no second clone");
    assert_eq!(
        world.codes.load(Ordering::SeqCst),
        2,
        "the edit is run again"
    );
    assert_eq!(world.publishes.load(Ordering::SeqCst), 1);
    assert!(
        checkpoint(&db, &id).is_none(),
        "a finished session keeps no checkpoint"
    );
    assert!(events(&db, &id).iter().any(|(k, _)| k == "resumed"));
}

#[tokio::test]
async fn a_crash_while_waiting_for_ci_restores_a_lost_checkout_from_the_patches() {
    let tmp = tempfile::tempdir().unwrap();
    let world = World::new(tmp.path());
    let db = Arc::new(Database::open_memory().unwrap());
    let mut first = Rig::new(&world);
    first.ci_gate = Some(Arc::new(tokio::sync::Notify::new()));
    let report = spawn_with(&db, &args(), setup(first)).await.unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    until("CI to be polled", || {
        world.ci_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    let cp = checkpoint(&db, &id).unwrap();
    assert_eq!(cp.phase, "waiting_ci");
    assert!(cp.patches.contains("src/feature.rs"), "{}", cp.patches);
    assert!(cp.patches.contains("attempt 0"));

    crash(&id).await;
    // The scratch disk is gone too (a phone that was cleaned while the app was away).
    std::fs::remove_dir_all(tmp.path().join(&id)).unwrap();

    let second = Rig::new(&world);
    *second.ci.lock().unwrap() = VecDeque::from([Ci::Failed, Ci::Passed]);
    resume(&db, &id, setup(second)).unwrap();
    until("the resumed run to finish", || !is_driving(&id)).await;

    assert_eq!(row(&db, &id).phase, "ready_for_review");
    assert_eq!(
        world.clones.load(Ordering::SeqCst),
        2,
        "one clone to get the folder back"
    );
    assert_eq!(
        world.seen_on_fix.lock().unwrap().as_deref(),
        Some("attempt 0"),
        "the fix started from the saved edit, not a blank tree"
    );
    assert_eq!(
        world.codes.load(Ordering::SeqCst),
        2,
        "the first edit was not redone"
    );
    assert_eq!(
        world.publishes.load(Ordering::SeqCst),
        2,
        "one for the edit, one for the fix"
    );
    // Both clones are on the session's bill.
    assert_eq!(row(&db, &id).bytes_transferred, 8192);
}

#[tokio::test]
async fn a_dropped_network_blocks_the_session_and_resume_picks_up_at_publishing() {
    let tmp = tempfile::tempdir().unwrap();
    let world = World::new(tmp.path());
    let db = Arc::new(Database::open_memory().unwrap());
    let first = Rig::new(&world);
    first.publish_fails.store(true, Ordering::SeqCst);
    let report = spawn_with(&db, &args(), setup(first)).await.unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    until("the session to block", || !is_driving(&id)).await;
    let blocked = row(&db, &id);
    assert_eq!(blocked.phase, "blocked");
    assert!(
        blocked
            .blocked_reason
            .unwrap()
            .contains("network is unreachable")
    );
    let cp = checkpoint(&db, &id).expect("a blocked session keeps its checkpoint");
    assert_eq!(cp.phase, "publishing");

    resume(&db, &id, setup(Rig::new(&world))).unwrap();
    until("the resumed run to finish", || !is_driving(&id)).await;

    let done = row(&db, &id);
    assert_eq!(done.phase, "ready_for_review");
    assert!(done.blocked_reason.is_none());
    assert_eq!(world.clones.load(Ordering::SeqCst), 1);
    assert_eq!(
        world.codes.load(Ordering::SeqCst),
        1,
        "the edit is not redone"
    );
    assert_eq!(world.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(
        done.bytes_transferred, 4096,
        "resuming in place downloads nothing"
    );
    let status = view(&db, &id).unwrap();
    assert_eq!(status["bytes_transferred"], 4096);
    let clone_event = events(&db, &id)
        .into_iter()
        .find(|(k, _)| k == "clone")
        .unwrap();
    assert!(clone_event.1.contains("4096"), "{}", clone_event.1);
}

#[tokio::test]
async fn a_session_that_was_stopped_or_has_no_checkpoint_is_not_resumed() {
    let tmp = tempfile::tempdir().unwrap();
    let world = World::new(tmp.path());
    let db = Arc::new(Database::open_memory().unwrap());
    let report = spawn_with(&db, &args(), setup(Rig::new(&world)))
        .await
        .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    until("the session to finish", || !is_driving(&id)).await;
    // Finished: no checkpoint, and nothing to resume.
    let err = resume(&db, &id, setup(Rig::new(&world)))
        .unwrap_err()
        .to_string();
    assert!(err.contains("already finished"), "{err}");
    assert!(resume_interrupted(&db, || Ok(setup(Rig::new(&world)))).is_empty());
}

struct Net(AtomicBool);

#[async_trait]
impl Connectivity for Net {
    async fn online(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn a_request_made_offline_is_saved_on_disk_and_starts_when_the_network_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let world = World::new(tmp.path());
    let path = tmp.path().join("hq.db");
    let net = Net(AtomicBool::new(false));

    let db = Arc::new(Database::open(&path).unwrap());
    let queued = spawn_or_queue(
        &db,
        &args(),
        &net,
        || Ok(setup(Rig::new(&world))),
        None,
        Some(crate::harness_session::NewWatch {
            thread: "th-1",
            drive: true,
        }),
    )
    .await
    .unwrap();
    assert_eq!(queued["status"], "queued_offline");
    assert_eq!(
        world.clones.load(Ordering::SeqCst),
        0,
        "nothing ran offline"
    );
    assert!(
        spawn_or_queue(
            &db,
            &json!({ "repo": "example/app" }),
            &net,
            || unreachable!(),
            None,
            None
        )
        .await
        .is_err(),
        "an empty request is refused, not queued"
    );
    drop(db);

    // The process restarts: the request is still there.
    let db = Arc::new(Database::open(&path).unwrap());
    let waiting = db.with_conn(hq_db::edge_checkpoints::pending).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].repo.as_deref(), Some("example/app"));
    let mut kept = serde_json::from_str::<Value>(&waiting[0].args).unwrap();
    assert_eq!(
        kept.as_object_mut().unwrap().remove(QUEUED_WATCH),
        Some(json!({ "thread": "th-1", "drive": true }))
    );
    assert_eq!(kept, args());

    // Still offline: nothing starts.
    assert!(
        dispatch_queued(&db, &net, || Ok(setup(Rig::new(&world))))
            .await
            .is_empty()
    );
    // Online, but the setup is not ready: the request stays for the next sweep.
    net.0.store(true, Ordering::SeqCst);
    assert!(
        dispatch_queued(&db, &net, || Err(anyhow::anyhow!("not installed yet")))
            .await
            .is_empty()
    );
    let still = db.with_conn(hq_db::edge_checkpoints::pending).unwrap();
    assert_eq!((still.len(), still[0].attempts), (1, 1));
    assert_eq!(still[0].last_error.as_deref(), Some("not installed yet"));

    let started = dispatch_queued(&db, &net, || Ok(setup(Rig::new(&world)))).await;
    // The chat that asked hears how it ends, as if the network had never been away.
    let session = db
        .with_conn(|c| registry::get(c, &started[0]))
        .unwrap()
        .unwrap();
    assert_eq!(session.owner_thread.as_deref(), Some("th-1"));
    assert!(session.drive);
    assert_eq!(started.len(), 1);
    let id = started[0].clone();
    until("the dispatched session to finish", || !is_driving(&id)).await;
    assert_eq!(row(&db, &id).phase, "ready_for_review");
    let q = db
        .with_conn(|c| hq_db::edge_checkpoints::get_queued(c, waiting[0].id))
        .unwrap()
        .unwrap();
    assert_eq!(q.status, "dispatched");
    assert_eq!(q.session_id.as_deref(), Some(id.as_str()));
    assert!(
        db.with_conn(hq_db::edge_checkpoints::pending)
            .unwrap()
            .is_empty()
    );
    // Online, a request just starts.
    let direct = spawn_or_queue(
        &db,
        &args(),
        &net,
        || Ok(setup(Rig::new(&world))),
        None,
        None,
    )
    .await
    .unwrap();
    assert!(direct["session_id"].is_string());
    let direct_id = direct["session_id"].as_str().unwrap().to_string();
    until("the direct session to finish", || !is_driving(&direct_id)).await;
}
