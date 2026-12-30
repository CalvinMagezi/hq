use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{ChatMessage, ToolDefinition};
use std::pin::Pin;
use std::time::Duration;
use tokio_stream::Stream;

// ─── Structured LLM error types ─────────────────────────────

/// Structured error type for LLM API calls.
/// Enables targeted retry logic instead of string matching.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    /// 429 — rate limited. May include a retry-after duration.
    #[error("rate limited{}", .retry_after.map(|d| format!(" (retry after {}s)", d.as_secs())).unwrap_or_default())]
    RateLimit { retry_after: Option<Duration> },

    /// 529 or "overloaded" — provider is temporarily overloaded.
    #[error("provider overloaded")]
    Overloaded,

    /// 401/403 — authentication or authorization failure.
    #[error("auth error ({status}): {message}")]
    Auth { status: u16, message: String },

    /// 5xx — server error.
    #[error("server error ({status}): {message}")]
    ServerError { status: u16, message: String },

    /// A 4xx that is none of the above: the provider turned this request down. Sending the same
    /// request there again gives the same answer, but another backend may take it.
    #[error("request refused ({status}): {message}")]
    Refused { status: u16, message: String },

    /// The prompt is longer than the model can read.
    #[error("context overflow: {message}")]
    ContextOverflow { message: String },

    /// Network / connection error (ECONNRESET, timeout, DNS, etc.)
    #[error("network error: {0}")]
    Network(String),

    /// Any other error.
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

impl LlmError {
    /// Maps into the shared Agent-HQ middleware taxonomy for retries and adapters.
    #[inline]
    pub fn runtime_error_kind(&self) -> hq_core::middleware::RuntimeErrorKind {
        use hq_core::middleware::RuntimeErrorKind::*;
        match self {
            LlmError::RateLimit { .. }
            | LlmError::Overloaded
            | LlmError::ServerError { .. }
            | LlmError::Network(_) => Transient,
            LlmError::Auth { .. } => AuthN,
            LlmError::ContextOverflow { .. } => Capacity,
            LlmError::Refused { .. } | LlmError::Other(_) => Permanent,
        }
    }

    /// Whether this error is transient and the request should be retried.
    pub fn is_transient(&self) -> bool {
        self.runtime_error_kind().is_retryable()
    }

    /// Whether a backend chain should try its next backend after this error,
    /// before any output. The one failover policy both chains share: outages,
    /// rate limits, auth and refusals move on; an overflow would overflow the
    /// next backend too; an unclassified error is each chain's own call.
    pub fn fails_over(&self) -> bool {
        use hq_core::middleware::RuntimeErrorKind::{AuthN, Transient};
        matches!(self, LlmError::Refused { .. })
            || matches!(self.runtime_error_kind(), Transient | AuthN)
    }

    /// Construct from an HTTP status code and response body, whichever wire it came over.
    pub fn from_http(status: u16, body: &str) -> Self {
        crate::provider_error::classify(Some(status), None, body)
    }

    /// Construct from a reqwest or network-level error.
    pub fn from_request_error(e: &reqwest::Error) -> Self {
        if e.is_timeout() {
            return LlmError::Network(format!("request timeout: {e}"));
        }
        if e.is_connect() {
            return LlmError::Network(format!("connection failed: {e}"));
        }
        LlmError::Network(e.to_string())
    }
}

/// A streamed reply, whichever provider it comes from.
pub type ChunkStream = Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>;

/// A chunk from a streaming LLM response.
#[derive(Debug, Clone)]
pub enum StreamChunk {
    /// Text content delta
    Text(String),
    /// Reasoning/thinking delta from reasoning-capable models (OpenRouter `reasoning`,
    /// DeepSeek/Kimi `reasoning_content`). Surfaced separately from the final answer.
    Reasoning(String),
    /// Tool call being built (id, name, argument delta)
    ToolCallDelta {
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments_delta: String,
    },
    /// The model reached its output limit, so what came is not the whole answer. Sent before
    /// `Done`; a reply that ended by itself has none.
    CutShort,
    /// Stream finished
    Done,
    /// Usage information
    Usage {
        input_tokens: u32,
        output_tokens: u32,
        /// Prompt tokens served from the provider's cache (billed cheaper).
        /// Zero for providers/streams that don't report a cache split.
        cache_read_tokens: u32,
        /// Prompt tokens written into the provider's cache this turn.
        /// Zero for providers/streams that don't report a cache split.
        cache_write_tokens: u32,
    },
    /// Actual model name from the provider response.
    ModelInfo(String),
    /// What the provider says it billed for the call and how many reasoning tokens it spent.
    /// Sent after `Usage` by providers that report either; absent otherwise.
    Billing {
        cost_usd: Option<f64>,
        reasoning_tokens: u32,
    },
}

/// Request to the LLM.
#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDefinition>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

