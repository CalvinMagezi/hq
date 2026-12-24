use super::*;
use crate::provider::ChatRequest;
use crate::provider::{LlmError, LlmProvider, StreamChunk};
use anyhow::Result;
use async_openai::types::{
    ChatCompletionRequestMessage, ChatCompletionRequestUserMessageContent,
    ChatCompletionRequestUserMessageContentPart,
};
use futures::StreamExt;
use hq_core::types::ChatMessage;

/// Label a normalized chunk for order assertions.
fn kind(chunk: &Result<StreamChunk>) -> &'static str {
    match chunk {
        Ok(StreamChunk::Text(_)) => "text",
        Ok(StreamChunk::Reasoning(_)) => "reasoning",
        Ok(StreamChunk::ToolCallDelta { .. }) => "tool",
        Ok(StreamChunk::ModelInfo(_)) => "model",
        Ok(StreamChunk::Usage { .. }) => "usage",
        Ok(StreamChunk::Billing { .. }) => "billing",
        Ok(StreamChunk::CutShort) => "cut",
        Ok(StreamChunk::Done) => "done",
        Err(_) => "error",
    }
}

fn effort_test_request() -> ChatRequest {
    ChatRequest {
        model: "k3-256k".to_string(),
        messages: vec![],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    }
}

#[test]
fn kimi_coding_body_gets_effort_and_temperature() {
    let provider = OpenRouterProvider::new_with_base("k", "https://api.kimi.com/coding/v1")
        .with_thinking_effort(Some("high".to_string()));
    // A caller-supplied temperature the endpoint would reject must be
    // overwritten, not merely defaulted when absent.
    let mut body = serde_json::json!({"model": "k3-256k", "messages": [], "temperature": 0.6});
    provider.mutate_body_for_endpoint(&mut body, &effort_test_request());
    assert_eq!(body["thinking"]["effort"], "high");
    assert_eq!(body["temperature"], 1.0);
}

#[test]
fn kimi_coding_without_effort_omits_thinking_field() {
    let provider = OpenRouterProvider::new_with_base("k", "https://api.kimi.com/coding/v1");
    let mut body = serde_json::json!({"model": "k3-256k", "messages": []});
    provider.mutate_body_for_endpoint(&mut body, &effort_test_request());
    assert!(body.get("thinking").is_none());
}

#[test]
fn moonshot_without_effort_keeps_k25_disable_workaround() {
    let provider = OpenRouterProvider::new_with_base("k", "https://api.moonshot.ai/v1");
    let mut body = serde_json::json!({"model": "kimi-k2.5", "messages": []});
    provider.mutate_body_for_endpoint(&mut body, &effort_test_request());
    assert_eq!(body["thinking"]["type"], "disabled");
}

#[test]
fn non_kimi_endpoints_are_untouched() {
    let provider = OpenRouterProvider::new_with_base("k", "https://openrouter.ai/api/v1")
        .with_thinking_effort(Some("max".to_string()));
    let mut body = serde_json::json!({"model": "gpt-x", "messages": []});
    provider.mutate_body_for_endpoint(&mut body, &effort_test_request());
    assert!(body.get("thinking").is_none());
    assert!(body.get("temperature").is_none());
}

