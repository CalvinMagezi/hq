use async_openai::{Client, config::OpenAIConfig};
use hq_core::types::MessageRole;
use std::time::Duration;

use crate::provider::ChatRequest;

mod stream;
mod transport;
mod wire;

pub(crate) use wire::parse_flexible_response;
pub use wire::{build_request, classify_openai_error, parse_assistant_message};

/// Google AI's OpenAI-compatible endpoint.
pub const GEMINI_OPENAI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

/// The only temperature Kimi Code's coding endpoint accepts.
const KIMI_CODING_TEMPERATURE: f32 = 1.0;

/// GitHub's entitlement check bucketed the *raw* `gh`-CLI-minted Copilot
/// token under a narrower `copilot-4-cli` integrator non-deterministically
/// per request — live-verified with 10 identical requests (same token, 5
/// with Copilot's editor headers, 5 without) against `gemini-3.8-flash`:
/// both groups mixed 200s and 400s (`model_not_available_for_integrator`)
/// back to back, seconds apart, with no header or content difference between
/// attempts. Root-caused and fixed by exchanging the raw token for a
/// short-lived session token before every request (see
/// `copilot_aware_credential`, wired to `crate::copilot`'s exchange); this
/// retry loop stays as a belt-and-suspenders fallback for whatever residual
/// flap the exchanged token doesn't eliminate, and for the case where the
/// exchange itself isn't available for a given account/token type and this
/// endpoint is back to sending the raw token. A generic 400 (an actual
/// malformed request) is never retried.
const COPILOT_INTEGRATOR_FLAP_MAX_ATTEMPTS: u32 = 3;
const COPILOT_INTEGRATOR_FLAP_RETRY_DELAY: Duration = Duration::from_millis(800);

/// Generic OpenAI-compatible provider. Works with any API that follows the
/// OpenAI chat completions format: DeepSeek, Novita, SiliconFlow, MiniMax,
/// Kimi/Moonshot, Zhipu/GLM, Fireworks, Google AI, OpenRouter, etc.
///
/// Uses `reqwest` for non-streaming requests (handles non-standard response
/// fields from models like Qwen, Kimi, DeepSeek) and `async-openai` for
/// streaming (more tolerant of extra fields).
pub struct OpenRouterProvider {
    client: Client<OpenAIConfig>,
    http: reqwest::Client,
    api_key: String,
    api_base: String,
    /// Reasoning effort forwarded as `thinking: {"effort": ...}` on endpoints
    /// that support it (Kimi K3: low|high|max). None = server default.
    thinking_effort: Option<String>,
    /// Speak the Responses API (`/responses`) instead of chat completions.
    responses_api: bool,
    /// How long a raw stream may go without a byte before it counts as stalled.
    stream_idle: Duration,
    #[cfg(test)]
    opencode_host_override: bool,
}

impl OpenRouterProvider {
    pub fn new(api_key: &str) -> Self {
        Self::new_with_base(api_key, "https://openrouter.ai/api/v1")
    }

    /// Create a provider with a custom API base URL.
    /// Works with OpenAI-compatible APIs, including gateways for Anthropic or
    /// Google models exposed over `/chat/completions`. For the native Anthropic
    /// Messages API, use [`AnthropicProvider`](crate::anthropic::AnthropicProvider)
    /// instead.
    pub fn new_with_base(api_key: &str, base_url: &str) -> Self {
        let config = OpenAIConfig::new()
            .with_api_key(api_key)
            .with_api_base(base_url);

        let client = Client::with_config(config);
        let api_base = base_url.trim_end_matches('/').to_string();
        Self {
            client,
            http: crate::http::SHARED_HTTP_CLIENT.clone(),
            api_key: api_key.to_string(),
            api_base,
            thinking_effort: None,
            responses_api: false,
            stream_idle: crate::http::STREAM_IDLE_TIMEOUT,
            #[cfg(test)]
            opencode_host_override: false,
        }
    }

