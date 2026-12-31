//! Chat and streaming transport: the `LlmProvider` impl over `/chat/completions` and `/responses`.

use anyhow::{Context, Result};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;

use super::stream::{ChatDecoder, Usage};
use super::wire::{build_request, parse_flexible_response};
use super::{
    COPILOT_INTEGRATOR_FLAP_MAX_ATTEMPTS, COPILOT_INTEGRATOR_FLAP_RETRY_DELAY, OpenRouterProvider,
};
use crate::provider::{ChatRequest, ChatResponse, ChunkStream, LlmError, LlmProvider};
use crate::stream::{Decoder, open_retried, pump, retried};

/// GPT Luna is the small model of its family and answers at `medium` unless told otherwise. One
/// step up trades some speed and output tokens for better work with HQ's tools.
const LUNA_EFFORT: &str = "high";

/// One request as it goes out, kept so it can be sent again.
#[derive(Clone)]
struct Outgoing {
    path: &'static str,
    body: serde_json::Value,
    /// OpenCode Go's conversation id, for that endpoint only.
    session: Option<String>,
}

/// HQ's name for the providers that show which app a call came from.
fn with_app_name(
    builder: reqwest::RequestBuilder,
    referer: Option<&str>,
) -> reqwest::RequestBuilder {
    let builder = builder.header("X-Title", "Agent HQ");
    match referer {
        Some(r) => builder.header("HTTP-Referer", r),
        None => builder,
    }
}

#[async_trait]
impl LlmProvider for OpenRouterProvider {
    fn name(&self) -> &str {
        "openrouter"
    }

    async fn warm(&self) -> bool {
        let (base, _) = self.copilot_aware_credential(false).await;
        crate::http::open_connection(&self.http, &base).await
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        let out = self.outgoing(request, false)?;
        let json = retried(|| self.post_buffered(&out)).await?;
        if self.responses_api {
            let scope = self.reasoning_scope(&request.model);
            return crate::responses::parse_response_keeping(&json, &request.model, scope);
        }
        let finish = &json["choices"][0]["finish_reason"];
        if finish == "content_filter" {
            return Err(crate::provider_error::filtered().into());
        }
        let usage = Usage::read(&json["usage"], self.is_openrouter_endpoint());
        Ok(ChatResponse {
            cut_short: finish == "length",
            message: parse_flexible_response(&json)?,
            input_tokens: usage.input,
            output_tokens: usage.output,
            cache_read_tokens: usage.cache_read,
            cache_write_tokens: 0,
            reasoning_tokens: usage.reasoning,
            provider_cost_usd: usage.cost_usd,
            model: json["model"].as_str().unwrap_or(&request.model).to_string(),
        })
    }

    async fn chat_stream(&self, request: &ChatRequest) -> Result<ChunkStream> {
        let out = self.outgoing(request, true)?;
        let model = request.model.clone();
        let provider = self.clone();
        open_retried(Arc::new(move || {
            let (provider, out, model) = (provider.clone(), out.clone(), model.clone());
            Box::pin(async move {
                if provider.responses_api {
                    let scope = provider.reasoning_scope(&model);
                    let decoder = crate::responses::StreamState::keeping(scope);
                    return provider.open(&out, decoder).await;
                }
                let decoder = ChatDecoder::new(
                    &model,
                    provider.is_opencode_go_endpoint(),
                    provider.is_openrouter_endpoint(),
                );
                provider.open(&out, decoder).await
            })
        }))
        .await
    }
}

impl OpenRouterProvider {
    fn reasoning_scope(&self, model: &str) -> u64 {
        crate::reasoning_replay::scope(&self.api_base, &self.api_key, model)
    }

    /// How hard to think on this request: the backend's `effort`, else [`LUNA_EFFORT`] for a
    /// Luna model on Copilot doing agent work. A request without tools is a title, a summary or
    /// the like, which keeps the service's own level.
    fn responses_effort(&self, request: &ChatRequest) -> Option<&str> {
        self.thinking_effort.as_deref().or_else(|| {
            (self.is_copilot_endpoint()
                && !request.tools.is_empty()
                && request.model.contains("-luna"))
            .then_some(LUNA_EFFORT)
        })
    }