/// Regression: GitHub scopes model entitlement to these headers, not just
/// attribution — omitting them on Copilot requests silently narrows the
/// account to a model set that excludes Gemini
/// (`model_not_available_for_integrator`, live-verified against a real
/// 400 response that named this exact header as the fix).
#[test]
fn attaches_copilot_headers_only_for_a_copilot_endpoint() {
    let copilot = OpenRouterProvider::new_with_base("tok", "https://api.githubcopilot.com");
    let req = copilot
        .attach_copilot_headers(
            copilot
                .http
                .post("https://api.githubcopilot.com/chat/completions"),
            true,
        )
        .build()
        .unwrap();
    let headers = req.headers();
    assert_eq!(
        headers.get("Copilot-Integration-Id").unwrap(),
        crate::copilot::COPILOT_INTEGRATION_ID
    );
    assert_eq!(
        headers.get("Editor-Version").unwrap(),
        crate::copilot::EDITOR_VERSION
    );
    assert_eq!(
        headers.get("Openai-Intent").unwrap(),
        crate::copilot::OPENAI_INTENT
    );
    assert_eq!(headers.get("x-initiator").unwrap(), "agent");
    assert_eq!(headers.get("Copilot-Vision-Request").unwrap(), "true");

    let other = OpenRouterProvider::new_with_base("tok", "https://api.deepseek.com/v1");
    let req = other
        .attach_copilot_headers(
            other
                .http
                .post("https://api.deepseek.com/v1/chat/completions"),
            true,
        )
        .build()
        .unwrap();
    assert!(req.headers().get("Copilot-Integration-Id").is_none());
    assert!(req.headers().get("Copilot-Vision-Request").is_none());
}

// ─── Photos on the owner's message ──────────────────────────

fn user_message_with_image(path: &std::path::Path) -> ChatMessage {
    ChatMessage {
        role: MessageRole::User,
        content: "what is this?".to_string(),
        tool_calls: vec![],
        tool_call_id: None,
        reasoning_content: None,
        image_parts: vec![hq_core::types::ImageAttachment {
            path: path.to_path_buf(),
            mime_type: "image/png".to_string(),
        }],
    }
}

#[test]
fn models_that_see_get_the_photo_with_the_message() {
    for model in ["deepseek-flash", "gemini-3-pro", "gpt-5.4"] {
        a_photo_reaches(model);
    }
}

fn a_photo_reaches(model: &str) {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"not a real png, just bytes").unwrap();

    let req = ChatRequest {
        model: model.to_string(),
        messages: vec![user_message_with_image(tmp.path())],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };
    let built = build_request(&req).unwrap();
    let ChatCompletionRequestMessage::User(user_msg) = &built.messages[0] else {
        panic!("expected a User message");
    };
    match &user_msg.content {
        ChatCompletionRequestUserMessageContent::Array(parts) => {
            assert_eq!(parts.len(), 2, "expected one text part and one image part");
            assert!(matches!(
                parts[0],
                ChatCompletionRequestUserMessageContentPart::Text(_)
            ));
            assert!(matches!(
                parts[1],
                ChatCompletionRequestUserMessageContentPart::ImageUrl(_)
            ));
        }
        ChatCompletionRequestUserMessageContent::Text(_) => {
            panic!("expected Array content for a vision model with image_parts set")
        }
    }
}

#[test]
fn a_model_that_cannot_see_gets_words_and_no_photo() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), b"bytes").unwrap();

    let req = ChatRequest {
        model: "some-text-only-model".to_string(),
        messages: vec![user_message_with_image(tmp.path())],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };
    let built = build_request(&req).unwrap();
    let ChatCompletionRequestMessage::User(user_msg) = &built.messages[0] else {
        panic!("expected a User message");
    };
    let ChatCompletionRequestUserMessageContent::Text(text) = &user_msg.content else {
        panic!("a model that cannot see must get words only, or the provider may reject the turn");
    };
    assert!(text.starts_with("what is this?"));
    assert!(text.ends_with(crate::tool_images::PHOTO_NOT_SHOWN_NOTE));
}

/// Regression guard: a message with no image attachments must still
/// serialize to the exact pre-FR-017 Text variant, for every model.
#[test]
fn text_only_message_is_unaffected_by_the_image_parts_field() {
    let req = ChatRequest {
        model: "deepseek-flash".to_string(),
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: "hello".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
            image_parts: vec![],
        }],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };
    let built = build_request(&req).unwrap();
    let ChatCompletionRequestMessage::User(user_msg) = &built.messages[0] else {
        panic!("expected a User message");
    };
    assert!(matches!(
        user_msg.content,
        ChatCompletionRequestUserMessageContent::Text(ref t) if t == "hello"
    ));
}

