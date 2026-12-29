//! A thinking model on the Responses API keeps its reasoning from one tool step to the next.

use super::OpenRouterProvider;
use crate::provider::{ChatRequest, LlmProvider, StreamChunk};
use futures::StreamExt;
use hq_core::types::{ChatMessage, MessageRole, ToolCall, ToolDefinition};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// A reply that thinks, then calls `get_weather`.
fn tool_reply(call_id: &str) -> ResponseTemplate {
    let call = json!({"type": "function_call", "call_id": call_id, "name": "get_weather",
        "arguments": "{\"city\":\"London\"}"});
    let events = [
        json!({"type": "response.output_item.done", "output_index": 0, "item":
            {"type": "reasoning", "id": "rs_x", "summary": [], "encrypted_content": "sealed-1"}}),
        json!({"type": "response.output_item.added", "output_index": 1, "item": call}),
        json!({"type": "response.output_item.done", "output_index": 1, "item": call}),
        json!({"type": "response.completed", "response": {"model": "gpt-6-luna",
            "status": "completed", "usage": {"input_tokens": 10, "output_tokens": 9,
            "output_tokens_details": {"reasoning_tokens": 7}}}}),
    ];
    let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

fn message(role: MessageRole, content: &str) -> ChatMessage {
    ChatMessage {
        role,
        content: content.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
        image_parts: Vec::new(),
    }
}

fn first_step() -> ChatRequest {
    ChatRequest {
        model: "gpt-6-luna".into(),
        messages: vec![message(MessageRole::User, "weather?")],
        tools: vec![ToolDefinition {
            name: "get_weather".into(),
            description: "Get weather".into(),
            parameters: json!({"type": "object"}),
        }],
        ..Default::default()
    }
}

fn second_step(call_id: &str) -> ChatRequest {
    let mut request = first_step();
    let mut asked = message(MessageRole::Assistant, "");
    asked.tool_calls.push(ToolCall {
        id: call_id.into(),
        name: "get_weather".into(),
        arguments: json!({"city": "London"}),
    });
    let mut result = message(MessageRole::Tool, "24C");
    result.tool_call_id = Some(call_id.into());
    request.messages.extend([
        asked,
        result,
        message(
            MessageRole::User,
            "[meter] step 1 | context 1k tokens | 0.1 min",
        ),
    ]);
    request
}

async fn run(provider: &OpenRouterProvider, request: &ChatRequest) -> Vec<StreamChunk> {
    provider
        .chat_stream(request)
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await
}

async fn stand_in(key: &str) -> (MockServer, OpenRouterProvider) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/copilot_internal/v2/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"token": "session", "refresh_in": 1500})),
        )
        .mount(&server)
        .await;
    let base = format!("{}/githubcopilot.com", server.uri());
    let mut provider = OpenRouterProvider::new_with_base(key, &base).with_responses_api(true);
    provider.github = Some(crate::copilot_signin::Endpoints::custom(
        &server.uri(),
        &server.uri(),
    ));
    (server, provider)
}

async fn sent(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r: &&Request| r.url.path().ends_with("/responses"))
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn the_next_step_carries_the_reasoning_behind_the_call() {
    let (server, provider) = stand_in("replay-key").await;
    Mock::given(method("POST"))
        .respond_with(tool_reply("call_replay"))
        .mount(&server)
        .await;

    let first = run(&provider, &first_step()).await;
    assert!(first.iter().any(|c| matches!(
        c,
        StreamChunk::Billing {
            reasoning_tokens: 7,
            ..
        }
    )));
    run(&provider, &second_step("call_replay")).await;

    let bodies = sent(&server).await;
    assert_eq!(bodies[0]["reasoning"], json!({"effort": "high"}));
    assert_eq!(bodies[0]["include"], json!(["reasoning.encrypted_content"]));
    let input = bodies[1]["input"].as_array().unwrap();
    assert_eq!(
        input[1],
        json!({"type": "reasoning", "summary": [], "encrypted_content": "sealed-1"})
    );
    assert_eq!(input[2]["type"], "function_call");
    assert_eq!(input[4]["role"], "developer", "the meter is not the owner");
}

#[tokio::test]
async fn the_level_set_on_the_backend_wins_and_a_side_call_keeps_the_services() {
    let (server, provider) = stand_in("effort-key").await;
    Mock::given(method("POST"))
        .respond_with(tool_reply("call_effort"))
        .mount(&server)
        .await;
    let mut side = first_step();
    side.tools.clear();

    run(&provider, &side).await;
    run(
        &provider.clone().with_thinking_effort(Some("max".into())),
        &first_step(),
    )
    .await;

    let bodies = sent(&server).await;
    assert!(bodies[0].get("reasoning").is_none());
    assert_eq!(bodies[1]["reasoning"], json!({"effort": "max"}));
}

/// A service that will not take the fields must not end the chat.
#[tokio::test]
async fn a_refusal_of_the_reasoning_fields_is_sent_again_without_them() {
    let (server, provider) = stand_in("refusing-key").await;
    Mock::given(method("POST"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            if body.get("include").is_some() || body.get("reasoning").is_some() {
                return ResponseTemplate::new(400).set_body_string("unknown parameter");
            }
            tool_reply("call_refused")
        })
        .mount(&server)
        .await;

    run(&provider, &first_step()).await;
    run(&provider, &second_step("call_refused")).await;

    let bodies = sent(&server).await;
    // Refused once, sent plain, and not tried again for this backend's next step.
    assert_eq!(bodies.len(), 3);
    assert!(bodies[1].get("include").is_none() && bodies[1].get("reasoning").is_none());
    assert!(bodies[2].get("include").is_none());
    assert_eq!(bodies[2]["reasoning"], Value::Null);
    let input = bodies[2]["input"].as_array().unwrap();
    assert!(
        input
            .iter()
            .all(|i| i["type"] != "reasoning" && i["role"] != "developer")
    );
}
