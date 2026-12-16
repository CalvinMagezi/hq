//! The pre-publish scope guard: edits inside the declared scope go straight out, edits outside it
//! pause the push until HQ approves (publish, annotated) or declines (the coder is sent back,
//! nothing pushed).

use super::drift;
use super::machine::{Ci, CoderDone, CoderRun, Limits, Publish, Steps};
use super::scope::{ChangeKind, DiffStats, FileDiff};
use super::*;
use crate::harness_session::answer::Choice;
use async_trait::async_trait;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

fn diff(files: &[&str]) -> DiffStats {
    DiffStats {
        files: files
            .iter()
            .map(|p| FileDiff {
                path: (*p).to_string(),
                kind: ChangeKind::Modified,
                added: 4,
                removed: 1,
                approx: false,
            })
            .collect(),
    }
}

/// A scripted world: each preview pops the next diff (the last one repeats), and every push and
/// coder run is recorded.
#[derive(Default)]
struct Rig {
    previews: Mutex<VecDeque<DiffStats>>,
    last: Mutex<Option<DiffStats>>,
    bodies: Mutex<Vec<String>>,
    steering: Mutex<Vec<Vec<String>>>,
    coder_runs: Mutex<u32>,
}

impl Rig {
    fn with(previews: Vec<DiffStats>) -> Arc<Self> {
        Arc::new(Self {
            previews: Mutex::new(previews.into()),
            ..Default::default()
        })
    }
    fn pushes(&self) -> usize {
        self.bodies.lock().unwrap().len()
    }
}

#[async_trait]
impl Steps for Arc<Rig> {
    async fn clone_repo(&self, workspace: &str, _repo: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("hq-scope-test-{workspace}"));
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
    fn models(&self) -> Vec<String> {
        Vec::new()
    }
    async fn code(&self, run: CoderRun) -> Result<CoderDone> {
        *self.coder_runs.lock().unwrap() += 1;
        self.steering.lock().unwrap().push(run.steering);
        Ok(CoderDone {
            summary: "edited".into(),
            model: "m".into(),
            tokens_in: 1,
            tokens_out: 1,
            cost_usd: 0.0,
        })
    }
    async fn preview(&self, _workspace: &str, _repo: &str) -> Result<Option<DiffStats>> {
        let next = self.previews.lock().unwrap().pop_front();
        let mut last = self.last.lock().unwrap();
        if next.is_some() {
            *last = next;
        }
        Ok(last.clone())
    }
    async fn publish(&self, p: Publish<'_>) -> Result<String> {
        self.bodies.lock().unwrap().push(p.body.to_string());
        Ok("https://github.com/example/app/pull/7".into())
    }
    async fn ci(&self, _repo: &str, _branch: &str) -> Result<Ci> {
        Ok(Ci::Passed)
    }
    async fn ci_tail(&self, _repo: &str, _branch: &str) -> Result<String> {
        Ok(String::new())
    }
}

fn db() -> Arc<Database> {
    Arc::new(Database::open_memory().unwrap())
}

fn env(rig: &Arc<Rig>) -> Env {
    Env {
        steps: Arc::new(rig.clone()),
        allowed_repos: vec!["example/app".into()],
        limits: Limits {
            max_fixes: 3,
            poll: Duration::from_millis(1),
            max_polls: 5,
            max_syntax_fixes: 2,
            scope_poll: Duration::from_millis(1),
            scope_max_polls: 600,
        },
    }
}