/// Diagnostic, not a regression test: exercises the REAL provider path
/// (build_request + serde_json::to_value + reqwest POST) against
/// DeepSeek's live API with a real image, timing it, to isolate whether
/// a live-reported "vision doesn't work" hang is in our request
/// construction or somewhere else in the stack.
/// Run: DEEPSEEK_API_KEY=sk-... VISION_TEST_IMAGE=/path/to.jpg cargo test
///   -p hq-llm -- --ignored --nocapture live_vision_request_against_real_deepseek
#[tokio::test]
#[ignore = "requires DEEPSEEK_API_KEY and VISION_TEST_IMAGE, hits the real network"]
async fn live_vision_request_against_real_deepseek() {
    let key = std::env::var("DEEPSEEK_API_KEY").expect("set DEEPSEEK_API_KEY");
    let image_path = std::env::var("VISION_TEST_IMAGE").expect("set VISION_TEST_IMAGE");

    let provider = OpenRouterProvider::new_with_base(&key, "https://api.deepseek.com/v1");
    let req = ChatRequest {
        model: "deepseek-flash".to_string(),
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: "Describe this image in one sentence.".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
            image_parts: vec![hq_core::types::ImageAttachment {
                path: std::path::PathBuf::from(&image_path),
                mime_type: "image/jpeg".to_string(),
            }],
        }],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };

    // Print exactly what build_request produces, same as the real chat() path.
    let oai_request = build_request(&req).unwrap();
    let body = serde_json::to_value(&oai_request).unwrap();
    let body_str = serde_json::to_string(&body).unwrap();
    eprintln!("request body length: {}", body_str.len());
    eprintln!(
        "request body head: {}",
        &body_str[..body_str.len().min(500)]
    );

    let start = std::time::Instant::now();
    let result = provider.chat(&req).await;
    eprintln!("elapsed: {:?}", start.elapsed());
    match result {
        Ok(resp) => eprintln!("SUCCESS: {}", resp.message.content),
        Err(e) => eprintln!("ERROR: {e:#}"),
    }
}

// ─── Provider-billed cost on streams ────────────────────────────────

const BILLED_USD: f64 = 0.00123;
const REASONING_TOKENS: u32 = 7;

