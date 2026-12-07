use anyhow::{Context, Result};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio_stream::Stream;

use crate::openai_compat::{build_request, parse_assistant_message};
use crate::prompted_tools;
use crate::provider::{ChatRequest, ChatResponse, LlmError, LlmProvider, StreamChunk};

const OLLAMA_NATIVE: &str = "http://localhost:11434";

/// Prefix of the models HQ makes so Ollama runs a model with the context HQ needs.
const ALIAS_PREFIX: &str = "hq-ctx";
/// Room kept for the answer when checking that a prompt fits.
const REPLY_RESERVE_TOKENS: usize = 512;

/// Ollama provider (OpenAI-compatible `/v1` route).
///
/// Ollama's `/v1` route has no way to set the context size: a `num_ctx` in the request body is
/// dropped without an error, and a model that loaded with Ollama's default (as little as 4096
/// tokens) silently cuts the start of a prompt that does not fit. HQ's prompts carry 30+ tool
/// schemas, 8 to 12 thousand tokens before the first word is said. So the provider makes, once per
/// process and model, a private copy of the model with `PARAMETER num_ctx` set (`hq-ctx<N>-<model>`,
/// through `/api/create`, which shares the weights and never touches the owner's own tag), sends
/// chats to that copy, and refuses a prompt that would not fit as a context overflow, which the
/// session answers by folding older messages. If the copy cannot be made, requests go to the model
/// as before and a warning says what is then not guaranteed.
pub struct OllamaProvider {
    /// Ollama's native address (`/api/create`, `/api/ps`, `/api/generate`).
    native: String,
    /// The `/v1` address, derived from the native one.
    v1: String,
    /// The copy each (model, context) is served from, once it exists.
    aliases: Mutex<HashMap<(String, u32), String>>,
    /// Copies whose loaded context has been checked against `/api/ps`.
    verified: Mutex<HashSet<String>>,
    warned_no_alias: AtomicBool,
}

impl Default for OllamaProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// The name of the context copy of `model`: `qwen3:8b` at 32768 is `hq-ctx32768-qwen3:8b`.
/// A path in the name (`hf.co/user/model`) becomes `_`, since a copy has no namespace.
pub(crate) fn alias_name(model: &str, num_ctx: u32) -> String {
    let lower = model.trim().to_lowercase();
    let (name, tag) = match lower.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n.to_string(), t.to_string()),
        _ => (lower.clone(), "latest".to_string()),
    };
    format!("{ALIAS_PREFIX}{num_ctx}-{}:{tag}", name.replace('/', "_"))
}

/// What is wrong with the context Ollama loaded a model with, if anything.
pub(crate) fn context_shortfall(loaded: Option<u64>, wanted: u32) -> Option<String> {
    match loaded {
        Some(n) if n < u64::from(wanted) => Some(format!(
            "Ollama loaded this model with {n} tokens of context, not the {wanted} HQ asked for. A prompt longer than {n} is cut at the start without an error. Check the model's own settings and OLLAMA_CONTEXT_LENGTH."
        )),
        _ => None,
    }
}

impl OllamaProvider {
    pub fn new() -> Self {
        Self::at(OLLAMA_NATIVE)
    }

    /// A provider talking to an Ollama at `native` (a base URL with no trailing slash).
    pub(crate) fn at(native: &str) -> Self {
        let native = native.trim_end_matches('/').to_string();
        Self {
            v1: format!("{native}/v1"),
            native,
            aliases: Mutex::new(HashMap::new()),
            verified: Mutex::new(HashSet::new()),
            warned_no_alias: AtomicBool::new(false),
        }
    }

    /// Look up the registered context window for this Ollama model and use it
    /// as `num_ctx`.  Falls back to 32 768 (safe for 14B models on 24 GB RAM).
    fn num_ctx(model: &str) -> u32 {
        let registered = crate::models::context_window(&format!("ollama/{model}"));
        // context_window() returns 128_000 for unknown models — cap at 32 768
        // here so we don't accidentally pre-allocate a 128 K KV-cache when the
        // model id hasn't been added to the registry.
        if registered == 128_000 {
            32_768
        } else {
            registered
        }
    }