    /// The request in this endpoint's wire format.
    fn outgoing(&self, request: &ChatRequest, stream: bool) -> Result<Outgoing> {
        let session = self
            .is_opencode_go_endpoint()
            .then(|| super::opencode_session_id(request));
        if self.responses_api {
            let mut body = crate::responses::build_body(request, stream);
            if let Some(effort) = self.responses_effort(request) {
                body["reasoning"] = serde_json::json!({"effort": effort});
            }
            if self.is_copilot_endpoint()
                && crate::cache_marks::takes_breakpoints(&request.model)
                && !crate::cache_marks::refused(self.reasoning_scope(&request.model))
            {
                crate::cache_marks::mark_responses(&mut body);
            }
            crate::reasoning_replay::restore(&mut body, self.reasoning_scope(&request.model));
            return Ok(Outgoing {
                path: "/responses",
                body,
                session,
            });
        }
        let mut body =
            serde_json::to_value(build_request(request)?).context("serialize request")?;
        if stream {
            body["stream"] = serde_json::json!(true);
            // Asks for a last frame with the token counts. Services that ignore it leave it out.
            body["stream_options"] = serde_json::json!({"include_usage": true});
        }
        self.mutate_body_for_endpoint(&mut body, request);
        Ok(Outgoing {
            path: "/chat/completions",
            body,
            session,
        })
    }

    /// Open a streamed reply. A model on this machine or the local network may read a long prompt
    /// for minutes before it says anything, so only a server across the internet is watched for a
    /// dead link.
    async fn open(&self, out: &Outgoing, decoder: impl Decoder) -> Result<ChunkStream> {
        let remote = crate::http::is_remote_host(&self.api_base);
        let wait = remote.then_some(crate::http::STREAM_START_TIMEOUT);
        let idle = self
            .stream_idle
            .or_else(|| remote.then_some(crate::http::STREAM_IDLE_TIMEOUT));
        let resp = self.post(out, Some(wait)).await?;
        Ok(pump(resp, idle, decoder))
    }

    /// Send a buffered request and read its JSON. Some services answer 200 with an error inside.
    async fn post_buffered(&self, out: &Outgoing) -> Result<serde_json::Value> {
        let resp = self.post(out, None).await?;
        let text = resp
            .text()
            .await
            .map_err(|e| LlmError::Network(format!("failed to read response: {e}")))?;
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| LlmError::Other(anyhow::anyhow!("failed to read response: {e}")))?;
        if json.get("error").is_some_and(|e| !e.is_null()) {
            return Err(crate::provider_error::classify(None, None, &text).into());
        }
        Ok(json)
    }

    /// Send `out` and return the 2xx response, or the error the answer stands for.
    ///
    /// Two of Copilot's refusals are not final and are answered here: the entitlement check that
    /// fails at random (see [`COPILOT_INTEGRATOR_FLAP_MAX_ATTEMPTS`]), and a 401 for a session
    /// token that ran out early or was replaced, which a new exchange fixes.
    ///
    /// `stream` is `None` for a buffered call, whose headers come only when the whole answer is
    /// ready, else how long the headers of a stream may take.
    async fn post(
        &self,
        out: &Outgoing,
        stream: Option<Option<Duration>>,
    ) -> Result<reqwest::Response, LlmError> {
        let copilot = self.is_copilot_endpoint();
        let pictures = copilot && crate::tool_images::body_has_pictures(&out.body);
        let mut credential = self.copilot_aware_credential(false).await;
        let mut renewed = false;
        let mut attempt = 0u32;
        // The body without its cache marks, once a request with them was turned down.
        let mut unmarked: Option<serde_json::Value> = None;
        // The body without its reasoning fields, once the service has turned them down.
        let mut plain: Option<(serde_json::Value, crate::reasoning_replay::Stripped)> = None;
        loop {
            attempt += 1;
            let (api_base, auth_token) = &credential;
            let mut builder = self
                .http
                .post(format!("{api_base}{}", out.path))
                .header("Authorization", format!("Bearer {auth_token}"));
            if copilot {
                builder = self.attach_copilot_headers(builder, pictures);
                builder = crate::copilot_tiers::say_long_context(
                    builder,
                    out.body["model"].as_str().unwrap_or_default(),
                );
            } else {
                builder = with_app_name(builder, hq_core::config::http_referer().as_deref());
            }
            if let Some(session) = &out.session {
                builder = builder
                    .header("x-opencode-session", session)
                    .header("User-Agent", super::OPENCODE_USER_AGENT);
            }
            let sent = plain.as_ref().map(|(body, _)| body).or(unmarked.as_ref());
            let builder = builder.json(sent.unwrap_or(&out.body));
            let resp = match stream {
                Some(wait) => {
                    crate::stream::send(builder.header("Accept", "text/event-stream"), wait).await?
                }
                None => builder
                    .send()
                    .await
                    .map_err(|e| LlmError::from_request_error(&e))?,
            };
            crate::ratelimit::observe(&self.api_base, resp.headers());
            if resp.status().is_success() {
                if let Some((body, what)) = &plain {
                    let model = body["model"].as_str().unwrap_or_default();
                    crate::reasoning_replay::recovered(self.reasoning_scope(model), *what);
                } else if let Some(body) = &unmarked {
                    let model = body["model"].as_str().unwrap_or_default();
                    tracing::warn!(model, "cache marks were turned down, leaving them out");
                    crate::cache_marks::refuse(self.reasoning_scope(model));
                }
                return Ok(resp);
            }
            if copilot && resp.status().as_u16() == 401 && !renewed {
                tracing::info!("Copilot turned the session token down, getting a new one");
                renewed = true;
                credential = self.copilot_aware_credential(true).await;
                continue;
            }
            let error = crate::provider_error::from_response(resp).await;
            let flapped = matches!(&error, LlmError::Auth { message, .. }
                if message.starts_with(crate::provider_error::MODEL_FLAP_CODE));
            if flapped && attempt < COPILOT_INTEGRATOR_FLAP_MAX_ATTEMPTS {
                tracing::warn!(attempt, "Copilot's entitlement check said no, asking again");
                tokio::time::sleep(COPILOT_INTEGRATOR_FLAP_RETRY_DELAY).await;
                continue;
            }
            if self.responses_api
                && plain.is_none()
                && matches!(error, LlmError::Refused { status: 400, .. })
            {
                // The cache marks go first: they cost nothing to do without.
                let mut body = out.body.clone();
                if crate::cache_marks::unmark_responses(&mut body) && unmarked.is_none() {
                    unmarked = Some(body);
                    continue;
                }
                if let Some(what) = crate::reasoning_replay::strip(&mut body) {
                    tracing::warn!(
                        "request refused ({error}), sending it without reasoning fields"
                    );
                    plain = Some((body, what));
                    continue;
                }
            }
            return Err(error);
        }
    }
}