fn sse(payloads: &[serde_json::Value]) -> String {
    let mut body: String = payloads.iter().map(|p| format!("data: {p}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn billed_stream_body() -> String {
    let chunk = |choices: serde_json::Value, extra: serde_json::Value| {
        let mut v = serde_json::json!({
            "id": "x", "created": 0, "model": "anthropic/claude-haiku-5.5",
            "object": "chat.completion.chunk", "choices": choices,
        });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        v
    };
    sse(&[
        chunk(
            serde_json::json!([{"index": 0, "delta": {"content": "hi"}, "finish_reason": null}]),
            serde_json::json!({}),
        ),
        chunk(
            serde_json::json!([{"index": 0, "delta": {}, "finish_reason": "stop"}]),
            serde_json::json!({}),
        ),
        chunk(
            serde_json::json!([]),
            serde_json::json!({"usage": {
                "prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120,
                "cost": BILLED_USD,
                "completion_tokens_details": {"reasoning_tokens": REASONING_TOKENS}
            }}),
        ),
    ])
}

/// OpenRouter reports what it charged in the final chunk's `usage.cost`; the typed client drops
/// it, so the raw stream hands it over as a `Billing` chunk right after `Usage`.
#[tokio::test]
async fn an_openrouter_stream_surfaces_the_billed_cost_and_reasoning_tokens() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/proxy/openrouter.ai/api/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(billed_stream_body()),
        )
        .mount(&server)
        .await;
    let base = format!("{}/proxy/openrouter.ai/api/v1", server.uri());
    let provider = OpenRouterProvider::new_with_base("k", &base);
    let request = ChatRequest {
        model: "anthropic/claude-haiku-5.5".into(),
        messages: vec![ChatMessage {
            image_parts: Vec::new(),
            role: hq_core::types::MessageRole::User,
            content: "hi".into(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
        }],
        ..Default::default()
    };

    let chunks: Vec<Result<StreamChunk>> = provider
        .chat_stream(&request)
        .await
        .unwrap()
        .collect()
        .await;
    let kinds: Vec<&str> = chunks.iter().map(kind).collect();
    assert_eq!(kinds, vec!["text", "model", "usage", "billing", "done"]);
    let billing = chunks.iter().find_map(|c| match c {
        Ok(StreamChunk::Billing {
            cost_usd,
            reasoning_tokens,
        }) => Some((*cost_usd, *reasoning_tokens)),
        _ => None,
    });
    assert_eq!(billing, Some((Some(BILLED_USD), REASONING_TOKENS)));
}

#[tokio::test]
async fn a_buffered_response_carries_the_billed_cost_and_reasoning_tokens() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/proxy/openrouter.ai/api/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "x", "model": "anthropic/claude-haiku-5.5",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "pong"}}],
            "usage": {
                "prompt_tokens": 100, "completion_tokens": 20, "cost": BILLED_USD,
                "completion_tokens_details": {"reasoning_tokens": REASONING_TOKENS}
            }
        })))
        .mount(&server)
        .await;
    let provider = OpenRouterProvider::new_with_base(
        "k",
        &format!("{}/proxy/openrouter.ai/api/v1", server.uri()),
    );
    let request = ChatRequest {
        model: "anthropic/claude-haiku-5.5".into(),
        ..Default::default()
    };

    let resp = provider.chat(&request).await.unwrap();

    assert_eq!(resp.provider_cost_usd, Some(BILLED_USD));
    assert_eq!(resp.reasoning_tokens, REASONING_TOKENS);
}

/// A transient failure to open the stream is retried once, as the typed client's first-item error
/// used to be.
#[tokio::test]
async fn an_openrouter_stream_that_fails_to_open_is_retried_once() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let route = "/proxy/openrouter.ai/api/v1/chat/completions";
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(billed_stream_body()),
        )
        .mount(&server)
        .await;
    let base = format!("{}/proxy/openrouter.ai/api/v1", server.uri());
    let provider = OpenRouterProvider::new_with_base("k", &base);
    let request = ChatRequest {
        model: "anthropic/claude-haiku-5.5".into(),
        ..Default::default()
    };

    let chunks: Vec<Result<StreamChunk>> = provider
        .chat_stream(&request)
        .await
        .unwrap()
        .collect()
        .await;

    assert!(chunks.iter().any(|c| matches!(c, Ok(StreamChunk::Done))));
}

/// Another provider's `usage.cost` may not be dollars, so only OpenRouter's is trusted.
#[tokio::test]
async fn a_non_openrouter_cost_field_is_ignored() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "x", "model": "m",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "pong"}}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "cost": 99}
        })))
        .mount(&server)
        .await;
    let provider = OpenRouterProvider::new_with_base("k", &server.uri());
    let request = ChatRequest {
        model: "m".into(),
        ..Default::default()
    };

    assert_eq!(
        provider.chat(&request).await.unwrap().provider_cost_usd,
        None
    );
}

/// The quota a provider reports on an ordinary response is remembered, with no extra request.
#[tokio::test]
async fn a_completion_remembers_the_quota_headers_it_came_with() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ratelimit-remaining-requests", "41")
                .insert_header("x-ratelimit-limit-requests", "50")
                .insert_header("x-ratelimit-remaining-tokens", "9000")
                .set_body_json(serde_json::json!({
                    "id": "x", "model": "m",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "pong"}}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1}
                })),
        )
        .mount(&server)
        .await;
    let provider = OpenRouterProvider::new_with_base("k", &server.uri());
    let request = ChatRequest {
        model: "m".into(),
        ..Default::default()
    };

    provider.chat(&request).await.unwrap();

    let seen = crate::ratelimit::latest_for(&server.uri()).expect("a reading");
    assert_eq!(
        (
            seen.requests_remaining,
            seen.requests_limit,
            seen.tokens_remaining
        ),
        (Some(41), Some(50), Some(9000))
    );
}