    /// The model name to send: the context copy of `model` when it can be made, else `model`.
    async fn serving_model(&self, model: &str, num_ctx: u32) -> String {
        if model.starts_with(ALIAS_PREFIX) {
            return model.to_string();
        }
        let key = (model.to_string(), num_ctx);
        if let Some(name) = self
            .aliases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return name.clone();
        }
        let name = alias_name(model, num_ctx);
        match self.create_alias(model, &name, num_ctx).await {
            Ok(()) => {
                self.aliases
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key, name.clone());
                name
            }
            Err(e) => {
                if !self.warned_no_alias.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        model,
                        "ollama: could not make a {num_ctx}-token copy of the model ({e:#}); \
                         using it as is, so its own context applies and a long prompt may be cut"
                    );
                }
                model.to_string()
            }
        }
    }

    async fn create_alias(&self, model: &str, alias: &str, num_ctx: u32) -> Result<()> {
        let resp = crate::http::SHARED_HTTP_CLIENT
            .post(format!("{}/api/create", self.native))
            .json(&serde_json::json!({
                "model": alias,
                "from": model,
                "parameters": { "num_ctx": num_ctx },
                "stream": false,
            }))
            .send()
            .await
            .context("Ollama /api/create")?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            anyhow::bail!("/api/create answered {code}: {}", text.trim());
        }
        Ok(())
    }

    /// Build the JSON body for a chat completion request.
    fn build_body(req: &ChatRequest, stream: bool) -> Result<serde_json::Value> {
        let oai_req = build_request(req)?;
        let mut body = serde_json::to_value(&oai_req).context("serialize OAI request")?;
        body["stream"] = serde_json::json!(stream);
        body["options"] = serde_json::json!({
            // Disable extended thinking for qwen3.x models.
            // Without this the model wraps its plan in <think>...</think>, then
            // generates text after </think> instead of JSON tool calls.
            // Ollama strips <think> but not </think>, leaking it into content.
            "think": false,
        });
        // How long the model stays loaded is not said here: this route ignores `keep_alive`.
        // `chat` asks the native API once the answer is in (see `crate::hold`).
        Ok(body)
    }
}

