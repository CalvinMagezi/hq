//! Request building and response parsing.

use anyhow::{Context, Result};
use async_openai::types::{
    ChatCompletionRequestAssistantMessage, ChatCompletionRequestMessage,
    ChatCompletionRequestMessageContentPartImage, ChatCompletionRequestMessageContentPartText,
    ChatCompletionRequestSystemMessage, ChatCompletionRequestToolMessage,
    ChatCompletionRequestUserMessage, ChatCompletionRequestUserMessageContent,
    ChatCompletionRequestUserMessageContentPart, ChatCompletionTool, ChatCompletionToolType,
    CreateChatCompletionRequest, FunctionObject, ImageUrl,
};
use hq_core::types::{ChatMessage, MessageRole, ToolCall};

use crate::provider::ChatRequest;

pub fn build_request(req: &ChatRequest) -> Result<CreateChatCompletionRequest> {
    // Pictures a tool returned ride in a user turn after the tool results, or become a line of
    // words for a model that cannot see them. No such picture: the messages as they are.
    let source = crate::tool_images::lift(
        &req.messages,
        crate::models::model_reads_tool_pictures(&req.model),
    );
    let messages: Vec<ChatCompletionRequestMessage> = source
        .iter()
        .map(|m| match m.role {
            MessageRole::System => {
                ChatCompletionRequestMessage::System(ChatCompletionRequestSystemMessage {
                    content: async_openai::types::ChatCompletionRequestSystemMessageContent::Text(
                        m.content.clone(),
                    ),
                    name: None,
                })
            }
            MessageRole::User => {
                // FR-017: forward attached images only when the routed model
                // is known vision-capable. Otherwise (or when there are no
                // attachments) this is byte-identical to the pre-FR-017
                // Text-only path, so plain-text requests are unaffected.
                // The pictures `lift` moved here were already checked against the model.
                let content = if !m.image_parts.is_empty()
                    && (crate::tool_images::is_lifted(m)
                        || crate::models::model_supports_vision(&req.model))
                {
                    let mut parts = vec![ChatCompletionRequestUserMessageContentPart::Text(
                        ChatCompletionRequestMessageContentPartText {
                            text: m.content.clone(),
                        },
                    )];
                    for img in &m.image_parts {
                        match img.to_data_url() {
                            Ok(url) => {
                                parts.push(ChatCompletionRequestUserMessageContentPart::ImageUrl(
                                    ChatCompletionRequestMessageContentPartImage {
                                        image_url: ImageUrl { url, detail: None },
                                    },
                                ))
                            }
                            Err(e) => tracing::warn!(
                                error = %e,
                                path = %img.path.display(),
                                "openai_compat: failed to read image attachment, skipping"
                            ),
                        }
                    }
                    ChatCompletionRequestUserMessageContent::Array(parts)
                } else {
                    ChatCompletionRequestUserMessageContent::Text(m.content.clone())
                };
                ChatCompletionRequestMessage::User(ChatCompletionRequestUserMessage {
                    content,
                    name: None,
                })
            }
            MessageRole::Assistant => {
                ChatCompletionRequestMessage::Assistant(ChatCompletionRequestAssistantMessage {
                    content: if m.content.is_empty() && !m.tool_calls.is_empty() {
                        None
                    } else {
                        Some(
                            async_openai::types::ChatCompletionRequestAssistantMessageContent::Text(
                                m.content.clone(),
                            ),
                        )
                    },
                    name: None,
                    tool_calls: if m.tool_calls.is_empty() {
                        None
                    } else {
                        Some(
                            m.tool_calls
                                .iter()
                                .map(|tc| async_openai::types::ChatCompletionMessageToolCall {
                                    id: tc.id.clone(),
                                    r#type: ChatCompletionToolType::Function,
                                    function: async_openai::types::FunctionCall {
                                        name: tc.name.clone(),
                                        arguments: tc.arguments.to_string(),
                                    },
                                })
                                .collect(),
                        )
                    },
                    ..Default::default()
                })
            }
            MessageRole::Tool => {
                ChatCompletionRequestMessage::Tool(ChatCompletionRequestToolMessage {
                    content: async_openai::types::ChatCompletionRequestToolMessageContent::Text(
                        m.content.clone(),
                    ),
                    tool_call_id: m.tool_call_id.clone().unwrap_or_default(),
                })
            }
        })
        .collect();

    let tools: Option<Vec<ChatCompletionTool>> = if req.tools.is_empty() {
        None
    } else {
        Some(
            req.tools
                .iter()
                .map(|t| ChatCompletionTool {
                    r#type: ChatCompletionToolType::Function,
                    function: FunctionObject {
                        name: t.name.clone(),
                        description: Some(t.description.clone()),
                        parameters: Some(t.parameters.clone()),
                        strict: None,
                    },
                })
                .collect(),
        )
    };

    Ok(CreateChatCompletionRequest {
        model: req.model.clone(),
        messages,
        tools,
        temperature: req.temperature,
        max_completion_tokens: req.max_tokens,
        stream: Some(false),
        ..Default::default()
    })
}

/// Parse a response from any OpenRouter model, handling non-standard fields
/// like Qwen's `reasoning`, Kimi's `reasoning_details`, null `content`, etc.
pub(crate) fn parse_flexible_response(json: &serde_json::Value) -> Result<ChatMessage> {
    let choice = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .context("no choices in response")?;

    let msg = choice.get("message").context("no message in choice")?;

    // Content: may be a string, null, or missing (reasoning models)
    let content = msg
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();

    // DeepSeek reasoning scratchpad — preserved separately so it can be replayed
    // verbatim in subsequent tool-call turns (omitting it causes a 400 error).
    let reasoning_content: Option<String> = msg
        .get("reasoning_content")
        .and_then(|r| r.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    // If content is empty but reasoning exists, surface it as the display content.
    // Different models use different field names: "reasoning", "reasoning_content"
    let content = if content.is_empty() {
        reasoning_content
            .as_deref()
            .or_else(|| msg.get("reasoning").and_then(|r| r.as_str()))
            .unwrap_or("")
            .to_string()
    } else {
        content
    };

    // Parse tool calls
    let tool_calls: Vec<ToolCall> = msg
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .map(|tcs| {
            tcs.iter()
                .filter_map(|tc| {
                    let id = tc.get("id")?.as_str()?.to_string();
                    let func = tc.get("function")?;
                    let name = func.get("name")?.as_str()?.to_string();
                    let args_str = func.get("arguments")?.as_str().unwrap_or("{}");
                    let arguments = serde_json::from_str(args_str)
                        .unwrap_or(serde_json::Value::String(args_str.to_string()));
                    Some(ToolCall {
                        id,
                        name,
                        arguments,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::Assistant,
        content,
        tool_calls,
        tool_call_id: None,
        reasoning_content,
    })
}

pub fn parse_assistant_message(choice: &async_openai::types::ChatChoice) -> Result<ChatMessage> {
    let msg = &choice.message;

    let tool_calls: Vec<ToolCall> = msg
        .tool_calls
        .as_ref()
        .map(|tcs| {
            tcs.iter()
                .map(|tc| ToolCall {
                    id: tc.id.clone(),
                    name: tc.function.name.clone(),
                    arguments: serde_json::from_str(&tc.function.arguments)
                        .unwrap_or(serde_json::Value::String(tc.function.arguments.clone())),
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::Assistant,
        content: msg.content.clone().unwrap_or_default(),
        tool_calls,
        tool_call_id: None,
        reasoning_content: None,
    })
}
