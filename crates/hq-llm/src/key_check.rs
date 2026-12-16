//! Checking a model key before it is stored: one one-token completion against the provider.
//! Shared by the web setup screen, Settings' key replacement and a key someone provisioned.

use crate::provider::{ChatRequest, LlmProvider};
use crate::{AnthropicProvider, OpenRouterProvider};
use hq_core::setup_provider::SetupProvider;
use hq_core::types::{ChatMessage, MessageRole};
use std::time::Duration;

const TEST_TIMEOUT: Duration = Duration::from_secs(15);
const TEST_MAX_TOKENS: u32 = 1;
const TEST_PROMPT: &str = "Reply with one word.";

/// The model id the provider's own API expects: the router's `vendor/` prefix is dropped for the
/// direct Anthropic and Google endpoints, and kept for OpenRouter.
pub fn wire_model(provider: SetupProvider) -> &'static str {
    let model = provider.cheap_model();
    match provider {
        SetupProvider::OpenRouter => model,
        SetupProvider::Anthropic | SetupProvider::Google | SetupProvider::OpencodeGo => {
            model.split_once('/').map_or(model, |(_, m)| m)
        }
    }
}

fn client_for(provider: SetupProvider, key: &str) -> Box<dyn LlmProvider> {
    match provider {
        SetupProvider::OpenRouter => Box::new(OpenRouterProvider::new(key)),
        SetupProvider::Anthropic => Box::new(AnthropicProvider::new(key)),
        SetupProvider::Google => Box::new(OpenRouterProvider::new_with_base(
            key,
            crate::openai_compat::GEMINI_OPENAI_BASE_URL,
        )),
        SetupProvider::OpencodeGo => Box::new(OpenRouterProvider::new_with_base(
            key,
            hq_core::config::BackendKind::OpencodeGo
                .default_endpoint()
                .expect("opencode-go has a default endpoint"),
        )),
    }
}

/// The provider's error text with the key taken out, so it can be shown and logged.
pub fn scrub_key(error: &str, key: &str) -> String {
    if key.is_empty() {
        return error.to_string();
    }
    error.replace(key, "[key]")
}

/// One-token completion. The error text is the provider's and may contain the key: pass it
/// through [`scrub_key`] before it goes anywhere.
pub async fn try_key(provider: SetupProvider, key: &str) -> Result<(), String> {
    let request = ChatRequest {
        model: wire_model(provider).to_string(),
        messages: vec![ChatMessage {
            role: MessageRole::User,
            content: TEST_PROMPT.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
            image_parts: Vec::new(),
        }],
        tools: Vec::new(),
        temperature: None,
        max_tokens: Some(TEST_MAX_TOKENS),
    };
    let llm = client_for(provider, key);
    match tokio::time::timeout(TEST_TIMEOUT, llm.chat(&request)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the provider did not answer in time".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_providers_drop_the_router_vendor_prefix() {
        assert_eq!(wire_model(SetupProvider::Anthropic), "claude-haiku-5.5");
        assert_eq!(wire_model(SetupProvider::Google), "gemini-2.5-flash");
        assert_eq!(wire_model(SetupProvider::OpencodeGo), "deepseek-v4.1-flash");
        assert_eq!(
            wire_model(SetupProvider::OpenRouter),
            SetupProvider::OpenRouter.cheap_model()
        );
    }

    #[test]
    fn the_key_is_taken_out_of_an_error() {
        assert_eq!(scrub_key("bad key sk-1 here", "sk-1"), "bad key [key] here");
        assert_eq!(scrub_key("nothing", ""), "nothing");
    }
}