/// The context length Ollama reports for a loaded model, from `/api/ps`.
async fn loaded_context(native: &str, model: &str) -> Option<u64> {
    let ps: serde_json::Value = crate::http::SHARED_HTTP_CLIENT
        .get(format!("{native}/api/ps"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    ps["models"]
        .as_array()?
        .iter()
        .find(|m| m["name"] == model || m["model"] == model)?["context_length"]
        .as_u64()
}

/// A prompt that cannot fit is refused here, because Ollama would cut it without saying so.
fn fits(body: &serde_json::Value, num_ctx: u32) -> Result<(), LlmError> {
    let used = hq_core::tokens::count_tokens_fast(&body["messages"].to_string())
        + hq_core::tokens::count_tokens_fast(&body["tools"].to_string());
    let room = (num_ctx as usize).saturating_sub(REPLY_RESERVE_TOKENS);
    if used > room {
        return Err(LlmError::ContextOverflow {
            message: format!(
                "the prompt is about {used} tokens and the local model's window is {num_ctx}; Ollama would cut the start of it without saying so"
            ),
        });
    }
    Ok(())
}

#[async_trait]
impl LlmProvider for OllamaProvider {
    fn name(&self) -> &str {
        "ollama"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        // Strip provider prefix ("ollama/") — the router does this via resolve_actual_model,
        // but direct OllamaProvider calls (fallback path) pass the full prefixed name.
        let stripped;
        let request = if let Some(bare) = request.model.strip_prefix("ollama/") {
            stripped = {
                let mut r = request.clone();
                r.model = bare.to_string();
                r
            };
            &stripped
        } else {
            request
        };

        // Models lacking native function-calling (Gemma family) go through
        // the prompted-tools shim: tools move from the `tools` field into
        // the system prompt as XML, and we parse `<tool_call>` tags out of
        // the free-text response back into native tool_calls.
        let use_shim = prompted_tools::needs_prompted_tools(&request.model);
        if use_shim {
            tracing::debug!(
                model = %request.model,
                tools_advertised = request.tools.len(),
                "prompted_tools shim activated"
            );
        }
        let shimmed;
        let effective_request = if use_shim {
            shimmed = {
                let mut r = request.clone();
                prompted_tools::inject_tool_prompt(&mut r);
                r
            };
            &shimmed
        } else {
            request
        };

        // Context: send to HQ's copy of the model with the window HQ needs, and refuse a prompt
        // that would not fit it, instead of letting Ollama cut it.
        let num_ctx = Self::num_ctx(&request.model);
        let mut body = Self::build_body(effective_request, false)?;
        fits(&body, num_ctx)?;
        let serving = self.serving_model(&effective_request.model, num_ctx).await;
        body["model"] = serde_json::json!(serving);
        let url = format!("{}/chat/completions", self.v1);
        let resp = crate::http::SHARED_HTTP_CLIENT
            .post(&url)
            .header("Authorization", "Bearer ollama")
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .context("Ollama HTTP request")?;
        // Check the loaded context once per copy. The /v1 route cannot say how long to keep the
        // model, so once the answer is in, the native API is asked to keep it (below).
        let first_use = self
            .verified
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(serving.clone());
        if first_use {
            let (native, checked) = (self.native.clone(), serving.clone());
            tokio::spawn(async move {
                if let Some(warning) =
                    context_shortfall(loaded_context(&native, &checked).await, num_ctx)
                {
                    tracing::warn!(model = %checked, "{warning}");
                }
            });
        }

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body_str = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!("Ollama error {status}: {body_str}"));
        }

        let json: serde_json::Value = resp.json().await.context("parse Ollama response")?;
        // The model stays loaded while HQ is using it, and is let go when the owner picks another
        // one (`hold::release`); it no longer leaves the moment each answer lands.
        crate::hold::ModelHandle::at(&self.native, &serving)
            .keep_in_background(crate::hold::Keep::For(hq_core::config::KEEP_LOADED));

        // Parse using async-openai type so we can reuse parse_assistant_message.
        let response: async_openai::types::CreateChatCompletionResponse =
            serde_json::from_value(json.clone()).context("deserialize Ollama response")?;

        let choice = response.choices.first().context("no choices in response")?;
        let mut message = parse_assistant_message(choice)?;

        // Strip leaked </think> closing tags. Ollama strips <think> from content
        // but can leave </think> when thinking mode bleeds through. Any content
        // before </think> is internal reasoning and should be discarded.
        if message.content.contains("</think>")
            && message.tool_calls.is_empty()
            && let Some(after) = message.content.split("</think>").last()
        {
            message.content = after.trim().to_string();
        }

        if use_shim {
            let (cleaned, calls) = prompted_tools::promote_calls(&message.content);
            message.content = cleaned;
            if !calls.is_empty() {
                message.tool_calls = calls;
            }
        }

        let (input_tokens, output_tokens) = match response.usage {
            Some(usage) => (usage.prompt_tokens, usage.completion_tokens),
            None => (0, 0),
        };

        tracing::debug!(
            model = %request.model,
            num_ctx,
            input_tokens,
            output_tokens,
            "Ollama chat complete"
        );

        Ok(ChatResponse {
            message,
            input_tokens,
            output_tokens,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            provider_cost_usd: None,
            // The copy HQ made answers under the model's own name.
            model: if response.model.starts_with(ALIAS_PREFIX) {
                request.model.clone()
            } else {
                response.model
            },
        })
    }

    async fn chat_stream(
        &self,
        request: &ChatRequest,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>> {
        // Buffer through chat() for all Ollama models: this lets us inject
        // num_ctx consistently.  Real SSE streaming can be added later once
        // the byte-level parser is in place; for local inference (30-60 s/turn)
        // the buffering latency is negligible.
        Ok(crate::provider::response_to_stream(
            self.chat(request).await?,
        ))
    }
}

/// Unload a model from Ollama now, through the native API (the `/v1` route ignores `keep_alive`).
/// Used when the owner picks another model, so the one HQ was using does not sit in memory.
pub async fn unload_ollama_model(model: &str) -> anyhow::Result<()> {
    let model = model.strip_prefix("ollama/").unwrap_or(model);
    // What is loaded is HQ's context copy of the model, so both names are let go.
    let copy = alias_name(model, OllamaProvider::num_ctx(model));
    let copy_gone = crate::hold::ModelHandle::at(OLLAMA_NATIVE, &copy)
        .keep(crate::hold::Keep::Unload)
        .await;
    let plain_gone = crate::hold::ModelHandle::at(OLLAMA_NATIVE, model)
        .keep(crate::hold::Keep::Unload)
        .await;
    copy_gone.and(plain_gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ChatMessage, MessageRole};
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn user(text: &str) -> ChatRequest {
        ChatRequest {
            model: "qwen3:8b".into(),
            messages: vec![ChatMessage {
                role: MessageRole::User,
                content: text.into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                reasoning_content: None,
                image_parts: Vec::new(),
            }],
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        }
    }

    fn answer(model: &str) -> serde_json::Value {
        serde_json::json!({
            "id": "c1", "object": "chat.completion", "created": 0, "model": model,
            "choices": [{ "index": 0, "finish_reason": "stop",
                "message": { "role": "assistant", "content": "Hello." } }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15 }
        })
    }

    #[test]
    fn the_copy_is_named_for_its_context_and_keeps_the_tag() {
        assert_eq!(alias_name("qwen3:8b", 32768), "hq-ctx32768-qwen3:8b");
        assert_eq!(alias_name("Llama3.2", 8192), "hq-ctx8192-llama3.2:latest");
        assert_eq!(
            alias_name("hf.co/user/model:Q4_K_M", 32768),
            "hq-ctx32768-hf.co_user_model:q4_k_m"
        );
    }

    #[test]
    fn a_context_smaller_than_asked_is_named_and_a_big_enough_one_is_not() {
        let warning = context_shortfall(Some(4096), 32768).unwrap();
        assert!(
            warning.contains("4096")
                && warning.contains("32768")
                && warning.contains("OLLAMA_CONTEXT_LENGTH")
        );
        assert!(context_shortfall(Some(32768), 32768).is_none());
        assert!(context_shortfall(None, 32768).is_none());
    }

    #[tokio::test]
    async fn chats_go_to_a_copy_with_the_context_set_made_once_and_answer_under_the_models_name() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .and(body_partial_json(serde_json::json!({
                "model": "hq-ctx32768-qwen3:8b", "from": "qwen3:8b",
                "parameters": { "num_ctx": 32768 }
            })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "success"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(
                serde_json::json!({ "model": "hq-ctx32768-qwen3:8b" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer("hq-ctx32768-qwen3:8b")))
            .expect(2)
            .mount(&server)
            .await;
        let provider = OllamaProvider::at(&server.uri());
        for _ in 0..2 {
            let reply = provider.chat(&user("Say hello.")).await.unwrap();
            assert_eq!(reply.message.content, "Hello.");
            assert_eq!(reply.model, "qwen3:8b");
            assert_eq!(reply.input_tokens, 12);
        }
    }

    #[tokio::test]
    async fn after_an_answer_the_model_is_asked_to_stay_loaded_and_is_never_unloaded_by_the_call() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "success"})),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer("hq-ctx32768-qwen3:8b")))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/generate"))
            .and(body_partial_json(serde_json::json!({
                "model": "hq-ctx32768-qwen3:8b", "keep_alive": "1h"
            })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"done": true})),
            )
            .expect(1)
            .mount(&server)
            .await;
        // Any unload (keep_alive 0) fails the test.
        Mock::given(method("POST"))
            .and(path("/api/generate"))
            .and(body_partial_json(serde_json::json!({ "keep_alive": 0 })))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        OllamaProvider::at(&server.uri())
            .chat(&user("Hi."))
            .await
            .unwrap();
        // The keep-alive call runs in the background; give it a moment to land.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        server.verify().await;
    }

    #[tokio::test]
    async fn a_copy_that_cannot_be_made_falls_back_to_the_model_as_before() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/create"))
            .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(
                serde_json::json!({ "model": "qwen3:8b" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer("qwen3:8b")))
            .expect(1)
            .mount(&server)
            .await;
        let reply = OllamaProvider::at(&server.uri())
            .chat(&user("Hi."))
            .await
            .unwrap();
        assert_eq!(reply.model, "qwen3:8b");
    }

    #[tokio::test]
    async fn a_prompt_that_cannot_fit_is_a_context_overflow_and_nothing_is_sent() {
        let server = MockServer::start().await;
        // Any request at all fails the test: the refusal happens before the model is touched.
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let huge = "word ".repeat(60_000);
        let err = OllamaProvider::at(&server.uri())
            .chat(&user(&huge))
            .await
            .unwrap_err();
        let llm = err
            .downcast_ref::<LlmError>()
            .expect("a typed error the session can answer by folding");
        assert!(matches!(llm, LlmError::ContextOverflow { .. }), "{llm:?}");
        assert!(llm.to_string().contains("without saying so"));
    }
}
