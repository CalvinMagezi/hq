//! Append-only context meter for the native agent session.
//!
//! After a tool-calling step whose results have been pushed, and only when the
//! turn loop is going to call the model again, appends one short `User` message
//! starting with [`CONTEXT_METER_PREFIX`] (not `TURN_CONTEXT_HEADER`, so
//! provider cache breakpoints stay on the per-turn context note).

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use hq_core::types::{CONTEXT_METER_PREFIX, ChatMessage, MessageRole};

use super::AgentSession;

/// Format a token count compactly (`420`, `41k`, `200k`, `1m`, `1.2m`).
fn format_tokens(tokens: usize) -> String {
    if tokens >= 1_000_000 {
        if tokens.is_multiple_of(1_000_000) {
            format!("{}m", tokens / 1_000_000)
        } else {
            format!("{:.1}m", tokens as f64 / 1_000_000.0)
        }
    } else if tokens >= 1_000 {
        format!("{}k", (tokens + 500) / 1_000)
    } else {
        tokens.to_string()
    }
}

/// Format a Copilot credit total (`320 credits`, `2.5 credits`).
fn format_credits(credits: f64) -> String {
    let clamped = credits.max(0.0);
    if (clamped - clamped.round()).abs() < 0.05 {
        format!("{} credits", clamped.round() as u64)
    } else {
        format!("{clamped:.1} credits")
    }
}

/// Format the one-line context meter message.
///
/// Example: `[meter] step 7 | context 41k of 200k tokens | 320 credits | 4.2 min`.
pub(super) fn format_meter_line(
    step: u32,
    estimated_tokens: usize,
    context_window: usize,
    credits_used: Option<f64>,
    elapsed: Duration,
) -> String {
    let context = if context_window > 0 {
        format!(
            "context {} of {} tokens",
            format_tokens(estimated_tokens),
            format_tokens(context_window),
        )
    } else {
        format!("context {} tokens", format_tokens(estimated_tokens))
    };

    let elapsed_min = elapsed.as_secs_f64() / 60.0;
    match credits_used {
        Some(credits) => format!(
            "{CONTEXT_METER_PREFIX}step {step} | {context} | {} | {elapsed_min:.1} min",
            format_credits(credits),
        ),
        None => format!("{CONTEXT_METER_PREFIX}step {step} | {context} | {elapsed_min:.1} min"),
    }
}

