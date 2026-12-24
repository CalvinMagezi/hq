//! Native Anthropic Messages API provider.
//!
//! A generic client for the Anthropic Messages API (`POST {base}/messages`),
//! implemented directly on top of the shared `reqwest` client plus `futures`
//! streaming — no Anthropic SDK is pulled in. It is configurable by API key and
//! base URL, so it targets both the canonical `api.anthropic.com` surface and
//! any gateway that speaks the same Messages wire format.
//!
//! Supported for HQ sessions:
//! - system extraction (system turns are hoisted into the top-level `system`
//!   field; the remaining user/assistant/tool turns keep their order),
//! - user / assistant / tool-result message mapping (tool results ride back as
//!   `tool_result` content blocks on a `user` turn), with coalescing of
//!   consecutive same-role turns as the Messages API expects,
//! - tool definitions (`input_schema`),
//! - buffered chat responses and SSE streaming: text deltas, thinking/reasoning
//!   deltas, `tool_use` start + `input_json_delta` assembly into
//!   [`StreamChunk::ToolCallDelta`], usage, model info, and a terminal `Done`,
//! - structured HTTP / network / auth / rate-limit / context errors.
//!
//! Protocol note: streaming [`StreamChunk::Usage`] now carries the prompt-cache
//! split (`cache_read_tokens`/`cache_write_tokens`) captured from the
//! `message_start` usage object, mirroring the buffered [`ChatResponse`] so cache
//! accounting is preserved across both paths. Replayed assistant `thinking`
//! blocks are intentionally omitted because the Messages API requires their
//! original signatures, which HQ's [`ChatMessage`] does not retain.

use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;

use crate::provider::{ChatRequest, ChatResponse, ChunkStream, LlmError, LlmProvider};
use crate::stream::{open_retried, pump, retried};

mod stream;
mod wire;

pub(crate) use stream::AnthropicStreamState;
pub(crate) use wire::{add_prompt_caching, build_messages_body, parse_answer};

/// Canonical base URL for the public Anthropic Messages API.
pub const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com/v1";

/// Default `anthropic-version` header. Pinned to the stable Messages release.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

/// The Messages API requires an explicit `max_tokens`; used when a caller omits
/// one so requests never fail validation for a missing field.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;

/// Native Anthropic Messages API provider.
///
/// Reuses the shared HTTP client so no new connection pool is introduced.
/// Construct with [`AnthropicProvider::new`] for the canonical endpoint, or
/// [`AnthropicProvider::new_with_base`] for a compatible gateway.
#[derive(Clone)]
pub struct AnthropicProvider {
    http: reqwest::Client,
    api_key: String,
    /// Base URL without a trailing slash. `/messages` is appended per request.
    api_base: String,
    version: String,
    default_max_tokens: u32,
}

impl AnthropicProvider {
    /// Provider pointed at the canonical Anthropic Messages API.
    pub fn new(api_key: &str) -> Self {
        Self::new_with_base(api_key, ANTHROPIC_BASE_URL)
    }

    /// Provider pointed at an explicit base URL (the canonical API or a gateway
    /// that speaks the same Messages wire format).
    pub fn new_with_base(api_key: &str, base_url: &str) -> Self {
        Self {
            http: crate::http::SHARED_HTTP_CLIENT.clone(),
            api_key: api_key.to_string(),
            api_base: base_url.trim_end_matches('/').to_string(),
            version: ANTHROPIC_VERSION.to_string(),
            default_max_tokens: DEFAULT_MAX_TOKENS,
        }
    }

    fn messages_url(&self) -> String {
        format!("{}/messages", self.api_base)
    }

    /// The Messages body for `request`. Prompt caching is turned on only for Anthropic's own API:
    /// gateways and Copilot's Messages endpoint may reject `cache_control`.
    fn body_for(&self, request: &ChatRequest, stream: bool) -> serde_json::Value {
        let request = self.for_api(request);
        let mut body = build_messages_body(&request, self.default_max_tokens, stream);
        if self.api_base == ANTHROPIC_BASE_URL {
            add_prompt_caching(&mut body);
        }
        body
    }

    /// The model id the first-party API expects. Catalogs such as OpenRouter write `vendor/model`
    /// slugs with a dotted version (`anthropic/claude-haiku-5.5`), while Anthropic's own ids carry
    /// neither (`claude-haiku-5-5`). Only that host gets the rewrite: gateways and Copilot's Messages
    /// endpoint publish their own ids, dots included.
    fn for_api<'a>(&self, request: &'a ChatRequest) -> std::borrow::Cow<'a, ChatRequest> {
        let model = &request.model;
        if self.api_base == ANTHROPIC_BASE_URL
            && (model.contains('.') || model.starts_with("anthropic/"))
        {
            let mut rewritten = request.clone();
            rewritten.model = model
                .strip_prefix("anthropic/")
                .unwrap_or(model)
                .replace('.', "-");
            return std::borrow::Cow::Owned(rewritten);
        }
        std::borrow::Cow::Borrowed(request)
    }
}

#[async_trait]
impl LlmProvider for AnthropicProvider {
    fn name(&self) -> &str {
        "anthropic"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        let body = self.body_for(request, false);
        let json = retried(|| async {
            let resp = self
                .post(&body)
                .send()
                .await
                .map_err(|e| LlmError::from_request_error(&e))?;
            read_answer(self.checked(resp).await?).await
        })
        .await?;
        parse_answer(&json, &request.model)
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        let body = self.body_for(request, true);
        let provider = self.clone();
        open_retried(Arc::new(move || {
            let (provider, body) = (provider.clone(), body.clone());
            Box::pin(async move {
                let post = provider.post(&body).header("accept", "text/event-stream");
                let resp =
                    crate::stream::send(post, Some(crate::http::STREAM_START_TIMEOUT)).await?;
                Ok(pump(
                    provider.checked(resp).await?,
                    Some(crate::http::STREAM_IDLE_TIMEOUT),
                    AnthropicStreamState::default(),
                ))
            })
        }))
        .await
    }
}

impl AnthropicProvider {
    fn post(&self, body: &serde_json::Value) -> reqwest::RequestBuilder {
        self.http
            .post(self.messages_url())
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", &self.version)
            .json(body)
    }

    /// The response when it is a 2xx, else the error it stands for.
    async fn checked(&self, resp: reqwest::Response) -> Result<reqwest::Response, LlmError> {
        crate::ratelimit::observe(&self.api_base, resp.headers());
        if resp.status().is_success() {
            return Ok(resp);
        }
        Err(crate::provider_error::from_response(resp).await)
    }
}

/// The JSON of a buffered 2xx answer.
pub(crate) async fn read_answer(resp: reqwest::Response) -> Result<serde_json::Value> {
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| LlmError::Network(format!("failed to read response: {e}")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| LlmError::Other(anyhow::anyhow!("failed to parse the answer: {e}")).into())
}

#[cfg(test)]
mod tests;