    /// Send every request through `http` instead of the shared client, streaming ones included.
    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.client = self.client.with_http_client(http.clone());
        self.http = http;
        self
    }

    /// How long a stream may go without a byte before it is given up as stalled.
    pub fn with_stream_idle(mut self, idle: Duration) -> Self {
        self.stream_idle = idle;
        self
    }

    /// Use the Responses API wire format (see [`crate::responses`]).
    pub fn with_responses_api(mut self, enabled: bool) -> Self {
        self.responses_api = enabled;
        self
    }

    /// Set the reasoning effort sent to thinking-capable endpoints.
    pub fn with_thinking_effort(mut self, effort: Option<String>) -> Self {
        self.thinking_effort = effort.filter(|e| !e.trim().is_empty());
        self
    }

    #[cfg(test)]
    pub(crate) fn with_opencode_headers_for_test(mut self) -> Self {
        self.opencode_host_override = true;
        self
    }

    fn is_kimi_family(&self) -> bool {
        self.api_base.contains("moonshot") || self.api_base.contains("kimi")
    }

    /// GitHub Copilot's `/chat/completions` proxy (used for non-Claude models
    /// like Gemini, since Claude models route through the native Messages
    /// API instead): its streamed chunks omit the `object` field entirely,
    /// which async-openai's typed client treats as a hard deserialize error
    /// on every chunk. Routed through [`Self::raw_sse_stream`] instead, whose
    /// parser patches the field in (see its doc comment).
    fn is_openrouter_endpoint(&self) -> bool {
        self.api_base.contains("openrouter.ai")
    }

    fn is_copilot_endpoint(&self) -> bool {
        self.api_base.contains("githubcopilot.com")
    }

    fn is_opencode_go_endpoint(&self) -> bool {
        #[cfg(test)]
        if self.opencode_host_override {
            return true;
        }
        is_opencode_go_host(&self.api_base)
    }

    /// Attach OpenCode Go's required session and user-agent headers when the
    /// endpoint host is exactly `opencode.ai`. A no-op for every other host.
    fn attach_opencode_headers(
        &self,
        builder: reqwest::RequestBuilder,
        request: &ChatRequest,
    ) -> reqwest::RequestBuilder {
        if !self.is_opencode_go_endpoint() {
            return builder;
        }
        builder
            .header("x-opencode-session", opencode_session_id(request))
            .header("User-Agent", OPENCODE_USER_AGENT)
    }

    /// Attach GitHub's editor-attribution headers when posting to a Copilot
    /// endpoint. Live-verified this is not cosmetic: GitHub scopes *model
    /// entitlement itself* to these headers — a request with only
    /// `Authorization`/`Content-Type` gets bucketed under a narrower default
    /// integrator (`copilot-4-cli`) whose model list excludes Gemini
    /// entirely, failing with `model_not_available_for_integrator` and (as of
    /// this fix) pointing straight at this header set as the remedy. A no-op
    /// for every other endpoint.
    fn attach_copilot_headers(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if !self.is_copilot_endpoint() {
            return builder;
        }
        builder
            .header("Editor-Version", crate::copilot::EDITOR_VERSION)
            .header(
                "Copilot-Integration-Id",
                crate::copilot::COPILOT_INTEGRATION_ID,
            )
            .header("Openai-Intent", crate::copilot::OPENAI_INTENT)
            .header("x-initiator", "agent")
    }

    /// Resolve the `(api_base, bearer_token)` pair to actually send. For a
    /// Copilot endpoint, this is the exchanged short-lived session token and
    /// its account-scoped API base rather than `self.api_key`/`self.api_base`
    /// straight through — see `copilot.rs`'s module doc comment for why
    /// sending the raw token directly flaps with
    /// `model_not_available_for_integrator`. A no-op for every other
    /// endpoint. Never fails: [`crate::copilot::cached_session_token_for`]
    /// falls back to the raw token itself when the exchange doesn't work for
    /// this account/token type, so this endpoint keeps working exactly as it
    /// did before the exchange existed in that case.
    async fn copilot_aware_credential(&self) -> (String, String) {
        if !self.is_copilot_endpoint() {
            return (self.api_base.clone(), self.api_key.clone());
        }
        match crate::copilot::cached_session_token_for(&self.api_key, false).await {
            Ok(session) => (
                session.api_base.unwrap_or_else(|| self.api_base.clone()),
                session.jwt,
            ),
            Err(_) => (self.api_base.clone(), self.api_key.clone()),
        }
    }

    /// Endpoint-specific request-body fixups shared by the buffered and
    /// streaming paths: DeepSeek reasoning replay, Kimi thinking control, and
    /// the Kimi Code temperature clamp.
    fn mutate_body_for_endpoint(&self, body: &mut serde_json::Value, request: &ChatRequest) {
        // For DeepSeek tool-call turns: replay reasoning_content from history or DeepSeek
        // returns 400 on the next request. Non-tool turns omit it to save tokens.
        if let Some(msgs) = body["messages"].as_array_mut() {
            for (i, chat_msg) in request.messages.iter().enumerate() {
                if chat_msg.role == MessageRole::Assistant
                    && !chat_msg.tool_calls.is_empty()
                    && let Some(ref rc) = chat_msg.reasoning_content
                    && let Some(m) = msgs.get_mut(i)
                {
                    m["reasoning_content"] = serde_json::json!(rc);
                }
            }
        }

        if self.is_kimi_family()
            && let Some(obj) = body.as_object_mut()
        {
            match &self.thinking_effort {
                // Kimi K3 effort control (validated live: `thinking.effort` is
                // parsed and rejected on invalid values; the sibling forms
                // `reasoning_effort`/`think_effort` are silently ignored).
                Some(effort) => {
                    obj.insert(
                        "thinking".to_string(),
                        serde_json::json!({"effort": effort}),
                    );
                }
                None => {
                    // Coding-endpoint models are thinking-only: omit the field
                    // and let the server default (high) apply. Other Kimi/
                    // Moonshot endpoints keep the K2.5 disable workaround
                    // ("reasoning_content missing" errors).
                    if !self.api_base.contains("kimi.com/coding") {
                        obj.insert(
                            "thinking".to_string(),
                            serde_json::json!({"type": "disabled"}),
                        );
                    }
                }
            }
        }

        // Claude through OpenRouter caches only when asked. A top-level `cache_control` turns on
        // automatic caching up to the last cacheable block, moving forward as the chat grows
        // (openrouter.ai/docs/features/prompt-caching). Other models there cache by prefix on
        // their own, so they get nothing extra.
        if self.api_base.contains("openrouter.ai")
            && body["model"]
                .as_str()
                .is_some_and(|m| m.starts_with("anthropic/"))
            && let Some(obj) = body.as_object_mut()
        {
            obj.entry("cache_control")
                .or_insert_with(|| serde_json::json!({"type": "ephemeral"}));
            if let Some(messages) = obj.get_mut("messages").and_then(|m| m.as_array_mut()) {
                mark_history_before_turn_context(messages);
            }
        }

        // Kimi Code's coding endpoint rejects any temperature but 1 ("invalid
        // temperature: only 1 is allowed for this model", confirmed live against
        // k3-256k, k3 and k2p7-code on 2026-07-26; the earlier 0.6 constraint
        // applied to K2.5 and no longer holds for any served model). Force it
        // here so every caller is correct regardless of what they pass.
        if self.api_base.contains("kimi.com/coding")
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert(
                "temperature".to_string(),
                serde_json::json!(KIMI_CODING_TEMPERATURE),
            );
        }
    }
}