fn args(extra: Value) -> Value {
    let mut a =
        json!({ "harness": "hq-edge", "repo": "example/app", "prompt": "Fix the plant log" });
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

async fn start(db: &Arc<Database>, rig: &Arc<Rig>, extra: Value) -> String {
    let report = spawn_with(db, &args(extra), env(rig)).await.unwrap();
    report["session_id"].as_str().unwrap().to_string()
}

async fn finished(id: &str) {
    for _ in 0..600 {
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

fn event(db: &Database, id: &str, kind: &str) -> Option<Value> {
    events(db, id)
        .into_iter()
        .find(|(k, _)| k == kind)
        .map(|(_, d)| serde_json::from_str(&d).unwrap())
}

fn phases(db: &Database, id: &str) -> Vec<String> {
    events(db, id)
        .into_iter()
        .rev()
        .filter(|(k, _)| k == "phase")
        .map(|(_, d)| {
            serde_json::from_str::<Value>(&d).unwrap()["phase"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

/// Waits until the session holds a pending scope decision and returns its number.
async fn pending_seq(db: &Arc<Database>, id: &str) -> u64 {
    for _ in 0..600 {
        if let Some(d) = drift::load(&edge(db, id)).filter(|d| d.status == drift::PENDING) {
            return d.seq;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("session {id} never raised a scope decision");
}

#[tokio::test]
async fn an_in_scope_diff_publishes_at_once_and_reports_its_stats() {
    let db = db();
    let rig = Rig::with(vec![diff(&["src/log.rs", "src/lib.rs"])]);
    let id = start(&db, &rig, json!({ "owns": ["src"] })).await;
    finished(&id).await;

    let row = edge(&db, &id);
    assert_eq!(row.phase, "ready_for_review");
    assert_eq!(rig.pushes(), 1);
    assert!(row.scope_drift.is_none(), "nothing was escalated");
    assert!(event(&db, &id, "scope_drift").is_none());
    assert_eq!(row.approved_out_of_scope, "[]");
    let ready = event(&db, &id, "ready_for_review").unwrap();
    assert_eq!(ready["diff"]["files"], 2);
    assert_eq!(ready["diff"]["added"], 8);
    assert_eq!(ready["diff"]["removed"], 2);
    assert_eq!(ready["diff"]["approved_out_of_scope"], json!([]));
    assert!(!rig.bodies.lock().unwrap()[0].contains("outside the declared scope"));
}

#[tokio::test]
async fn a_session_with_no_scope_never_pauses() {
    let db = db();
    let rig = Rig::with(vec![diff(&["anywhere/else.rs", "Cargo.toml"])]);
    let id = start(&db, &rig, json!({})).await;
    finished(&id).await;

    assert_eq!(edge(&db, &id).phase, "ready_for_review");
    assert_eq!(rig.pushes(), 1);
    assert!(event(&db, &id, "scope_drift").is_none());
    assert_eq!(
        event(&db, &id, "ready_for_review").unwrap()["diff"]["files"],
        2
    );
}

#[tokio::test]
async fn a_scope_line_in_the_prompt_declares_the_scope() {
    let db = db();
    let rig = Rig::with(vec![diff(&["src/log.rs"])]);
    let id = start(
        &db,
        &rig,
        json!({ "prompt": "Fix the plant log\nScope: src/, tests/" }),
    )
    .await;
    finished(&id).await;
    assert_eq!(
        scope::Scope::from_json(&edge(&db, &id).scope).paths(),
        ["src".to_string(), "tests".to_string()]
    );
}

#[tokio::test]
async fn an_out_of_scope_edit_pauses_for_hq_and_an_approval_publishes_with_the_files_noted() {
    let db = db();
    let thread = db
        .with_conn(|c| Ok(hq_db::chat::create_thread(c, "Scope", "user", "user")?.thread_id))
        .unwrap();
    let rig = Rig::with(vec![diff(&["src/log.rs", "Cargo.lock"])]);
    let report = spawn_with_watch(
        &db,
        &args(json!({ "owns": ["src"] })),
        env(&rig),
        Some(crate::harness_session::NewWatch {
            thread: &thread,
            drive: true,
            opted_out: false,
        }),
    )
    .await
    .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();

    let seq = pending_seq(&db, &id).await;
    assert_eq!(rig.pushes(), 0, "nothing is pushed while HQ decides");
    assert!(is_driving(&id));
    let reg = db.with_conn(|c| registry::get(c, &id)).unwrap().unwrap();
    assert_eq!(
        reg.pm_wake.as_deref(),
        Some(registry::WAKE_EDGE_SCOPE_DRIFT),
        "HQ's driving turn is woken, not the owner"
    );

    // HQ reads it through the ordinary pending tool.
    let view = crate::harness_session::answer::pending(&db, &id).unwrap();
    assert_eq!(view["kind"], "scope_drift");
    assert_eq!(view["out_of_scope"], json!(["Cargo.lock"]));
    assert_eq!(view["diff"]["files"], 2);

    let answered = crate::harness_session::answer::answer(
        &db,
        &id,
        seq,
        Choice::Option(1),
        crate::harness_session::answer::Answerer::Automated("hq"),
        None,
    );
    assert!(answered.is_ok(), "{answered:?}");
    finished(&id).await;

    let row = edge(&db, &id);
    assert_eq!(row.phase, "ready_for_review");
    assert_eq!(rig.pushes(), 1);
    assert_eq!(row.approved_out_of_scope, r#"["Cargo.lock"]"#);
    let body = rig.bodies.lock().unwrap()[0].clone();
    assert!(
        body.contains("outside the declared scope") && body.contains("Cargo.lock"),
        "{body}"
    );
    assert!(
        !body.contains("src/log.rs"),
        "in-scope files are not listed as drift"
    );
    let ready = event(&db, &id, "ready_for_review").unwrap();
    assert_eq!(
        ready["diff"]["approved_out_of_scope"],
        json!(["Cargo.lock"])
    );
    assert_eq!(ready["diff"]["files"], 2);
    assert!(event(&db, &id, "scope_drift_decided").is_some());
}

#[tokio::test]
async fn an_hq_decline_sends_the_coder_back_with_steering_and_pushes_nothing() {
    let db = db();
    let rig = Rig::with(vec![
        diff(&["src/log.rs", "docs/notes.md"]),
        diff(&["src/log.rs"]),
    ]);
    let id = start(&db, &rig, json!({ "owns": ["src"] })).await;

    let seq = pending_seq(&db, &id).await;
    let out = drift::decide(
        &db,
        &id,
        seq,
        &Choice::Decline(Some(
            "Drop the notes file, it is not part of the fix.".into(),
        )),
        "hq",
    )
    .unwrap();
    assert_eq!(out["answered"], "declined");
    finished(&id).await;

    let row = edge(&db, &id);
    assert_eq!(row.phase, "ready_for_review");
    assert_eq!(rig.pushes(), 1, "only the corrected edit is pushed");
    assert_eq!(*rig.coder_runs.lock().unwrap(), 2);
    let steering = rig.steering.lock().unwrap();
    assert!(steering[0].is_empty());
    assert!(
        steering[1]
            .iter()
            .any(|s| s.contains("docs/notes.md") && s.contains("Drop the notes file")),
        "{:?}",
        steering[1]
    );
    assert_eq!(
        row.approved_out_of_scope, "[]",
        "a decline approves nothing"
    );
    let seen = phases(&db, &id);
    let first_publish = seen.iter().position(|p| p == "publishing").unwrap();
    assert_eq!(
        seen[first_publish + 1],
        "editing",
        "back to editing before the second try: {seen:?}"
    );
    assert!(!rig.bodies.lock().unwrap()[0].contains("docs/notes.md"));
}

#[tokio::test]
async fn an_answer_for_a_stale_round_or_a_second_answer_is_refused() {
    let db = db();
    let rig = Rig::with(vec![diff(&["src/log.rs", "Cargo.lock"])]);
    let id = start(&db, &rig, json!({ "owns": ["src"] })).await;
    let seq = pending_seq(&db, &id).await;

    assert!(drift::decide(&db, &id, seq + 1, &Choice::Option(1), "hq").is_err());
    assert!(drift::decide(&db, &id, seq, &Choice::Option(9), "hq").is_err());
    drift::decide(&db, &id, seq, &Choice::Option(1), "hq").unwrap();
    assert!(drift::decide(&db, &id, seq, &Choice::Option(2), "hq").is_err());
    finished(&id).await;
    assert_eq!(rig.pushes(), 1);
}

#[tokio::test]
async fn no_answer_in_time_blocks_the_session_with_nothing_pushed() {
    let db = db();
    let rig = Rig::with(vec![diff(&["Cargo.lock"])]);
    let mut e = env(&rig);
    e.limits.scope_max_polls = 5;
    let report = spawn_with(&db, &args(json!({ "owns": ["src"] })), e)
        .await
        .unwrap();
    let id = report["session_id"].as_str().unwrap().to_string();
    finished(&id).await;

    assert_eq!(edge(&db, &id).phase, "blocked");
    assert_eq!(rig.pushes(), 0);
}
