//! LLM provider abstraction layer.

pub mod anthropic;
pub mod backend_chain;
pub mod budget;
mod cache_marks;
pub mod chatgpt;
pub mod copilot;
pub mod copilot_burn;
pub mod copilot_catalog;
pub mod copilot_pick;
pub mod copilot_signin;
mod copilot_tiers;
pub mod copilot_usage;
pub mod cost;
pub mod decision;
pub mod decision_report;
pub mod forecast;
pub mod hold;
pub mod http;
pub mod instrument;
pub mod key_check;
pub mod models;
pub mod ollama;
pub mod openai_compat;
pub mod openrouter_usage;
pub mod outcome_sink;
mod output_cap;
pub mod prompted_tools;
pub mod provider;
mod provider_error;
pub mod provider_usage;
pub mod ratelimit;
mod reasoning_replay;
pub mod reconcile;
pub mod responses;
pub mod router;
mod stream;
mod tap;
pub mod tool_images;
pub mod warm;

pub use anthropic::AnthropicProvider;
pub use copilot::CopilotProvider;
pub use instrument::{ExternalCall, InstrumentedProvider, Instruments, usage_from_openrouter};
pub use ollama::OllamaProvider;
pub use openai_compat::OpenRouterProvider;
pub use outcome_sink::{
    OutcomeEvent, SESSION_CONTEXT, SessionContext, SharedSink, TaskOutcomeSink, current_context,
    origin, unscoped_calls, with_default_origin, with_origin,
};
pub use provider::{
    ChatRequest, ChatResponse, LlmError, LlmProvider, StreamChunk, response_to_stream,
};
pub use router::{CostTier, LlmRouter, TaskHint};