impl AgentSession {
    /// Append one short context meter line after a tool step when the loop is
    /// about to call the model again.
    pub(crate) fn append_context_meter(&mut self, step: u32, run_started: Instant) {
        if !self.config.context_meter || self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let line = format_meter_line(
            step,
            self.estimate_tokens(),
            self.config.context_window,
            self.run_credits_used(),
            run_started.elapsed(),
        );
        self.push_message(ChatMessage {
            image_parts: Vec::new(),
            role: MessageRole::User,
            content: line,
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_full_meter_line_with_credits_and_window() {
        let line = format_meter_line(
            7,
            41_200,
            200_000,
            Some(320.0),
            Duration::from_secs(252), // 4.2 min
        );
        assert_eq!(
            line,
            "[meter] step 7 | context 41k of 200k tokens | 320 credits | 4.2 min"
        );
    }

    #[test]
    fn omits_credits_when_unknown_and_window_when_zero() {
        assert_eq!(
            format_meter_line(2, 12_400, 200_000, None, Duration::from_secs(30)),
            "[meter] step 2 | context 12k of 200k tokens | 0.5 min"
        );
        assert_eq!(
            format_meter_line(1, 650, 0, None, Duration::from_secs(6)),
            "[meter] step 1 | context 650 tokens | 0.1 min"
        );
    }

    #[test]
    fn formats_fractional_credits_and_million_token_windows() {
        assert_eq!(
            format_meter_line(3, 150_000, 1_000_000, Some(2.5), Duration::from_secs(60)),
            "[meter] step 3 | context 150k of 1m tokens | 2.5 credits | 1.0 min"
        );
    }

    use async_trait::async_trait;
    use hq_core::types::{
        SecurityProfile, ToolCall, ToolResult, ToolResultContent, is_context_meter_message,
    };
    use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
    use std::collections::VecDeque;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use tokio_stream::Stream;

    use crate::governance::{LiveUserTurn, TaintTracker, ToolGuardian};
    use crate::session::SessionConfig;
    use crate::tools::AgentTool;

    struct ScriptedProvider {
        name: &'static str,
        replies: Mutex<VecDeque<ChatMessage>>,
        requests: Mutex<Vec<ChatRequest>>,
    }

    impl ScriptedProvider {
        fn new(name: &'static str, replies: Vec<ChatMessage>) -> Self {
            Self {
                name,
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl LlmProvider for ScriptedProvider {
        fn name(&self) -> &str {
            self.name
        }

        async fn chat(&self, request: &ChatRequest) -> anyhow::Result<ChatResponse> {
            self.requests.lock().unwrap().push(request.clone());
            let message = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted reply");
            Ok(ChatResponse {
                cut_short: false,
                message,
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                provider_cost_usd: None,
                model: "test-model".to_string(),
            })
        }

        async fn chat_stream(
            &self,
            _request: &ChatRequest,
        ) -> anyhow::Result<Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>>
        {
            unreachable!("meter tests drive buffered prompt()")
        }
    }

    struct EchoTool;

    #[async_trait]
    impl AgentTool for EchoTool {
        fn name(&self) -> &str {
            "echo"
        }
        fn description(&self) -> &str {
            "echoes input"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {"x": {"type": "string"}}})
        }
        fn is_read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _id: &str, args: serde_json::Value) -> anyhow::Result<ToolResult> {
            Ok(ToolResult {
                content: vec![ToolResultContent {
                    r#type: "text".to_string(),
                    text: format!("echo:{}", args["x"].as_str().unwrap_or("")),
                }],
                details: None,
                context_modifier: None,
            })
        }
    }

    fn assistant_msg(content: &str, tool_calls: Vec<ToolCall>) -> ChatMessage {
        ChatMessage {
            image_parts: Vec::new(),
            role: MessageRole::Assistant,
            content: content.to_string(),
            tool_calls,
            tool_call_id: None,
            reasoning_content: None,
        }
    }

    fn make_session(provider: Arc<ScriptedProvider>, config: SessionConfig) -> AgentSession {
        let governed = ToolGuardian::with_default_mode(
            vec![std::env::current_dir().unwrap()],
            SecurityProfile::Guarded,
        )
        .build_registry(vec![Box::new(EchoTool)], LiveUserTurn::unattended());
        AgentSession::new(provider, governed, config)
    }

    #[tokio::test]
    async fn no_tool_calls_means_no_meter() {
        let provider = Arc::new(ScriptedProvider::new(
            "mock",
            vec![assistant_msg("just words", Vec::new())],
        ));
        let mut session = make_session(provider.clone(), SessionConfig::default());
        let res = session.prompt("hello").await.unwrap();
        assert_eq!(res.text(), "just words");
        assert!(
            session
                .messages()
                .iter()
                .all(|m| !is_context_meter_message(m)),
            "a turn with no tool calls must not append a meter"
        );
    }

    #[tokio::test]
    async fn tool_step_appends_one_meter_after_all_results_and_never_taints_or_spoofs_owner() {
        let provider = Arc::new(ScriptedProvider::new(
            "mock",
            vec![
                assistant_msg(
                    "",
                    vec![
                        ToolCall {
                            id: "c1".into(),
                            name: "echo".into(),
                            arguments: serde_json::json!({"x": "one"}),
                        },
                        ToolCall {
                            id: "c2".into(),
                            name: "echo".into(),
                            arguments: serde_json::json!({"x": "two"}),
                        },
                    ],
                ),
                assistant_msg("all done", Vec::new()),
            ],
        ));
        let mut session = make_session(provider.clone(), SessionConfig::default());
        let taint = TaintTracker::new();
        session.set_taint(taint.clone());

        let res = session.prompt("run both").await.unwrap();
        assert_eq!(res.text(), "all done");

        // Second model call saw: user("run both"), assistant(2 calls), tool(c1), tool(c2), user("[meter] step 1 ...").
        let reqs = provider.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        let second = &reqs[1].messages;
        let len = second.len();
        assert_eq!(second[len - 3].role, MessageRole::Tool);
        assert_eq!(second[len - 3].tool_call_id.as_deref(), Some("c1"));
        assert_eq!(second[len - 2].role, MessageRole::Tool);
        assert_eq!(second[len - 2].tool_call_id.as_deref(), Some("c2"));
        assert!(is_context_meter_message(&second[len - 1]));
        assert!(
            second[len - 1]
                .content
                .starts_with("[meter] step 1 | context ")
        );
        assert!(second[len - 1].content.contains(" of 200k tokens | "));
        assert!(!second[len - 1].content.contains("credits"));
        assert!(second[len - 1].content.ends_with(" min"));

        // Terminal step did not append a second meter.
        let meter_count = session
            .messages()
            .iter()
            .filter(|m| is_context_meter_message(m))
            .count();
        assert_eq!(meter_count, 1);

        // Meter is never mistaken for the owner's previous message and never taints the chat.
        assert_eq!(
            session.previous_owner_message().as_deref(),
            Some("run both")
        );
        assert!(!taint.is_tainted());
    }

    #[tokio::test]
    async fn config_switch_off_suppresses_meter() {
        let provider = Arc::new(ScriptedProvider::new(
            "mock",
            vec![
                assistant_msg(
                    "",
                    vec![ToolCall {
                        id: "c1".into(),
                        name: "echo".into(),
                        arguments: serde_json::json!({"x": "one"}),
                    }],
                ),
                assistant_msg("done", Vec::new()),
            ],
        ));
        let cfg = SessionConfig {
            context_meter: false,
            ..SessionConfig::default()
        };
        let mut session = make_session(provider, cfg);
        session.prompt("go").await.unwrap();
        assert!(
            session
                .messages()
                .iter()
                .all(|m| !is_context_meter_message(m)),
            "context_meter: false must suppress the meter"
        );
    }

    #[tokio::test]
    async fn copilot_credits_appear_in_meter_when_known() {
        let readings = Arc::new(Mutex::new(VecDeque::from([Some(100.0), Some(112.0)])));
        let reader: super::super::credits::CreditReader = {
            let readings = readings.clone();
            Arc::new(move || {
                let next = readings.lock().unwrap().pop_front().flatten();
                Box::pin(async move { next })
            })
        };

        let provider = Arc::new(ScriptedProvider::new(
            super::super::credits::COPILOT_BACKEND,
            vec![
                assistant_msg(
                    "",
                    vec![ToolCall {
                        id: "c1".into(),
                        name: "echo".into(),
                        arguments: serde_json::json!({"x": "one"}),
                    }],
                ),
                assistant_msg("done", Vec::new()),
            ],
        ));
        let mut session = make_session(provider.clone(), SessionConfig::default());
        session.step_credits = Some(super::super::credits::CreditTracker::with_reader(reader));

        session.prompt("go").await.unwrap();
        let reqs = provider.requests.lock().unwrap();
        let meter = reqs[1].messages.last().unwrap();
        assert!(is_context_meter_message(meter));
        assert!(
            meter.content.contains(" | 12 credits | "),
            "expected credits in meter, got: {}",
            meter.content
        );
    }
}