#[cfg(test)]
mod app_name_tests {
    use super::with_app_name;

    fn built(referer: Option<&str>) -> reqwest::Request {
        let client = reqwest::Client::new();
        with_app_name(client.post("http://localhost/x"), referer)
            .build()
            .unwrap()
    }

    #[test]
    fn referer_header_is_omitted_unless_configured() {
        assert!(built(None).headers().get("HTTP-Referer").is_none());
    }

    #[test]
    fn configured_referer_is_sent() {
        let req = built(Some("https://hq.example.com"));
        assert_eq!(req.headers()["HTTP-Referer"], "https://hq.example.com");
    }
}

#[cfg(test)]
mod cache_mark_tests {
    use super::OpenRouterProvider;
    use crate::provider::ChatRequest;
    use hq_core::types::{ChatMessage, MessageRole, TURN_CONTEXT_HEADER};

    fn said(role: MessageRole, text: &str) -> ChatMessage {
        ChatMessage {
            image_parts: Vec::new(),
            role,
            content: text.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        }
    }

    fn sent(base: &str, model: &str) -> String {
        let request = ChatRequest {
            model: model.to_string(),
            messages: vec![
                said(MessageRole::User, "question one"),
                said(MessageRole::Assistant, "answer one"),
                said(
                    MessageRole::User,
                    &format!("{TURN_CONTEXT_HEADER}\nmemories"),
                ),
                said(MessageRole::User, "question two"),
            ],
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        };
        let provider = OpenRouterProvider::new_with_base("k", base).with_responses_api(true);
        provider.outgoing(&request, false).unwrap().body.to_string()
    }

    #[test]
    fn only_a_newer_gpt_model_on_copilot_is_marked() {
        let copilot = "https://api.business.githubcopilot.com";
        assert!(sent(copilot, "gpt-6-luna").contains("prompt_cache_breakpoint"));
        assert!(!sent(copilot, "gpt-5.4").contains("prompt_cache_breakpoint"));
        assert!(!sent("https://example.com/v1", "gpt-6-luna").contains("prompt_cache_breakpoint"));
    }
}
