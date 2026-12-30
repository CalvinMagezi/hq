//! HQ's own coder running on another computer.
//!
//! The whole loop runs there (`hq code-worker`, [`worker`]) in a worktree of a checkout the
//! computer already has, with that computer's files and tools. It has no key and no sign-in:
//! when it needs the model it writes the request as a line, HQ reads it over the host connection
//! it dialled, asks its own provider and writes the reply back ([`hub`]).
//!
//! The computer is not trusted with more than that. HQ picks the model, drops anything in a
//! request that would make it read a file of its own, caps the calls and the tokens of a run and
//! of a day, and applies only changes to plain files inside the checkout.

pub mod hub;
pub mod worker;

#[cfg(test)]
mod tests;

use hq_core::types::{ChatMessage, ToolDefinition};
use hq_llm::provider::{ChatRequest, ChatResponse};
use hq_tools::harness_session::edge::snapshot::FilePatch;
use serde::{Deserialize, Serialize};

/// The most one answer may be asked to hold, whatever the computer asks for.
const MAX_OUTPUT_TOKENS: u32 = 16_000;

/// A model request from the computer. It names no model: HQ picks it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireRequest {
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub tools: Vec<ToolDefinition>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

impl WireRequest {
    /// The request HQ sends its provider.
    pub fn into_chat(self, model: &str) -> ChatRequest {
        let mut messages = self.messages;
        // An attached image is a path, read from the disk of whoever sends the request.
        for message in &mut messages {
            message.image_parts.clear();
        }
        ChatRequest {
            model: model.to_string(),
            messages,
            tools: self.tools,
            temperature: self.temperature,
            max_tokens: Some(
                self.max_tokens
                    .unwrap_or(MAX_OUTPUT_TOKENS)
                    .min(MAX_OUTPUT_TOKENS),
            ),
        }
    }
}

/// The model's answer, on its way back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireReply {
    pub message: ChatMessage,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cache_read_tokens: u32,
    pub cache_write_tokens: u32,
    pub reasoning_tokens: u32,
    pub provider_cost_usd: Option<f64>,
    pub model: String,
    pub cut_short: bool,
}

impl From<ChatResponse> for WireReply {
    fn from(r: ChatResponse) -> Self {
        Self {
            message: r.message,
            input_tokens: r.input_tokens,
            output_tokens: r.output_tokens,
            cache_read_tokens: r.cache_read_tokens,
            cache_write_tokens: r.cache_write_tokens,
            reasoning_tokens: r.reasoning_tokens,
            provider_cost_usd: r.provider_cost_usd,
            model: r.model,
            cut_short: r.cut_short,
        }
    }
}

impl From<WireReply> for ChatResponse {
    fn from(r: WireReply) -> Self {
        Self {
            message: r.message,
            input_tokens: r.input_tokens,
            output_tokens: r.output_tokens,
            cache_read_tokens: r.cache_read_tokens,
            cache_write_tokens: r.cache_write_tokens,
            reasoning_tokens: r.reasoning_tokens,
            provider_cost_usd: r.provider_cost_usd,
            model: r.model,
            cut_short: r.cut_short,
        }
    }
}

/// A line from HQ to the computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToWorker {
    Init {
        /// The id of this run, for the child session.
        id: String,
        task: String,
        brief: String,
        /// What the session had already changed, applied before the work starts.
        changes: Vec<FilePatch>,
        timeout_secs: u64,
    },
    Reply {
        id: u64,
        reply: Box<WireReply>,
    },
    /// HQ did not get an answer for request `id`.
    Refused {
        id: u64,
        message: String,
    },
}

/// A line from the computer to HQ.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromWorker {
    Model {
        id: u64,
        request: WireRequest,
    },
    /// A tool the coder started, for the session's log.
    Tool {
        name: String,
        arguments: serde_json::Value,
    },
    Done {
        summary: String,
        /// Every file that differs from the commit the run started from.
        changes: Vec<FilePatch>,
        /// Changed files that are not text, or too large to send.
        skipped: Vec<String>,
    },
    Failed {
        message: String,
    },
}