/// Non-streaming response from the LLM.
#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub message: ChatMessage,
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// Prompt tokens served from the KV cache (billed at a reduced rate by Anthropic).
    /// Zero for providers that don't support prompt caching.
    /// Distilled from claude-code's QueryEngine token accumulation.
    pub cache_read_tokens: u32,
    /// Prompt tokens written into the KV cache this turn.
    /// Zero for providers that don't support prompt caching.
    pub cache_write_tokens: u32,
    /// Reasoning tokens, already counted inside `output_tokens`. Zero when not reported.
    pub reasoning_tokens: u32,
    /// The provider's own billed figure for this call, when it reports one.
    pub provider_cost_usd: Option<f64>,
    pub model: String,
    /// The model reached its output limit, so this is not the whole answer.
    pub cut_short: bool,
}

/// A tool call's arguments as the model wrote them. No text is a call without arguments. Text that
/// is not a JSON object (cut in the middle, or badly written) stays a string, so nothing takes it
/// for a call without arguments and runs it.
pub fn tool_arguments(text: &str) -> serde_json::Value {
    if text.trim().is_empty() {
        return serde_json::json!({});
    }
    match serde_json::from_str(text) {
        Ok(serde_json::Value::Null) => serde_json::json!({}),
        Ok(value) => value,
        Err(_) => serde_json::Value::String(text.to_string()),
    }
}

/// Trait for LLM providers (OpenRouter, Anthropic, Google, Ollama).
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Provider name (e.g., "openrouter", "anthropic")
    fn name(&self) -> &str;

    /// Get ready for a request that is about to come: renew the sign-in and open the connection, so
    /// the work done to build the request and the handshakes happen side by side. Sends nothing of
    /// the chat, and a failure is for the request itself to meet. Does nothing unless a provider
    /// has something to prepare. False when the server was tried and could not be reached.
    async fn warm(&self) -> bool {
        true
    }

    /// Non-streaming chat completion.
    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse>;

    /// Streaming chat completion.
    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream>;

    /// Whether this provider already records its calls and asks the budget gate, so it must not be
    /// wrapped a second time.
    fn is_instrumented(&self) -> bool {
        false
    }
}

/// Convert a non-streaming `ChatResponse` into a synthetic stream.
pub(crate) fn response_to_stream(resp: ChatResponse) -> ChunkStream {
    let mut chunks: Vec<Result<StreamChunk>> = Vec::new();

    if let Some(reasoning) = resp.message.reasoning_content.filter(|r| !r.is_empty()) {
        chunks.push(Ok(StreamChunk::Reasoning(reasoning)));
    }

    if !resp.model.is_empty() {
        chunks.push(Ok(StreamChunk::ModelInfo(resp.model)));
    }

    if !resp.message.content.is_empty() {
        chunks.push(Ok(StreamChunk::Text(resp.message.content)));
    }

    for (i, tc) in resp.message.tool_calls.iter().enumerate() {
        chunks.push(Ok(StreamChunk::ToolCallDelta {
            index: i,
            id: Some(tc.id.clone()),
            name: Some(tc.name.clone()),
            arguments_delta: String::new(),
        }));
        let args_str = match &tc.arguments {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        chunks.push(Ok(StreamChunk::ToolCallDelta {
            index: i,
            id: None,
            name: None,
            arguments_delta: args_str,
        }));
    }

    chunks.push(Ok(StreamChunk::Usage {
        input_tokens: resp.input_tokens,
        output_tokens: resp.output_tokens,
        cache_read_tokens: resp.cache_read_tokens,
        cache_write_tokens: resp.cache_write_tokens,
    }));
    if resp.provider_cost_usd.is_some() || resp.reasoning_tokens > 0 {
        chunks.push(Ok(StreamChunk::Billing {
            cost_usd: resp.provider_cost_usd,
            reasoning_tokens: resp.reasoning_tokens,
        }));
    }

    chunks.push(Ok(StreamChunk::Done));

    Box::pin(futures::stream::iter(chunks))
}

#[cfg(test)]
mod tests {
    use super::{ChatMessage, ChatResponse, StreamChunk, response_to_stream};

    #[tokio::test]
    async fn a_buffered_reply_keeps_its_reasoning_and_billing() {
        use tokio_stream::StreamExt;
        let resp = ChatResponse {
            cut_short: false,
            message: ChatMessage {
                image_parts: Vec::new(),
                role: hq_core::types::MessageRole::Assistant,
                content: "hi".into(),
                tool_calls: vec![],
                tool_call_id: None,
                reasoning_content: Some("thinking".into()),
            },
            input_tokens: 1,
            output_tokens: 2,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 1,
            provider_cost_usd: Some(0.01),
            model: "m".into(),
        };
        let chunks: Vec<_> = response_to_stream(resp).collect().await;
        let chunks: Vec<_> = chunks.into_iter().map(Result::unwrap).collect();
        assert!(matches!(&chunks[0], StreamChunk::Reasoning(r) if r == "thinking"));
        assert!(chunks.iter().any(|c| matches!(
            c,
            StreamChunk::Billing {
                cost_usd: Some(_),
                reasoning_tokens: 1
            }
        )));
        assert!(matches!(chunks.last(), Some(StreamChunk::Done)));
    }
}