/// A failed stream's body is quoted in the error, cut on a character boundary. Providers answer in
/// the user's language, and a byte cut inside a multi-byte character used to panic here.
#[tokio::test]
async fn a_non_ascii_error_body_from_a_failed_stream_is_cut_without_panicking() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let route = "/proxy/openrouter.ai/api/v1/chat/completions";
    // One ASCII byte, then 3-byte characters: byte 300 falls inside one of them.
    let body = format!("x{}", "错".repeat(200));
    assert!(!body.is_char_boundary(300));
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(400).set_body_string(body))
        .mount(&server)
        .await;
    let base = format!("{}/proxy/openrouter.ai/api/v1", server.uri());
    let provider = OpenRouterProvider::new_with_base("k", &base);
    let request = ChatRequest {
        model: "anthropic/claude-haiku-5.5".into(),
        ..Default::default()
    };

    let err = match provider.chat_stream(&request).await {
        Ok(_) => panic!("a 400 must fail the stream"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("x错"), "{err}");
    assert!(err.len() < 400, "the body is cut: {err}");
}

fn tool_turn_with_picture(dir: &std::path::Path) -> Vec<ChatMessage> {
    let path = dir.join("slide.png");
    std::fs::write(&path, [0x89, b'P', b'N', b'G']).unwrap();
    let mk = |role, content: &str| ChatMessage {
        image_parts: Vec::new(),
        role,
        content: content.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    };
    let mut call = mk(hq_core::types::MessageRole::Assistant, "");
    call.tool_calls.push(hq_core::types::ToolCall {
        id: "t1".into(),
        name: "look_at_image".into(),
        arguments: serde_json::json!({}),
    });
    let mut result = mk(hq_core::types::MessageRole::Tool, "slide 1");
    result.tool_call_id = Some("t1".into());
    result.image_parts = vec![hq_core::types::ImageAttachment::from_path(&path).unwrap()];
    vec![
        mk(hq_core::types::MessageRole::User, "check it"),
        call,
        result,
    ]
}

fn wire_json(model: &str, messages: Vec<ChatMessage>) -> serde_json::Value {
    let req = ChatRequest {
        model: model.into(),
        messages,
        ..Default::default()
    };
    serde_json::to_value(wire::build_request(&req).unwrap()).unwrap()
}