/// `User-Agent` sent to OpenCode Go (required instead of the HTTP library default).
pub(crate) const OPENCODE_USER_AGENT: &str = concat!("agent-hq/", env!("CARGO_PKG_VERSION"));

/// True only when `api_base` parses as a URL whose host is exactly `opencode.ai`.
pub(crate) fn is_opencode_go_host(api_base: &str) -> bool {
    reqwest::Url::parse(api_base)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("opencode.ai")))
        .unwrap_or(false)
}

/// Stable per-conversation `x-opencode-session` value derived from the model
/// and the first non-system message. Because `ChatRequest` carries no explicit
/// conversation id, hashing the model plus the opening non-system turn keeps
/// the session id identical across all follow-up turns of one conversation.
pub(crate) fn opencode_session_id(request: &ChatRequest) -> String {
    let first_turn = request
        .messages
        .iter()
        .find(|m| m.role != MessageRole::System)
        .map(|m| m.content.as_str())
        .unwrap_or("");
    let payload = format!("{}\0{first_turn}", request.model);
    let digest = hq_core::approval_key::hmac_sha256(b"opencode-go-session-v1", payload.as_bytes());
    let mut id = String::with_capacity(3 + 32);
    id.push_str("hq-");
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut id, "{byte:02x}");
    }
    id
}

