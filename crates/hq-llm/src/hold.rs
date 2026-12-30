//! Keeping a local model loaded while HQ is using it, and letting it go when HQ is not.
//!
//! Ollama unloads a model five minutes after the last request, and its OpenAI-style `/v1` route
//! cannot say otherwise (the docs list no `keep_alive` there), so a model HQ chats with through
//! `/v1` is evicted whenever the owner reads a long answer, and the next message waits for it to
//! load again. The native `/api/generate` route takes `keep_alive`: a call with only a model and
//! a `keep_alive` changes how long that loaded model stays, and `0` unloads it now.
//!
//! [`HoldProvider`] wraps a backend that runs on such a server (`BackendEntry::model_server`: a
//! model a paired machine lends, or an Ollama on this machine) and, when a call has finished,
//! asks the server to keep the model for [`hq_core::config::KEEP_LOADED`] more. Nothing polls: the
//! server hears from HQ when HQ used the model, and from [`release`] when the owner picks another
//! model. A phone that vanishes costs the computer at most that hour.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use hq_core::config::{BackendEntry, KEEP_LOADED};
use tokio_stream::Stream;

use crate::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};

/// How long a keep-alive call may take. It is a local call to an idle server, or one over the
/// bridge, and nothing waits for it.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// What to tell the server about how long to keep the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Keep it loaded for this long after now (`"1h"`).
    For(&'static str),
    /// Unload it now.
    Unload,
}

impl Keep {
    fn value(self) -> serde_json::Value {
        match self {
            Keep::For(d) => serde_json::json!(d),
            Keep::Unload => serde_json::json!(0),
        }
    }
}

/// One model on one server, and the client that reaches it.
#[derive(Clone)]
pub struct ModelHandle {
    client: reqwest::Client,
    server: String,
    model: String,
}

impl ModelHandle {
    /// The handle for the model `entry` runs on, or `None` when `entry` is not on a server HQ
    /// keeps warm (see `BackendEntry::model_server`) or names no model.
    pub fn of(entry: &BackendEntry) -> Option<Self> {
        let server = entry.model_server()?;
        let model = entry
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())?
            .to_string();
        let client = match &entry.unix_socket {
            #[cfg(unix)]
            Some(path) => crate::http::unix_socket_client(path).ok()?,
            #[cfg(not(unix))]
            Some(_) => return None,
            None => crate::http::SHARED_HTTP_CLIENT.clone(),
        };
        Some(Self {
            client,
            server,
            model,
        })
    }

    /// The model server at `server` (a base URL such as `http://localhost:11434`), reached over
    /// the network.
    pub(crate) fn at(server: &str, model: &str) -> Self {
        Self {
            client: crate::http::SHARED_HTTP_CLIENT.clone(),
            server: server.trim_end_matches('/').to_string(),
            model: model.to_string(),
        }
    }

    /// Tells the server how long to keep the model. A model that is not loaded stays unloaded
    /// for [`Keep::Unload`]; for [`Keep::For`] the server loads it, so call that only for a
    /// model that has just answered.
    pub async fn keep(&self, keep: Keep) -> Result<()> {
        let resp = self
            .client
            .post(format!("{}/api/generate", self.server))
            .timeout(CALL_TIMEOUT)
            .json(&serde_json::json!({
                "model": self.model,
                "keep_alive": keep.value(),
                "stream": false,
            }))
            .send()
            .await
            .context("model server /api/generate")?;
        if !resp.status().is_success() {
            bail!("/api/generate answered {}", resp.status().as_u16());
        }
        Ok(())
    }

    /// [`Self::keep`] in the background, for a caller that is not waiting. A failure is only
    /// logged: the server then unloads the model by itself a few minutes later.
    pub(crate) fn keep_in_background(&self, keep: Keep) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = self.clone();
        runtime.spawn(async move {
            if let Err(e) = this.keep(keep).await {
                tracing::debug!(model = %this.model, "model keep-alive: {e:#}");
            }
        });
    }
}

/// Lets go of the model `entry` runs on, if it is one HQ keeps warm: used when the owner picks
/// another model, so a laptop does not hold gigabytes for a model nobody is using. The server
/// not answering is not an error to the caller: the model then leaves by itself within the hour.
pub async fn release(entry: &BackendEntry) {
    let Some(handle) = ModelHandle::of(entry) else {
        return;
    };
    if let Err(e) = handle.keep(Keep::Unload).await {
        tracing::info!(
            model = %handle.model,
            "could not unload the model ({e:#}); it leaves by itself within {KEEP_LOADED}"
        );
    }
}

/// A backend that asks its model server to keep the model loaded after every answer.
pub struct HoldProvider {
    inner: Arc<dyn LlmProvider>,
    handle: ModelHandle,
}

impl HoldProvider {
    /// `inner` wrapped, or `inner` itself when `entry` is not on a server HQ keeps warm.
    pub fn wrap(entry: &BackendEntry, inner: Arc<dyn LlmProvider>) -> Arc<dyn LlmProvider> {
        match ModelHandle::of(entry) {
            Some(handle) => Arc::new(Self { inner, handle }),
            None => inner,
        }
    }
}

#[async_trait]
impl LlmProvider for HoldProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn warm(&self) -> bool {
        self.inner.warm().await
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        let answer = self.inner.chat(request).await;
        if answer.is_ok() {
            self.handle.keep_in_background(Keep::For(KEEP_LOADED));
        }
        answer
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>> {
        let stream = self.inner.chat_stream(request).await?;
        Ok(Box::pin(HoldStream {
            inner: stream,
            handle: Some(self.handle.clone()),
        }))
    }

    fn is_instrumented(&self) -> bool {
        self.inner.is_instrumented()
    }
}