#[test]
fn a_tool_picture_rides_in_a_user_turn_after_the_tool_result_for_a_model_that_sees() {
    let dir = tempfile::tempdir().unwrap();
    let body = wire_json(
        "anthropic/claude-sonnet-4-6",
        tool_turn_with_picture(dir.path()),
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[2]["role"], "tool");
    assert_eq!(messages[2]["content"], "slide 1");
    assert_eq!(messages[3]["role"], "user");
    assert_eq!(messages[3]["content"][1]["type"], "image_url");
    assert!(
        messages[3]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}

#[test]
fn a_model_that_cannot_see_gets_a_line_of_words_on_the_tool_result_instead() {
    let dir = tempfile::tempdir().unwrap();
    let body = wire_json("some-text-only-model", tool_turn_with_picture(dir.path()));
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert!(
        messages[2]["content"]
            .as_str()
            .unwrap()
            .contains("cannot see pictures")
    );
}

#[test]
fn opencode_host_predicate_requires_exact_opencode_ai_host() {
    assert!(super::is_opencode_go_host(
        "https://opencode.ai/inference/go/openai/v1"
    ));
    assert!(!super::is_opencode_go_host(
        "https://api.opencode.ai/inference/go/openai/v1"
    ));
    assert!(!super::is_opencode_go_host(
        "https://opencode.ai.example.com/v1"
    ));
    assert!(!super::is_opencode_go_host("https://openrouter.ai/api/v1"));
}

#[test]
fn opencode_session_id_is_stable_across_turns_of_one_conversation() {
    let mk = |role, content: &str| ChatMessage {
        role,
        content: content.to_string(),
        tool_calls: vec![],
        tool_call_id: None,
        reasoning_content: None,
        image_parts: vec![],
    };
    let turn1 = ChatRequest {
        model: "deepseek-v4.1-flash".to_string(),
        messages: vec![
            mk(hq_core::types::MessageRole::System, "system prompt v1"),
            mk(hq_core::types::MessageRole::User, "hello world"),
        ],
        ..Default::default()
    };
    let turn2 = ChatRequest {
        model: "deepseek-v4.1-flash".to_string(),
        messages: vec![
            mk(hq_core::types::MessageRole::System, "system prompt v2"),
            mk(hq_core::types::MessageRole::User, "hello world"),
            mk(hq_core::types::MessageRole::Assistant, "hi there"),
            mk(hq_core::types::MessageRole::User, "follow-up question"),
        ],
        ..Default::default()
    };
    let other_conv = ChatRequest {
        model: "deepseek-v4.1-flash".to_string(),
        messages: vec![mk(hq_core::types::MessageRole::User, "different topic")],
        ..Default::default()
    };
    assert_eq!(
        super::opencode_session_id(&turn1),
        super::opencode_session_id(&turn2)
    );
    assert_ne!(
        super::opencode_session_id(&turn1),
        super::opencode_session_id(&other_conv)
    );
}

#[tokio::test]
async fn opencode_chat_and_stream_send_headers_and_preserve_reasoning_and_errors() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let req = ChatRequest {
        model: "deepseek-v4.1-flash".to_string(),
        messages: vec![ChatMessage {
            role: hq_core::types::MessageRole::User,
            content: "ping".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
            image_parts: vec![],
        }],
        ..Default::default()
    };
    let expected_session = super::opencode_session_id(&req);

    // 1. Buffered chat: verifies x-opencode-session, User-Agent, reasoning_content.
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("x-opencode-session", expected_session.as_str()))
        .and(header("user-agent", super::OPENCODE_USER_AGENT))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "chatcmpl-1",
            "model": "deepseek-v4.1-flash",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "pong",
                    "reasoning_content": "thinking..."
                },
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 5, "completion_tokens": 2}
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let provider = super::OpenRouterProvider::new_with_base("test-key", &server.uri())
        .with_opencode_headers_for_test();
    let resp = provider.chat(&req).await.expect("buffered chat succeeds");
    assert_eq!(resp.message.content, "pong");
    assert_eq!(
        resp.message.reasoning_content.as_deref(),
        Some("thinking...")
    );

    // 2. Streaming chat: verifies x-opencode-session, User-Agent, and reasoning_content SSE delta.
    let sse = concat!(
        "data: {\"id\":\"c1\",\"model\":\"deepseek-v4.1-flash\",\"created\":1,\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"step 1\"}}]}\n\n",
        "data: {\"id\":\"c1\",\"model\":\"deepseek-v4.1-flash\",\"created\":1,\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("x-opencode-session", expected_session.as_str()))
        .and(header("user-agent", super::OPENCODE_USER_AGENT))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let chunks: Vec<_> = provider
        .chat_stream(&req)
        .await
        .expect("stream starts")
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("stream succeeds");
    assert!(
        chunks
            .iter()
            .any(|c| matches!(c, StreamChunk::Reasoning(r) if r == "step 1"))
    );
    assert!(
        chunks
            .iter()
            .any(|c| matches!(c, StreamChunk::Text(t) if t == "ok"))
    );

    // 3. 403 error body is preserved (e.g. EntitlementError or region setting message).
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "error": {"message": "Enable Global under Settings > Privacy > Regions"}
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let err = provider.chat(&req).await.expect_err("403 must fail");
    assert!(
        err.to_string().contains("Settings > Privacy > Regions"),
        "expected provider error message to be preserved, got: {err}"
    );
}

