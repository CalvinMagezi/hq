//! A run the owner steered answers more than one message, so its result keeps all of the text.

use super::*;
use crate::backend::SessionBackend;

type Inbox = Arc<Mutex<Option<String>>>;

/// Where the owner's message lands during the first model call.
#[derive(Clone, Copy)]
enum Arrives {
    /// While the first answer is still streaming.
    MidStream,
    /// While the tool the first step called is running.
    DuringTool,
    /// Mid-stream, and the call after it fails before writing anything.
    ThenTheModelFails,
}

struct SteeredBackend {
    arrives: Arrives,
    inbox: Arc<Mutex<Option<Inbox>>>,
    calls: AtomicUsize,
}

impl SteeredBackend {
    fn say(&self) {
        let inbox = self.inbox.lock().unwrap().clone().unwrap();
        *inbox.lock().unwrap() = Some("and the second thing?".to_string());
    }
}

#[async_trait]
impl SessionBackend for SteeredBackend {
    fn name(&self) -> &str {
        "steered"
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities::full_api()
    }

    async fn start(&self, _: &BackendRequest) -> Result<BackendEventStream, BackendError> {
        let text = |t: &str| Ok(BackendEvent::TextDelta(t.to_string()));
        if self.calls.fetch_add(1, Ordering::Relaxed) > 0 {
            if matches!(self.arrives, Arrives::ThenTheModelFails) {
                return Err(BackendError::Auth("rejected".into()));
            }
            let events = vec![text("Second answer."), Ok(BackendEvent::Done)];
            return Ok(Box::pin(tokio_stream::iter(events)));
        }
        if matches!(self.arrives, Arrives::DuringTool) {
            let call = Ok(BackendEvent::ToolCallDelta {
                index: 0,
                id: Some("call_1".into()),
                name: Some("no_such_tool".into()),
                arguments_delta: "{}".into(),
            });
            let events = vec![text("First answer."), call, Ok(BackendEvent::Done)];
            return Ok(Box::pin(tokio_stream::iter(events)));
        }
        let inbox = self.inbox.lock().unwrap().clone().unwrap();
        let first = tokio_stream::once(text("First answer."));
        // Nothing more ever comes: the message arrives while this call is still open.
        let rest = futures::stream::once(async move {
            *inbox.lock().unwrap() = Some("and the second thing?".to_string());
            futures::future::pending::<Result<BackendEvent, BackendError>>().await
        });
        Ok(Box::pin(first.chain(rest)))
    }
}

/// Runs one prompt and returns its result and what a screen would have shown.
async fn run(arrives: Arrives) -> (SessionResult, String) {
    let inbox = Arc::new(Mutex::new(None));
    let backend = Arc::new(SteeredBackend {
        arrives,
        inbox: inbox.clone(),
        calls: AtomicUsize::new(0),
    });
    let mut agent = session(idle_provider(), vec![]);
    agent.set_backend(backend.clone());
    *inbox.lock().unwrap() = Some(agent.steer_handle());
    let shown = Arc::new(Mutex::new(String::new()));
    let (sink, on_tool) = (shown.clone(), Arc::clone(&backend));
    agent.on_event(move |event| match event {
        SessionEvent::TextDelta(t) => sink.lock().unwrap().push_str(&t),
        SessionEvent::ToolStart { .. } => on_tool.say(),
        _ => {}
    });
    let result = agent.prompt_stream("the first thing?").await.unwrap();
    let shown = shown.lock().unwrap().clone();
    (result, shown)
}

#[tokio::test]
async fn an_answer_cut_off_by_a_new_message_stays_in_the_reply() {
    let (result, shown) = run(Arrives::MidStream).await;
    assert!(result.is_complete());
    assert_eq!(result.text(), "First answer.\n\nSecond answer.");
    assert_eq!(shown, "First answer.\n\nSecond answer.");
}

#[tokio::test]
async fn what_was_written_before_a_tool_stays_when_a_message_arrives_during_it() {
    let (result, shown) = run(Arrives::DuringTool).await;
    assert_eq!(result.text(), "First answer.\n\nSecond answer.");
    assert_eq!(shown, "First answer.\n\nSecond answer.");
}

#[tokio::test]
async fn the_first_answer_survives_a_model_that_fails_after_the_new_message() {
    let (result, _) = run(Arrives::ThenTheModelFails).await;
    let SessionResult::Failed { partial, error } = result else {
        panic!("expected a failed run, got {result:?}");
    };
    assert_eq!(partial, "First answer.");
    assert!(error.contains("rejected"), "{error}");
}
