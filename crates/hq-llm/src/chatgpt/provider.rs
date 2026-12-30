//! Turns answered by the plan, over the public Responses API.
//!
//! The route takes less than the full API: the request must stream and must not be stored, the
//! sampling and output-limit settings are refused, and function tools come grouped in a namespace
//! (<https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations>).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use async_trait::async_trait;
use futures::StreamExt;
use hq_core::types::{ChatMessage, MessageRole, ToolCall};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Failure, Plan};
use crate::provider::{
    ChatRequest, ChatResponse, ChunkStream, LlmError, LlmProvider, StreamChunk, tool_arguments,
};

/// Whether the last request was turned away because the plan, or HQ's share of it, is used up.
/// OpenAI tells apps nothing else about what is left.
static LIMIT_REACHED: AtomicBool = AtomicBool::new(false);

pub fn limit_reached() -> bool {
    LIMIT_REACHED.load(Ordering::Relaxed)
}

/// The group HQ's tools are sent in.
const NAMESPACE: &str = "hq";

/// How much of the instructions names the cache: the part that stays the same from turn to turn.
const CACHE_KEY_CHARS: usize = 4_000;

/// Sent on requests that begin the same way, so they reach a server that has that beginning
/// cached and it is not read again at full price. A hash, so it says nothing by itself, and well
/// under the 64 characters the route takes. The chat, a helper and a summary each open
/// differently and so get their own.
fn cache_key(body: &Value) -> String {
    let start: String = body["instructions"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(CACHE_KEY_CHARS)
        .collect();
    let digest = Sha256::new()
        .chain_update(body["model"].as_str().unwrap_or_default())
        .chain_update([0])
        .chain_update(start)
        .finalize();
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("hq-{hex}")
}

#[derive(Clone, Default)]
pub struct ChatgptProvider {
    plan: Plan,
    effort: Option<String>,
}

impl ChatgptProvider {
    pub fn new(effort: Option<String>) -> Self {
        Self::with_plan(Plan::default(), effort)
    }

    pub fn with_plan(plan: Plan, effort: Option<String>) -> Self {
        Self {
            plan,
            effort: effort.filter(|e| !e.trim().is_empty()),
        }
    }

    pub(super) fn body(&self, request: &ChatRequest, grouped: bool) -> Value {
        let mut body = crate::responses::build_body(request, true);
        if let Some(fields) = body.as_object_mut() {
            fields.remove("max_output_tokens");
        }
        if let Some(effort) = &self.effort {
            body["reasoning"] = json!({ "effort": effort });
        }
        body["prompt_cache_key"] = json!(cache_key(&body));
        if !grouped {
            return body;
        }
        if let Some(tools) = body.get_mut("tools").map(Value::take) {
            body["tools"] = json!([{
                "type": "namespace",
                "name": NAMESPACE,
                "description": "HQ's tools.",
                "tools": tools,
            }]);
        }
        // A call is replayed with the group it was made in, or the API cannot place it.
        for item in body["input"].as_array_mut().into_iter().flatten() {
            if item["type"] == "function_call" {
                item["namespace"] = json!(NAMESPACE);
            }
        }
        body
    }

    async fn post(&self, body: &Value) -> Result<reqwest::Response, LlmError> {
        let mut stale: Option<String> = None;
        loop {
            let token = super::access_token(&self.plan, stale.as_deref())
                .await
                .map_err(llm_error)?;
            let mut builder = crate::http::chat_client()
                .post(format!("{}/responses", self.plan.endpoints.api))
                .bearer_auth(&token)
                .header("Accept", "text/event-stream")
                .json(body);
            // Codex names its conversation this way too, and the plan's cache follows it.
            if let Some(key) = body["prompt_cache_key"].as_str() {
                builder = builder.header("session-id", key);
            }
            let resp =
                crate::stream::send(builder, Some(crate::http::STREAM_START_TIMEOUT)).await?;
            crate::ratelimit::observe(&self.plan.endpoints.api, resp.headers());
            if resp.status().is_success() {
                LIMIT_REACHED.store(false, Ordering::Relaxed);
                return Ok(resp);
            }
            // A token ended early (signed out elsewhere, or a clock that is off): renew once.
            if resp.status().as_u16() == 401 && stale.is_none() {
                stale = Some(token);
                continue;
            }
            let error = crate::provider_error::from_response(resp).await;
            if matches!(error, LlmError::Auth { status: 402, .. }) {
                LIMIT_REACHED.store(true, Ordering::Relaxed);
            }
            return Err(error);
        }
    }

    /// One attempt at a reply.
    async fn open(&self, request: &ChatRequest) -> Result<ChunkStream> {
        let mut body = self.body(request, true);
        let mut answer = self.post(&body).await;
        // A route that stops taking the cache name still answers without it.
        if let Err(LlmError::Refused {
            status: 400,
            message,
        }) = &answer
            && message.contains("prompt_cache_key")
        {
            tracing::warn!("ChatGPT refused the cache key ({message}), sending without it");
            if let Some(fields) = body.as_object_mut() {
                fields.remove("prompt_cache_key");
            }
            answer = self.post(&body).await;
        }
        let resp = match answer {
            // Should the route stop taking groups, the plain tool list is the other form.
            Err(LlmError::Refused {
                status: 400,
                message,
            }) if !request.tools.is_empty() && message.contains("namespace") => {
                tracing::warn!("ChatGPT refused grouped tools ({message}), sending them flat");
                let mut flat = self.body(request, false);
                if body.get("prompt_cache_key").is_none()
                    && let Some(fields) = flat.as_object_mut()
                {
                    fields.remove("prompt_cache_key");
                }
                self.post(&flat).await?
            }
            answer => answer?,
        };
        Ok(crate::stream::pump(
            resp,
            Some(crate::http::STREAM_IDLE_TIMEOUT),
            crate::responses::StreamState::default(),
        ))
    }
}

fn llm_error(failure: Failure) -> LlmError {
    match failure {
        Failure::Unreachable(why) => LlmError::Network(why),
        Failure::NotSaved(why) => LlmError::Other(anyhow::anyhow!(why)),
        other => LlmError::Auth {
            status: 401,
            message: other.to_string(),
        },
    }
}

/// A whole reply from its pieces: the route only streams.
async fn collect(mut stream: ChunkStream, model: &str) -> Result<ChatResponse> {
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut response = ChatResponse {
        cut_short: false,
        message: ChatMessage {
            role: MessageRole::Assistant,
            content: String::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
            image_parts: Vec::new(),
        },
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        provider_cost_usd: None,
        model: model.to_string(),
    };
    while let Some(chunk) = stream.next().await {
        match chunk? {
            StreamChunk::Text(t) => text.push_str(&t),
            StreamChunk::Reasoning(t) => reasoning.push_str(&t),
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let call = calls.entry(index).or_default();
                call.0 = id.unwrap_or_else(|| std::mem::take(&mut call.0));
                call.1 = name.unwrap_or_else(|| std::mem::take(&mut call.1));
                call.2.push_str(&arguments_delta);
            }
            StreamChunk::CutShort => response.cut_short = true,
            StreamChunk::ModelInfo(m) => response.model = m,
            StreamChunk::Usage {
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
            } => {
                response.input_tokens = input_tokens;
                response.output_tokens = output_tokens;
                response.cache_read_tokens = cache_read_tokens;
                response.cache_write_tokens = cache_write_tokens;
            }
            StreamChunk::Billing {
                cost_usd,
                reasoning_tokens,
            } => {
                response.provider_cost_usd = cost_usd;
                response.reasoning_tokens = reasoning_tokens;
            }
            StreamChunk::Done => {}
        }
    }
    response.message.content = text;
    response.message.reasoning_content = (!reasoning.is_empty()).then_some(reasoning);
    response.message.tool_calls = calls
        .into_values()
        .map(|(id, name, arguments)| ToolCall {
            id,
            name,
            arguments: tool_arguments(&arguments),
        })
        .collect();
    Ok(response)
}

#[async_trait]
impl LlmProvider for ChatgptProvider {
    fn name(&self) -> &str {
        super::BACKEND_NAME
    }

    async fn warm(&self) -> bool {
        // A failure is for the request itself to meet.
        let _ = super::access_token(&self.plan, None).await;
        crate::http::open_connection(&crate::http::chat_client(), &self.plan.endpoints.api).await
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        crate::stream::retried(|| async {
            collect(self.open(request).await?, &request.model).await
        })
        .await
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        let (provider, request) = (self.clone(), request.clone());
        crate::stream::open_retried(Arc::new(move || {
            let (provider, request) = (provider.clone(), request.clone());
            Box::pin(async move { provider.open(&request).await })
        }))
        .await
    }
}
