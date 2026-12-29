//! A whole chat turn with a scripted model, for tests that follow a job across turns (the web
//! server's resume tests). Test builds and the `test-util` feature only.
//!
//! Real pieces: the session loop, the governance stack and `OwnerApproval` (so a call that asks
//! parks, an approved call runs once, a declined one is reported). Scripted pieces: the model,
//! which makes the calls it is told to in order, and the tools, which only record what ran.
//! Nothing here reaches a network or a real tool.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{
    ChatMessage, MessageRole, SecurityProfile, ToolCall, ToolResult, ToolResultContent,
};
use hq_db::Database;
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use serde_json::{Value, json};
use tokio_stream::Stream;

use crate::governance::{LiveUserTurn, OwnerApproval, ToolGuardian};
use crate::session::{AgentSession, SessionConfig};
use crate::tools::AgentTool;

/// What the scripted model does next.
#[derive(Debug, Clone)]
pub enum Step {
    /// Call this tool with these arguments.
    Call(&'static str, Value),
    /// Answer in words, which ends the turn.
    Say(&'static str),
}

/// What a scripted turn left behind.
#[derive(Debug, Default)]
pub struct TurnLog {
    /// Every call that reached its tool, with the arguments the tool got (no `_hq_*` keys).
    pub ran: Vec<(String, Value)>,
    /// Everything the model could read when it made its last move: the prompt, its own calls and
    /// every result it was told.
    pub transcript: String,
    /// The reply the turn ended on.
    pub answer: String,
}

impl TurnLog {
    pub fn ran_tool(&self, name: &str) -> usize {
        self.ran.iter().filter(|(n, _)| n == name).count()
    }
}

/// The tools of a scripted turn: two that ask the owner (zone B) and one read.
pub const ASKING_TOOLS: [&str; 2] = ["bash", "google_workspace"];
pub const READ_TOOL: &str = "task_list";

struct Recorder {
    name: &'static str,
    ran: Arc<Mutex<Vec<(String, Value)>>>,
}

#[async_trait]
impl AgentTool for Recorder {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "recorder"
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn is_read_only(&self) -> bool {
        self.name == READ_TOOL
    }
    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let shown: serde_json::Map<String, Value> = args
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(k, _)| !k.starts_with(hq_core::approval_key::RUNTIME_ARG_PREFIX))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.ran
            .lock()
            .unwrap()
            .push((self.name.to_string(), Value::Object(shown)));
        Ok(ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".to_string(),
                text: format!("{} ran", self.name),
            }],
            details: None,
            context_modifier: None,
        })
    }
}

struct Script {
    steps: Mutex<VecDeque<Step>>,
    last_request: Mutex<Vec<ChatMessage>>,
}

#[async_trait]
impl LlmProvider for Script {
    fn name(&self) -> &str {
        "scripted-turn"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        *self.last_request.lock().unwrap() = request.messages.clone();
        let step = self.steps.lock().unwrap().pop_front();
        let (content, tool_calls) = match step {
            Some(Step::Call(name, arguments)) => (
                String::new(),
                vec![ToolCall {
                    id: format!("call_{}", uuid::Uuid::new_v4()),
                    name: name.to_string(),
                    arguments,
                }],
            ),
            Some(Step::Say(text)) => (text.to_string(), Vec::new()),
            None => ("(script ended)".to_string(), Vec::new()),
        };
        Ok(ChatResponse {
            cut_short: false,
            message: ChatMessage {
                image_parts: Vec::new(),
                role: MessageRole::Assistant,
                content,
                tool_calls,
                tool_call_id: None,
                reasoning_content: None,
            },
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            provider_cost_usd: None,
            model: "scripted".to_string(),
        })
    }

    async fn chat_stream(
        &self,
        _request: &ChatRequest,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>> {
        anyhow::bail!("the scripted model answers whole messages only")
    }
}

/// Runs one turn in the chat `scope` (`web:<thread>`): `prompt` goes in, the model does `steps`,
/// every call passes through the real governance stack with `db` as the owner's inbox.
pub async fn run_owner_turn(
    db: Arc<Database>,
    scope: &str,
    prompt: &str,
    steps: Vec<Step>,
) -> TurnLog {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let tools: Vec<Box<dyn AgentTool>> = ASKING_TOOLS
        .into_iter()
        .chain([READ_TOOL])
        .map(|name| {
            Box::new(Recorder {
                name,
                ran: ran.clone(),
            }) as Box<dyn AgentTool>
        })
        .collect();
    let mut guardian =
        ToolGuardian::with_default_mode(vec![std::env::temp_dir()], SecurityProfile::Standard);
    guardian.set_owner_approval(Some(OwnerApproval::new(db, scope)));
    let registry = guardian.build_registry(tools, LiveUserTurn::unattended());
    let script = Arc::new(Script {
        steps: Mutex::new(steps.into()),
        last_request: Mutex::new(Vec::new()),
    });
    let config = SessionConfig {
        max_retries: 0,
        max_duration_secs: None,
        ..SessionConfig::default()
    };
    let mut session = AgentSession::new(script.clone(), registry, config);
    // As the owner's web chat has it.
    session.set_second_route(Vec::new());
    let answer = session
        .prompt(prompt)
        .await
        .map(|r| r.text().to_string())
        .unwrap_or_default();
    let transcript = script
        .last_request
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.content.clone())
        .collect::<Vec<_>>()
        .join("\n---\n");
    let ran = ran.lock().unwrap().clone();
    TurnLog {
        ran,
        transcript,
        answer,
    }
}
