use std::sync::{Arc, Mutex};

use hq_core::types::{SessionEvent, ToolResult, ToolResultContent};
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use serde_json::{Value, json};

use super::*;
use crate::governance::{LiveUserTurn, TaintTracker, ToolGuardian};
use crate::session::{AgentSession, SessionConfig};
use crate::tools::AgentTool;

/// These tests run tools, never a model.
struct NoModel;

#[async_trait::async_trait]
impl LlmProvider for NoModel {
    fn name(&self) -> &str {
        "no-model"
    }
    async fn chat(&self, _request: &ChatRequest) -> anyhow::Result<ChatResponse> {
        anyhow::bail!("no model in this test")
    }
    async fn chat_stream(
        &self,
        _request: &ChatRequest,
    ) -> anyhow::Result<
        std::pin::Pin<Box<dyn tokio_stream::Stream<Item = anyhow::Result<StreamChunk>> + Send>>,
    > {
        anyhow::bail!("no model in this test")
    }
}

/// A tool under a chosen name that answers with its arguments, and remembers being run.
struct Fake {
    name: &'static str,
    read_only: bool,
    ran: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl AgentTool for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        self.name
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn is_read_only(&self) -> bool {
        self.read_only
    }
    async fn execute(&self, _id: &str, args: Value) -> anyhow::Result<ToolResult> {
        self.ran.lock().unwrap().push(self.name.to_string());
        let text = match self.name {
            "vault_search" => json!({"results": [
                {"path": "Notebooks/a.md"}, {"path": "Notebooks/b.md"}
            ]})
            .to_string(),
            "vault_read" => format!("body of {}", args["path"].as_str().unwrap_or("?")),
            _ => "ok".to_string(),
        };
        Ok(ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".to_string(),
                text,
            }],
            details: None,
            context_modifier: None,
        })
    }
}

struct Rig {
    agent: AgentSession,
    ran: Arc<Mutex<Vec<String>>>,
    taint: TaintTracker,
}

fn rig(tools: &[(&'static str, bool)]) -> Rig {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let tools: Vec<Box<dyn AgentTool>> = tools
        .iter()
        .map(|&(name, read_only)| {
            Box::new(Fake {
                name,
                read_only,
                ran: ran.clone(),
            }) as Box<dyn AgentTool>
        })
        .collect();
    let guardian = ToolGuardian::with_default_mode(
        vec![std::env::current_dir().unwrap()],
        hq_core::types::SecurityProfile::Guarded,
    );
    let taint = guardian.taint().clone();
    let registry = guardian.build_registry(tools, LiveUserTurn::unattended());
    let provider: Arc<dyn LlmProvider> = Arc::new(NoModel);
    let mut agent = AgentSession::new(provider, registry, SessionConfig::default());
    agent.set_read_script(true);
    Rig { agent, ran, taint }
}

async fn run(agent: &AgentSession, script: &str) -> String {
    agent
        .call_tool_for_test(SCRIPT_TOOL, json!({"script": script}))
        .await
        .unwrap()
        .text()
}

const READS: &[(&str, bool)] = &[("vault_search", true), ("vault_read", true)];

#[tokio::test]
async fn a_script_chains_reads_and_returns_only_what_it_keeps() {
    let mut rig = rig(READS);
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    rig.agent.on_event(move |e| {
        if let SessionEvent::ToolStart {
            tool_name,
            tool_call_id,
            ..
        } = e
        {
            seen.lock().unwrap().push((tool_name, tool_call_id));
        }
    });
    let out = run(
        &rig.agent,
        r#"let hits = tool("vault_search", #{query: "x"});
           let second = tool("vault_read", #{path: hits.results[1].path});
           `found ${hits.results.len()}, ${second}`"#,
    )
    .await;
    assert_eq!(out, "found 2, body of Notebooks/b.md");
    let names: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .map(|(n, id)| format!("{n} {id}"))
        .collect();
    assert_eq!(
        names,
        ["vault_search test-call.1", "vault_read test-call.2"]
    );
}

#[tokio::test]
async fn a_script_cannot_call_anything_that_is_not_a_read() {
    // A writer, and a tool whose name is on the list but which says it changes things.
    let rig = rig(&[("vault_note", false), ("vault_read", false)]);
    for tool in ["vault_note", "vault_read", "read_script", "tool_search"] {
        let out = run(&rig.agent, &format!(r#"tool("{tool}", #{{}})"#)).await;
        assert!(out.contains("cannot be called from a script"), "{out}");
    }
    assert!(rig.ran.lock().unwrap().is_empty(), "nothing ran");
}

#[tokio::test]
async fn a_wrong_guess_about_a_result_is_told_the_fields() {
    let rig = rig(READS);
    let out = run(
        &rig.agent,
        r#"let hits = tool("vault_search"); tool("vault_read", #{path: hits.items[0].path})"#,
    )
    .await;
    assert!(out.starts_with("Script error:"), "{out}");
    assert!(out.contains("vault_search -> {results: [{path}]}"), "{out}");
}

#[tokio::test]
async fn a_short_text_answer_is_shown_even_when_the_script_drops_it() {
    let rig = rig(READS);
    let out = run(
        &rig.agent,
        r#"tool("vault_read", #{path: "gone.md"}); "done""#,
    )
    .await;
    assert_eq!(out, "done\nvault_read answered: body of gone.md");
}

#[tokio::test]
async fn a_script_is_bounded() {
    let rig = rig(READS);
    let out = run(&rig.agent, r#"loop { tool("vault_search"); }"#).await;
    assert!(out.contains("at most 20 calls"), "{out}");
    assert_eq!(rig.ran.lock().unwrap().len(), MAX_CALLS);

    let out = run(&rig.agent, "let n = 0; loop { n += 1; }").await;
    assert!(out.contains("Too many operations"), "{out}");

    let out = run(&rig.agent, r#"let s = "x"; loop { s += s; }"#).await;
    assert!(out.starts_with("Script error:"), "{out}");

    let out = run(&rig.agent, r#"eval("1")"#).await;
    assert!(out.starts_with("Script error:"), "{out}");
    let out = run(&rig.agent, r#"import "x" as y; 1"#).await;
    assert!(out.starts_with("Script error:"), "{out}");
}

#[tokio::test]
async fn outside_text_read_by_a_script_taints_the_chat() {
    let rig = rig(&[("web_fetch", true)]);
    assert!(!rig.taint.is_hard_tainted());
    let out = run(
        &rig.agent,
        r#"tool("web_fetch", #{url: "https://example.com"}); 1"#,
    )
    .await;
    assert!(out.starts_with('1'), "{out}");
    assert!(rig.taint.is_hard_tainted(), "the governed path marked it");
}

#[tokio::test]
async fn the_tool_is_declared_only_when_on_and_there_is_something_to_read() {
    let declared = |rig: &Rig| {
        let tools = rig.agent.tools.try_lock().unwrap();
        rig.agent.offers_read_script(&tools)
    };
    assert!(declared(&rig(READS)));
    assert!(!declared(&rig(&[("vault_note", false)])));
    let mut off = rig(READS);
    off.agent.set_read_script(false);
    assert!(!declared(&off));
    assert_eq!(run(&off.agent, "1").await, "read_script is turned off.");
}