/// A reply stream that tells the server to keep the model once the reply has ended, or been
/// dropped half way (the owner stopped it): the server restarts its five minutes from the end of
/// each request, so a call sent earlier would be overwritten.
struct HoldStream {
    inner: Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>,
    handle: Option<ModelHandle>,
}

impl HoldStream {
    fn hold(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.keep_in_background(Keep::For(KEEP_LOADED));
        }
    }
}

impl Stream for HoldStream {
    type Item = Result<StreamChunk>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(None) = next {
            self.hold();
        }
        next
    }
}

impl Drop for HoldStream {
    fn drop(&mut self) {
        self.hold();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn generate_mock(server: &MockServer, keep_alive: serde_json::Value) {
        Mock::given(method("POST"))
            .and(path("/api/generate"))
            .and(body_partial_json(
                serde_json::json!({"model": "qwen3:8b", "keep_alive": keep_alive}),
            ))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"done": true})),
            )
            .expect(1)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn keeping_sends_the_duration_and_unloading_sends_zero() {
        let server = MockServer::start().await;
        generate_mock(&server, serde_json::json!("1h")).await;
        let handle = ModelHandle::at(&server.uri(), "qwen3:8b");
        handle.keep(Keep::For("1h")).await.unwrap();

        let server = MockServer::start().await;
        generate_mock(&server, serde_json::json!(0)).await;
        ModelHandle::at(&server.uri(), "qwen3:8b")
            .keep(Keep::Unload)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_server_that_refuses_is_an_error_the_caller_can_ignore() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        let err = ModelHandle::at(&server.uri(), "qwen3:8b")
            .keep(Keep::Unload)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("404"), "{err:#}");
    }

    /// A backend that answers "Hello." and fails when told to.
    struct Stub {
        fail: bool,
    }

    #[async_trait]
    impl LlmProvider for Stub {
        fn name(&self) -> &str {
            "stub"
        }

        async fn chat(&self, _: &ChatRequest) -> Result<ChatResponse> {
            if self.fail {
                bail!("down");
            }
            Ok(ChatResponse {
                cut_short: false,
                message: hq_core::types::ChatMessage {
                    role: hq_core::types::MessageRole::Assistant,
                    content: "Hello.".into(),
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                    reasoning_content: None,
                    image_parts: Vec::new(),
                },
                input_tokens: 1,
                output_tokens: 1,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                provider_cost_usd: None,
                model: "qwen3:8b".into(),
            })
        }

        async fn chat_stream(
            &self,
            request: &ChatRequest,
        ) -> Result<Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>> {
            Ok(crate::provider::response_to_stream(
                self.chat(request).await?,
            ))
        }
    }

    fn hold_on(server: &MockServer, times: u64) -> impl std::future::Future<Output = ()> + '_ {
        Mock::given(method("POST"))
            .and(path("/api/generate"))
            .and(body_partial_json(
                serde_json::json!({"model": "qwen3:8b", "keep_alive": "1h"}),
            ))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"done": true})),
            )
            .expect(times)
            .mount(server)
    }

    fn request() -> ChatRequest {
        ChatRequest {
            model: "qwen3:8b".into(),
            messages: Vec::new(),
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        }
    }

    fn held(server: &MockServer, fail: bool) -> HoldProvider {
        HoldProvider {
            inner: Arc::new(Stub { fail }),
            handle: ModelHandle::at(&server.uri(), "qwen3:8b"),
        }
    }

    #[tokio::test]
    async fn a_finished_answer_keeps_the_model_and_a_failed_one_does_not() {
        let server = MockServer::start().await;
        hold_on(&server, 1).await;
        assert_eq!(
            held(&server, false)
                .chat(&request())
                .await
                .unwrap()
                .message
                .content,
            "Hello."
        );
        held(&server, true).chat(&request()).await.unwrap_err();
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.verify().await;
    }

    #[tokio::test]
    async fn a_stream_keeps_the_model_once_when_it_ends_and_when_it_is_dropped_half_way() {
        use tokio_stream::StreamExt;
        let server = MockServer::start().await;
        hold_on(&server, 2).await;
        let mut whole = held(&server, false).chat_stream(&request()).await.unwrap();
        while whole.next().await.is_some() {}
        drop(whole);
        // The owner stopped this one after the first chunk.
        let mut stopped = held(&server, false).chat_stream(&request()).await.unwrap();
        stopped.next().await;
        drop(stopped);
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.verify().await;
    }

    #[test]
    fn only_a_model_server_backend_gets_a_handle() {
        use hq_core::config::{BackendKind, SHARED_MODEL_KEY_ENV, WireApi};
        let entry = |endpoint: &str, key: &str, socket: Option<&str>| BackendEntry {
            name: "b".into(),
            kind: BackendKind::OpenaiCompatible,
            endpoint: Some(endpoint.into()),
            credential_env: Some(key.into()),
            model: Some("qwen3:8b".into()),
            effort: None,
            wire: WireApi::default(),
            enabled: true,
            unix_socket: socket.map(Into::into),
            prompted_tools: false,
        };
        assert!(ModelHandle::of(&entry("http://localhost:11434/v1", "K", None)).is_some());
        assert!(ModelHandle::of(&entry("https://api.example.test/v1", "K", None)).is_none());
        #[cfg(unix)]
        {
            let lent = entry(
                "http://localhost/v1",
                SHARED_MODEL_KEY_ENV,
                Some("/tmp/x.sock"),
            );
            assert!(ModelHandle::of(&lent).is_some());
            let mut nameless = lent;
            nameless.model = None;
            assert!(ModelHandle::of(&nameless).is_none());
        }
    }
}
