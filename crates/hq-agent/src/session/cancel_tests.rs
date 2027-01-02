//! Stop lands wherever a run is waiting, and nothing leaves for the model afterwards.

use super::*;
use std::time::{Duration, Instant};

/// Longer than any of these tests may take: a wait of this length is a hang.
const HANG: Duration = Duration::from_secs(600);
const PROMPT_ENOUGH: Duration = Duration::from_secs(1);

/// Says when the future holding it was dropped.
struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A backend whose `start` never answers, or fails the same way every time.
struct WaitingBackend {
    fails_with: Option<fn() -> BackendError>,
    starts: AtomicUsize,
    dropped: Arc<AtomicBool>,
}

impl WaitingBackend {
    fn new(fails_with: Option<fn() -> BackendError>) -> Arc<Self> {
        Arc::new(Self {
            fails_with,
            starts: AtomicUsize::new(0),
            dropped: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[async_trait]
impl crate::backend::SessionBackend for WaitingBackend {
    fn name(&self) -> &str {
        "waiting-backend"
    }
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::full_api()
    }
    async fn start(
        &self,
        _request: &BackendRequest,
    ) -> std::result::Result<BackendEventStream, BackendError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if let Some(fail) = self.fails_with {
            return Err(fail());
        }
        let _dropped = Dropped(self.dropped.clone());
        tokio::time::sleep(HANG).await;
        Err(BackendError::Unavailable("never answered".into()))
    }
}

/// Runs the prompt, presses Stop after `after`, and returns the result with how long the run took
/// to end once Stop was pressed.
async fn stop_after(
    agent: &mut AgentSession,
    after: Duration,
    stream: bool,
) -> (SessionResult, Duration) {
    let cancel = agent.cancel_handle();
    let pressed = Arc::new(Mutex::new(None));
    let at = pressed.clone();
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        *at.lock().unwrap() = Some(Instant::now());
        cancel.store(true, Ordering::SeqCst);
    });
    let run = async {
        if stream {
            agent.prompt_stream("go").await
        } else {
            agent.prompt("go").await
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(20), run)
        .await
        .expect("the run ignored Stop")
        .unwrap();
    let pressed = pressed
        .lock()
        .unwrap()
        .expect("ended before Stop was pressed");
    (result, pressed.elapsed())
}

fn assert_stopped(result: &SessionResult, took: Duration, what: &str) {
    eprintln!(
        "cancel measured, {what}: {} ms from Stop to the run ending",
        took.as_millis()
    );
    assert!(
        matches!(result, SessionResult::Cancelled(_)),
        "{what}: {result:?}"
    );
    assert!(took < PROMPT_ENOUGH, "{what}: {took:?}");
}

#[tokio::test]
async fn stop_while_the_backend_has_not_answered() {
    for stream in [false, true] {
        let backend = WaitingBackend::new(None);
        let mut agent = session(idle_provider(), vec![]);
        agent.set_backend(backend.clone());

        let (result, took) = stop_after(&mut agent, Duration::from_millis(50), stream).await;

        assert_stopped(&result, took, "backend startup");
        assert_eq!(backend.starts.load(Ordering::SeqCst), 1);
        assert!(
            backend.dropped.load(Ordering::SeqCst),
            "the request was left running"
        );
    }
}

#[tokio::test]
async fn stop_during_a_retry_wait_asks_no_one_again() {
    let backend = WaitingBackend::new(Some(|| BackendError::Unavailable("busy".into())));
    let mut agent = session(idle_provider(), vec![]);
    agent.set_backend(backend.clone());
    agent.config.max_retries = 3;
    agent.config.retry_base_delay = HANG;
    agent.config.fallback_model = Some("the-fallback".into());

    let (result, took) = stop_after(&mut agent, Duration::from_millis(50), false).await;

    assert_stopped(&result, took, "retry wait");
    assert_eq!(
        backend.starts.load(Ordering::SeqCst),
        1,
        "no retry and no fallback after Stop"
    );
}

#[tokio::test]
async fn stop_before_the_run_starts_sends_nothing() {
    let backend = WaitingBackend::new(None);
    let mut agent = session(idle_provider(), vec![]);
    agent.set_backend(backend.clone());
    agent.cancel_handle().store(true, Ordering::SeqCst);

    let result = agent.prompt("go").await.unwrap();

    assert!(matches!(result, SessionResult::Cancelled(_)));
    assert_eq!(backend.starts.load(Ordering::SeqCst), 0);
}

/// A provider that never finishes a summary.
struct NeverSummarizes {
    calls: AtomicUsize,
}

#[async_trait]
impl LlmProvider for NeverSummarizes {
    fn name(&self) -> &str {
        "never-summarizes"
    }
    async fn chat(&self, _: &ChatRequest) -> anyhow::Result<ChatResponse> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(HANG).await;
        anyhow::bail!("never answered")
    }
    async fn chat_stream(
        &self,
        _: &ChatRequest,
    ) -> anyhow::Result<Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>> {
        anyhow::bail!("not used")
    }
}

#[tokio::test]
async fn stop_during_a_summary_keeps_every_message_and_asks_no_one_again() {
    let provider = Arc::new(NeverSummarizes {
        calls: AtomicUsize::new(0),
    });
    let backend = WaitingBackend::new(None);
    let mut agent = session(provider.clone(), vec![]);
    agent.set_backend(backend.clone());
    agent.config.context_window = 2_000;
    for i in 0..40 {
        agent.push_user_note(format!("line {i} {}", "lorem ipsum dolor ".repeat(60)));
    }
    let before = agent.messages.len();

    let (result, took) = stop_after(&mut agent, Duration::from_millis(100), false).await;

    assert_stopped(&result, took, "summary");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.starts.load(Ordering::SeqCst), 0);
    // Everything that was there, plus the message being answered.
    assert_eq!(agent.messages.len(), before + 1);
}

#[tokio::test]
async fn dropping_a_session_stops_its_summary_written_ahead() {
    let dropped = Arc::new(AtomicBool::new(false));
    let mut agent = session(idle_provider(), vec![]);
    let guard = Dropped(dropped.clone());
    agent.preemptive_handle = Some(tokio::spawn(async move {
        let _guard = guard;
        tokio::time::sleep(HANG).await;
    }));

    drop(agent);
    for _ in 0..100 {
        if dropped.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the summary call outlived its session");
}
