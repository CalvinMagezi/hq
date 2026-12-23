//! Batches at the gate, through a real session: real `ToolGuardian` and `OwnerApproval` over an
//! in-memory database. Each tool is an echo, so a call that ran comes back as its own arguments.

use std::sync::Arc;

use async_trait::async_trait;
use futures::Stream;
use hq_core::types::{PermissionMode, SecurityProfile, ToolCall, ToolResult};
use hq_llm::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use serde_json::{Value, json};

use super::AgentSession;
use crate::governance::{LiveUserTurn, OwnerApproval, RunStepsTool, ToolGuardian};
use crate::session::SessionConfig;
use crate::tools::AgentTool;

struct Echo(&'static str);

#[async_trait]
impl AgentTool for Echo {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "echo"
    }
    fn parameters(&self) -> Value {
        Value::Object(Default::default())
    }
    async fn execute(&self, _id: &str, args: Value) -> anyhow::Result<ToolResult> {
        Ok(crate::coding::text_result(format!(
            "ran {} {}",
            self.0,
            args["message"]
                .as_str()
                .or(args["command"].as_str())
                .unwrap_or_default()
        )))
    }
}

struct NoProvider;

#[async_trait]
impl LlmProvider for NoProvider {
    fn name(&self) -> &str {
        "none"
    }
    async fn chat(&self, _: &ChatRequest) -> anyhow::Result<ChatResponse> {
        anyhow::bail!("not used")
    }
    async fn chat_stream(
        &self,
        _: &ChatRequest,
    ) -> anyhow::Result<std::pin::Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>>
    {
        anyhow::bail!("not used")
    }
}

struct Chat {
    db: Arc<hq_db::Database>,
    session: AgentSession,
    _dir: tempfile::TempDir,
}

impl Chat {
    fn new() -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Arc::new(hq_db::Database::open_memory().unwrap());
        let mut guardian = ToolGuardian::new(
            vec![dir.path().canonicalize().unwrap()],
            SecurityProfile::Guarded,
            PermissionMode::Default,
        );
        guardian.set_owner_approval(Some(OwnerApproval::new(db.clone(), "web:t1")));
        let tools: Vec<Box<dyn AgentTool>> = vec![
            Box::new(RunStepsTool),
            Box::new(Echo("bash")),
            Box::new(Echo("git_commit")),
            Box::new(Echo("git_pr")),
        ];
        let registry = guardian.build_registry(tools, LiveUserTurn::unattended());
        let session = AgentSession::new(Arc::new(NoProvider), registry, SessionConfig::default());
        Self {
            db,
            session,
            _dir: dir,
        }
    }

    fn cards(&self) -> Vec<hq_core::types::ValueItem> {
        hq_db::value_items::list_by_state(&self.db, hq_core::types::ValueState::Pending).unwrap()
    }

    fn approve_the_card(&self) {
        let cards = self.cards();
        assert_eq!(cards.len(), 1, "{cards:?}");
        assert!(hq_db::value_items::approve_by_id(&self.db, &cards[0].id).unwrap());
    }

    async fn run_steps(&self, steps: &Value) -> String {
        let call = call("run_steps", json!({ "steps": steps }));
        self.session.execute_tool(&call).await.unwrap().text()
    }

    /// The calls a model made together in one reply.
    async fn reply(&self, calls: &[ToolCall]) -> Vec<String> {
        self.session
            .execute_tools_parallel(calls)
            .await
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }
}

fn call(name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: format!("c-{name}"),
        name: name.to_string(),
        arguments,
    }
}

fn ship() -> Value {
    json!([
        {"tool": "git_commit", "args": {"message": "fix"}},
        {"tool": "git_pr", "args": {"message": "open"}},
    ])
}

#[tokio::test]
async fn one_card_covers_the_listed_calls_once() {
    let chat = Chat::new();
    let asked = chat.run_steps(&ship()).await;
    assert!(asked.contains("Stopped at step 1"), "{asked}");
    assert!(!asked.contains("ran git_"), "nothing ran: {asked}");
    let cards = chat.cards();
    assert_eq!(cards.len(), 1);
    for shown in ["Git commit", "Git pr", "fix", "open"] {
        assert!(cards[0].body.contains(shown), "{shown}: {}", cards[0].body);
    }

    chat.approve_the_card();
    let ran = chat.run_steps(&ship()).await;
    assert!(ran.contains("ran git_commit fix"), "{ran}");
    assert!(ran.contains("ran git_pr open"), "{ran}");
    assert!(chat.cards().is_empty(), "no second card");

    let again = chat.run_steps(&ship()).await;
    assert!(again.contains("Stopped at step 1"), "spent: {again}");
}

#[tokio::test]
async fn calls_made_together_share_one_card() {
    let chat = Chat::new();
    let calls = [
        call("git_commit", json!({"message": "fix"})),
        call("git_pr", json!({"message": "open"})),
    ];
    let out = chat.reply(&calls).await;
    assert!(out[0].contains("call run_steps with exactly"), "{}", out[0]);
    assert!(out[1].contains("Not run"), "{}", out[1]);
    assert_eq!(chat.cards().len(), 1, "one card, not two");

    chat.approve_the_card();
    let ran = chat.run_steps(&ship()).await;
    assert!(ran.contains("ran git_pr open"), "{ran}");
}

#[tokio::test]
async fn an_answer_while_the_card_waits_runs_them_all() {
    let chat = Chat::new();
    let owner = async {
        while chat.cards().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        chat.approve_the_card();
    };
    let calls = [
        call("git_commit", json!({"message": "fix"})),
        call("git_pr", json!({"message": "open"})),
    ];
    let (out, ()) = tokio::join!(chat.reply(&calls), owner);
    assert_eq!(out, ["ran git_commit fix", "ran git_pr open"]);
}

#[tokio::test]
async fn a_call_that_deletes_still_asks_on_its_own() {
    let chat = Chat::new();
    let steps = json!([
        {"tool": "git_commit", "args": {"message": "fix"}},
        {"tool": "git_pr", "args": {"message": "open"}},
        {"tool": "bash", "args": {"command": "rm -rf build"}},
    ]);
    chat.run_steps(&steps).await;
    let cards = chat.cards();
    assert_eq!(cards.len(), 1);
    assert!(!cards[0].body.contains("rm -rf"), "{}", cards[0].body);
}