// ─── A Copilot endpoint ─────────────────────────────────────────────

/// A stand-in for GitHub (the token exchange) and Copilot (the model). The base names
/// `githubcopilot.com` in its path, which is what marks an endpoint as Copilot's.
async fn copilot_stand_in(server: &wiremock::MockServer, key: &str) -> OpenRouterProvider {
    let base = format!("{}/githubcopilot.com", server.uri());
    let mut provider = OpenRouterProvider::new_with_base(key, &base);
    provider.github = Some(crate::copilot_signin::Endpoints::custom(
        &server.uri(),
        &server.uri(),
    ));
    provider
}

/// Answers the token exchange with `token-1`, `token-2` and so on.
async fn mount_exchange(server: &wiremock::MockServer) {
    use wiremock::matchers::{method, path};
    let count = std::sync::atomic::AtomicUsize::new(0);
    wiremock::Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(move |_: &wiremock::Request| {
            let n = 1 + count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            wiremock::ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"token": format!("token-{n}"), "refresh_in": 1500}),
            )
        })
        .mount(server)
        .await;
}

/// The session token can run out while the phone sleeps. The first message after that must not
/// fail: a 401 gets a new token and goes out again, on every wire and streamed or not.
#[tokio::test]
async fn a_copilot_token_that_ran_out_is_renewed_and_the_message_goes_through() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let sse = |body: String| {
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(body)
    };
    let chat = sse(billed_stream_body());
    let responses = sse(include_str!("../../tests/fixtures/responses_text_turn.sse").to_string());
    for (responses_api, route, answer) in [
        (false, "/githubcopilot.com/chat/completions", chat),
        (true, "/githubcopilot.com/responses", responses),
    ] {
        let server = MockServer::start().await;
        mount_exchange(&server).await;
        Mock::given(method("POST"))
            .and(path(route))
            .and(header("authorization", "Bearer token-1"))
            .respond_with(ResponseTemplate::new(401).set_body_string("token expired"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path(route))
            .and(header("authorization", "Bearer token-2"))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
        let provider = copilot_stand_in(&server, route)
            .await
            .with_responses_api(responses_api);

        let chunks: Vec<_> = provider
            .chat_stream(&ChatRequest::default())
            .await
            .unwrap()
            .collect()
            .await;
        assert!(matches!(chunks.last(), Some(Ok(StreamChunk::Done))));
    }
}

/// A key Copilot will never take is asked about twice, then reported as what it is.
#[tokio::test]
async fn a_copilot_key_that_is_really_refused_is_an_auth_error() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    mount_exchange(&server).await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("no seat"))
        .expect(2)
        .mount(&server)
        .await;
    let provider = copilot_stand_in(&server, "refused-key").await;
    let error = provider.chat(&ChatRequest::default()).await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<LlmError>(),
        Some(LlmError::Auth { status: 401, .. })
    ));
}

/// The chat outgrew the model. The session makes room when it is told so; before, a streamed call
/// reported a server fault and the owner got an error instead.
#[tokio::test]
async fn a_chat_longer_than_copilot_takes_is_reported_as_too_long_once() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    mount_exchange(&server).await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(serde_json::json!({"error": {
                "message": "prompt token count of 215034 exceeds the limit of 200000",
                "code": "model_max_prompt_tokens_exceeded"
            }})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let provider = copilot_stand_in(&server, "long-chat-key").await;
    let error = match provider.chat_stream(&ChatRequest::default()).await {
        Ok(_) => panic!("a refused prompt must fail"),
        Err(e) => e,
    };
    assert!(matches!(
        error.downcast_ref::<LlmError>(),
        Some(LlmError::ContextOverflow { .. })
    ));
}
