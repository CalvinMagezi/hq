//! HQ stopping for a restart is not a cancel: helpers it drops are left for recovery to report.
//! On its own test binary, because stopping is a fact about the whole process.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hq_agent::agents::service::AgentService;
use hq_agent::agents::types::{ChildExecContext, ChildPlan, ChildRequest};
use hq_agent::session::SessionConfig;
use hq_core::types::SecurityProfile;
use hq_db::Database;
use hq_db::subagent_runs::{self as runs, ListFilter};
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use tokio_stream::Stream;

#[derive(Default)]
struct NeverAnswers {
    asked: AtomicBool,
}

#[async_trait]
impl LlmProvider for NeverAnswers {
    fn name(&self) -> &str {
        "never-answers"
    }
    async fn chat(&self, _: &ChatRequest) -> anyhow::Result<ChatResponse> {
        self.asked.store(true, Ordering::SeqCst);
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

#[tokio::test]
async fn a_restart_leaves_a_helper_open_and_recovery_reports_it_interrupted() {
    let path = std::env::temp_dir().join(format!("hq-restart-{}.db", uuid::Uuid::new_v4()));
    let db = Arc::new(Database::open(&path).unwrap());
    let provider = Arc::new(NeverAnswers::default());
    let service = AgentService::new(
        provider.clone(),
        std::env::temp_dir(),
        vec![std::env::temp_dir()],
        SessionConfig::default(),
        SecurityProfile::Guarded,
        0,
        3,
        Duration::from_secs(60),
    )
    .with_db(Some(db.clone()));
    let reply = tokio::spawn(async move {
        let plan = ChildPlan::single(ChildRequest::new("a", "look"));
        service.execute(plan, ChildExecContext::default()).await
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !provider.asked.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "the helper never asked the model"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    hq_agent::shutdown::begin_stopping();
    reply.abort();
    assert!(reply.await.unwrap_err().is_cancelled());
    // The aborted helper task is dropped on the next turns of the runtime.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let open = |db: &Database| {
        db.with_conn(|c| {
            runs::list(
                c,
                &ListFilter {
                    limit: 10,
                    ..Default::default()
                },
            )
        })
        .unwrap()
    };
    assert_eq!(open(&db)[0].exec_status, runs::EXEC_RUNNING);

    // The next start finds its owner gone.
    let closed = db
        .with_conn(|c| runs::reconcile_dead_owners(c, chrono::Utc::now().timestamp(), |_| false))
        .unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!(open(&db)[0].exec_status, runs::EXEC_INTERRUPTED);
    let events = db
        .with_conn(|c| runs::events_for_run(c, &closed[0]))
        .unwrap();
    assert!(!events.is_empty(), "the owner is told");
}