/// Puts a cache breakpoint on the message before the newest turn-context note. The note changes
/// every turn, so the automatic breakpoint at the end is never a prefix of the next request; this
/// one is, and the next turn reads the conversation so far from it. Tool results are left alone.
fn mark_history_before_turn_context(messages: &mut [serde_json::Value]) {
    let is_note = |m: &serde_json::Value| {
        m.get("content")
            .and_then(|c| c.as_str())
            .is_some_and(|c| c.starts_with(hq_core::types::TURN_CONTEXT_HEADER))
    };
    let Some(note) = messages.iter().rposition(is_note) else {
        return;
    };
    let Some(before) = note.checked_sub(1).and_then(|i| messages.get_mut(i)) else {
        return;
    };
    if before.get("role").and_then(|r| r.as_str()) == Some("tool") {
        return;
    }
    let Some(text) = before
        .get("content")
        .and_then(|c| c.as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
    else {
        return;
    };
    before["content"] = serde_json::json!([
        {"type": "text", "text": text, "cache_control": {"type": "ephemeral"}}
    ]);
}

#[cfg(test)]
mod cache_hint_tests {
    use super::OpenRouterProvider;
    use crate::provider::ChatRequest;

    fn body_for(provider: &OpenRouterProvider, model: &str) -> serde_json::Value {
        let request = ChatRequest {
            model: model.to_string(),
            messages: Vec::new(),
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        };
        let mut body = serde_json::json!({"model": model, "messages": []});
        provider.mutate_body_for_endpoint(&mut body, &request);
        body
    }

    #[test]
    fn claude_on_openrouter_marks_the_history_before_the_turn_note() {
        let openrouter = OpenRouterProvider::new("k");
        let request = ChatRequest {
            model: "anthropic/claude-haiku-5.5".to_string(),
            messages: Vec::new(),
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        };
        let note = format!("{}\nmemories", hq_core::types::TURN_CONTEXT_HEADER);
        let mut body = serde_json::json!({"model": "anthropic/claude-haiku-5.5", "messages": [
            {"role": "system", "content": "soul"},
            {"role": "user", "content": "q1"},
            {"role": "assistant", "content": "a1"},
            {"role": "user", "content": note},
            {"role": "user", "content": "q2"},
        ]});
        openrouter.mutate_body_for_endpoint(&mut body, &request);
        assert_eq!(body["messages"][2]["content"][0]["text"], "a1");
        assert_eq!(
            body["messages"][2]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        assert!(body["messages"][1]["content"].is_string());
        assert!(body["messages"][4]["content"].is_string());
    }

    #[test]
    fn context_meter_after_tool_results_keeps_openai_wire_valid_and_breakpoint_anchored() {
        use hq_core::types::{ChatMessage, MessageRole, ToolCall};

        let openrouter = OpenRouterProvider::new("k");
        let note = format!("{}\nmemories", hq_core::types::TURN_CONTEXT_HEADER);
        let mk = |role: MessageRole, content: &str| ChatMessage {
            image_parts: Vec::new(),
            role,
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        };
        let mut assistant_calls = mk(MessageRole::Assistant, "");
        assistant_calls.tool_calls = vec![
            ToolCall {
                id: "call_1".into(),
                name: "read_file".into(),
                arguments: serde_json::json!({"path": "a.rs"}),
            },
            ToolCall {
                id: "call_2".into(),
                name: "read_file".into(),
                arguments: serde_json::json!({"path": "b.rs"}),
            },
        ];
        let mut r1 = mk(MessageRole::Tool, "a");
        r1.tool_call_id = Some("call_1".into());
        let mut r2 = mk(MessageRole::Tool, "b");
        r2.tool_call_id = Some("call_2".into());
        let meter = mk(
            MessageRole::User,
            "[meter] step 1 | context 2k of 200k tokens | 0.1 min",
        );

        let request = ChatRequest {
            model: "anthropic/claude-haiku-5.5".to_string(),
            messages: vec![
                mk(MessageRole::System, "soul"),
                mk(MessageRole::User, "q1"),
                mk(MessageRole::Assistant, "a1"),
                mk(MessageRole::User, &note),
                mk(MessageRole::User, "q2"),
                assistant_calls,
                r1,
                r2,
                meter,
            ],
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        };

        let wire = super::build_request(&request).expect("valid openai request");
        let mut body = serde_json::to_value(&wire).expect("serializes");
        openrouter.mutate_body_for_endpoint(&mut body, &request);

        let msgs = body["messages"].as_array().unwrap();
        // Breakpoint stays on "a1" right before the turn-context note.
        assert_eq!(msgs[2]["content"][0]["text"], "a1");
        assert_eq!(msgs[2]["content"][0]["cache_control"]["type"], "ephemeral");
        // Tool call + all tool results precede the meter user message.
        assert_eq!(msgs[5]["role"], "assistant");
        assert_eq!(msgs[5]["tool_calls"].as_array().unwrap().len(), 2);
        assert_eq!(msgs[6]["role"], "tool");
        assert_eq!(msgs[6]["tool_call_id"], "call_1");
        assert_eq!(msgs[7]["role"], "tool");
        assert_eq!(msgs[7]["tool_call_id"], "call_2");
        assert_eq!(msgs[8]["role"], "user");
        assert!(
            msgs[8]["content"]
                .as_str()
                .unwrap()
                .starts_with(hq_core::types::CONTEXT_METER_PREFIX)
        );
        assert!(msgs[7]["content"].is_string());
        assert!(msgs[8]["content"].is_string());
    }

    #[test]
    fn claude_on_openrouter_asks_for_caching_and_nothing_else_does() {
        let openrouter = OpenRouterProvider::new("k");
        let body = body_for(&openrouter, "anthropic/claude-haiku-5.5");
        assert_eq!(body["cache_control"]["type"], "ephemeral");
        assert!(
            body_for(&openrouter, "deepseek/deepseek-chat")
                .get("cache_control")
                .is_none()
        );
        let other = OpenRouterProvider::new_with_base("k", "https://api.example.com/v1");
        assert!(
            body_for(&other, "anthropic/claude-haiku-5.5")
                .get("cache_control")
                .is_none()
        );
    }
}

#[cfg(test)]
mod integrator_flap_retry_tests {
    use super::OpenRouterProvider;
    use crate::provider::LlmProvider;
    use hq_core::types::{ChatMessage, MessageRole};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn user_request() -> crate::provider::ChatRequest {
        crate::provider::ChatRequest {
            model: "gemini-3.8-flash".to_string(),
            messages: vec![ChatMessage {
                image_parts: Vec::new(),
                role: MessageRole::User,
                content: "hi".to_string(),
                tool_calls: vec![],
                tool_call_id: None,
                reasoning_content: None,
            }],
            tools: vec![],
            temperature: None,
            max_tokens: None,
        }
    }

    /// Serve `responses` in order, one per accepted connection, each as a
    /// full HTTP response then close.
    async fn serve_sequence(listener: TcpListener, responses: Vec<(u16, &'static str)>) {
        for (status, body) in responses {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut scratch = [0u8; 8192];
            let _ = sock.read(&mut scratch).await;
            let reason = if status == 200 { "OK" } else { "Bad Request" };
            let resp = format!(
                "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();
        }
    }

    const FLAP_BODY: &str = r#"{"error":{"message":"The requested model is not available for integrator \"copilot-4-cli\".","code":"model_not_available_for_integrator","type":"invalid_request_error"}}"#;
    const OK_BODY: &str = r#"{"id":"x","model":"gemini-3.8-flash","choices":[{"index":0,"message":{"role":"assistant","content":"pong"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#;

    /// Two integrator-entitlement flaps, then success — the retry must
    /// recover and return the eventual successful answer, not surface the
    /// earlier flaps as the final error.
    #[tokio::test]
    async fn buffered_chat_retries_integrator_flap_then_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(serve_sequence(
            listener,
            vec![(400, FLAP_BODY), (400, FLAP_BODY), (200, OK_BODY)],
        ));

        let provider = OpenRouterProvider::new_with_base("tok", &format!("http://{addr}"));
        let response = provider.chat(&user_request()).await.unwrap();
        assert_eq!(response.message.content, "pong");
        server.await.unwrap();
    }

    /// A genuine 400 (any code other than the known flap) must never be
    /// retried — retrying a real client-error would just burn three requests
    /// on a request that will never succeed.
    #[tokio::test]
    async fn buffered_chat_does_not_retry_an_unrelated_400() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let other_400 = r#"{"error":{"message":"invalid request","code":"invalid_request_error"}}"#;
        let server = tokio::spawn(serve_sequence(listener, vec![(400, other_400)]));

        let provider = OpenRouterProvider::new_with_base("tok", &format!("http://{addr}"));
        let err = provider.chat(&user_request()).await.unwrap_err();
        assert!(format!("{err:#}").contains("invalid request"));
        server.await.unwrap();
    }
}

#[cfg(test)]
mod stalled_stream_tests {
    use super::OpenRouterProvider;
    use crate::provider::{LlmProvider, StreamChunk};
    use futures::StreamExt;
    use hq_core::types::{ChatMessage, MessageRole};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const HEAD: &str =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    const WORD: &str = "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"},\"finish_reason\":null}]}\n\n";
    const END: &str = "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

    fn request() -> crate::provider::ChatRequest {
        crate::provider::ChatRequest {
            model: "m".to_string(),
            messages: vec![ChatMessage {
                image_parts: Vec::new(),
                role: MessageRole::User,
                content: "hi".to_string(),
                tool_calls: vec![],
                tool_call_id: None,
                reasoning_content: None,
            }],
            tools: vec![],
            temperature: None,
            max_tokens: None,
        }
    }

    /// The base URL names openrouter.ai in its path so the raw SSE reader is the one used.
    fn provider(addr: std::net::SocketAddr) -> OpenRouterProvider {
        OpenRouterProvider::new_with_base("tok", &format!("http://{addr}/openrouter.ai/api/v1"))
            .with_stream_idle(Duration::from_millis(250))
    }

    async fn read_request(sock: &mut tokio::net::TcpStream) {
        let mut scratch = [0u8; 16384];
        let _ = sock.read(&mut scratch).await;
    }

    /// A link that dies after the first words: the reply so far is kept and the stream ends with
    /// a network error instead of waiting for bytes that never come.
    #[tokio::test]
    async fn a_stream_that_goes_silent_after_output_ends_with_a_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            read_request(&mut sock).await;
            sock.write_all(format!("{HEAD}{WORD}").as_bytes())
                .await
                .unwrap();
            sock.flush().await.unwrap();
            // Open, silent, never closed: the half-open link of a faded signal.
            tokio::time::sleep(Duration::from_secs(30)).await;
        });

        let started = std::time::Instant::now();
        let mut stream = provider(addr).chat_stream(&request()).await.unwrap();
        let mut text = String::new();
        let mut failure = None;
        while let Some(item) = stream.next().await {
            match item {
                Ok(StreamChunk::Text(t)) => text.push_str(&t),
                Ok(_) => {}
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        assert_eq!(text, "Hi");
        let failure = failure.expect("a silent stream must end with an error");
        assert!(format!("{failure:#}").contains("stalled"), "{failure:#}");
        assert!(started.elapsed() < Duration::from_secs(5));
        server.abort();
    }

    /// A link that dies before any word: the one retry reaches a working connection and the
    /// reply arrives whole, with no error shown.
    #[tokio::test]
    async fn a_stream_that_never_starts_is_retried_once_on_a_new_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut dead, _) = listener.accept().await.unwrap();
            read_request(&mut dead).await;
            dead.write_all(HEAD.as_bytes()).await.unwrap();
            dead.flush().await.unwrap();
            // Keep it open and silent while the retry is served.
            let (mut live, _) = listener.accept().await.unwrap();
            read_request(&mut live).await;
            live.write_all(format!("{HEAD}{WORD}{END}").as_bytes())
                .await
                .unwrap();
            live.flush().await.unwrap();
            drop(live);
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop(dead);
        });

        let mut stream = provider(addr).chat_stream(&request()).await.unwrap();
        let mut text = String::new();
        while let Some(item) = stream.next().await {
            if let StreamChunk::Text(t) = item.expect("the retry should have recovered") {
                text.push_str(&t);
            }
        }
        assert_eq!(text, "Hi");
        server.abort();
    }
}

#[cfg(test)]
mod tests;
