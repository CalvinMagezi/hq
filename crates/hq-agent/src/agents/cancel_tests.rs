//! Stopping a reply, or cancelling a run from elsewhere, ends its helpers and frees their slots.

use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hq_db::Database;
use hq_db::subagent_runs::{self as runs, ListFilter};
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use tokio_stream::Stream;

use super::tests::{goal_task, service_with};
use super::types::{ChildExecContext, ChildPlan, ChildStatus};

/// A model call that never answers, and notes when it is given up on.
#[derive(Default)]
struct NeverAnswers {
    calls: AtomicUsize,
    dropped_at: Mutex<Vec<Instant>>,
}

struct NoteDrop<'a>(&'a Mutex<Vec<Instant>>);

impl Drop for NoteDrop<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(Instant::now());
    }
}

#[async_trait]
impl LlmProvider for NeverAnswers {
    fn name(&self) -> &str {
        "never-answers"
    }
    async fn chat(&self, _: &ChatRequest) -> anyhow::Result<ChatResponse> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let _noted = NoteDrop(&self.dropped_at);
        tokio::time::sleep(Duration::from_secs(600)).await;
        anyhow::bail!("never answered")
    }
    async fn chat_stream(
        &self,
        _: &ChatRequest,
    ) -> anyhow::Result<Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>> {
        anyhow::bail!("helpers do not stream")
    }
}

fn open_db(path: &Path) -> Arc<Database> {
    Arc::new(Database::open(path).expect("open file-backed test db"))
}

fn db_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("hq-cancel-{}.db", uuid::Uuid::new_v4()))
}

fn all_runs(db: &Database) -> Vec<runs::RunRow> {
    db.with_conn(|c| {
        runs::list(
            c,
            &ListFilter {
                limit: 50,
                ..Default::default()
            },
        )
    })
    .unwrap()
}

fn live(db: &Database) -> i64 {
    db.with_conn(|c| hq_db::teams::live_helpers(c, None))
        .unwrap()
        .total()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn dropping_a_reply_cancels_its_helpers_and_frees_their_slots() {
    let db = open_db(&db_path());
    let provider = Arc::new(NeverAnswers::default());
    let service =
        service_with(provider.clone(), 0, 3, vec![std::env::temp_dir()]).with_db(Some(db.clone()));
    let plan = ChildPlan::parallel(vec![goal_task("a", "look"), goal_task("b", "look")], 2);
    let reply =
        tokio::spawn(async move { service.execute(plan, ChildExecContext::default()).await });
    until("both helpers to ask the model", || {
        provider.calls.load(Ordering::SeqCst) == 2
    })
    .await;
    assert_eq!(live(&db), 2);

    // What Stop does to a web reply.
    reply.abort();

    until("the model calls to be dropped", || {
        provider.dropped_at.lock().unwrap().len() == 2
    })
    .await;
    until("the slots to be freed", || live(&db) == 0).await;
    for run in all_runs(&db) {
        assert_eq!(run.exec_status, runs::EXEC_CANCELLED, "{}", run.child_id);
        assert!(run.settled_at.is_some());
    }
}

#[tokio::test]
async fn a_cancel_from_another_process_ends_a_helper_waiting_on_the_model() {
    let path = db_path();
    let db = open_db(&path);
    let provider = Arc::new(NeverAnswers::default());
    let service =
        service_with(provider.clone(), 0, 3, vec![std::env::temp_dir()]).with_db(Some(db.clone()));
    let reply = tokio::spawn(async move {
        service
            .execute(
                ChildPlan::single(goal_task("a", "look")),
                ChildExecContext::default(),
            )
            .await
    });
    until("the helper to ask the model", || {
        provider.calls.load(Ordering::SeqCst) == 1
    })
    .await;

    // Its own connection, as another HQ process has.
    let elsewhere = open_db(&path);
    let run_id = all_runs(&elsewhere)[0].run_id.clone();
    let asked = Instant::now();
    assert!(
        elsewhere
            .with_conn(|c| runs::cancel(c, &run_id, chrono::Utc::now().timestamp()))
            .unwrap()
    );

    let outcomes = tokio::time::timeout(Duration::from_secs(20), reply)
        .await
        .expect("the helper ignored the cancel")
        .unwrap();
    let ended = Instant::now();
    let observed = provider.dropped_at.lock().unwrap()[0];
    eprintln!(
        "cancel measured, registry: {} ms from the request to the model call being dropped, {} ms from there to the helper ending",
        observed.duration_since(asked).as_millis(),
        ended.duration_since(observed).as_millis(),
    );
    assert_eq!(outcomes[0].status, ChildStatus::Cancelled);
    assert!(observed.duration_since(asked) < Duration::from_secs(3));
    assert!(ended.duration_since(observed) < Duration::from_secs(1));
    assert_eq!(live(&db), 0);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}
