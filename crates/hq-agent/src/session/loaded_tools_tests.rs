use super::*;

/// `call_tool` for the test tool, as a model would write it.
fn call(args: serde_json::Value) -> BufferedReply {
    BufferedReply::ToolCall {
        id: "call-tool".to_string(),
        name: "call_tool".to_string(),
        arguments: args,
    }
}

/// A chat that looks a tool up, runs `then`, and answers.
fn looks_up(then: BufferedReply, stable: bool) -> (AgentSession, Arc<MockProvider>) {
    let provider = Arc::new(MockProvider::new(
        vec![
            BufferedReply::ToolCall {
                id: "call-search".to_string(),
                name: "tool_search".to_string(),
                arguments: serde_json::json!({"query": "contract"}),
            },
            then,
            BufferedReply::Complete("done".to_string()),
        ],
        vec![],
    ));
    let mut registry = crate::governance::ToolGuardian::with_default_mode(
        vec![std::env::current_dir().unwrap()],
        SecurityProfile::Guarded,
    )
    .build_registry(
        vec![Box::new(ContractTool { cancel: None })],
        crate::governance::LiveUserTurn::unattended(),
    );
    registry.keep_eager_only(Vec::new());
    let config = SessionConfig {
        max_retries: 0,
        max_duration_secs: None,
        ..SessionConfig::default()
    };
    let mut agent = AgentSession::new(provider.clone(), registry, config);
    agent.set_system_prompt("SOUL".to_string());
    agent.set_stable_tools(stable);
    (agent, provider)
}

/// The start of a request as a provider caches it: the tools, then the messages.
fn wire(request: &ChatRequest) -> String {
    let tools = serde_json::to_string(&request.tools).unwrap();
    let messages = serde_json::to_string(&request.messages).unwrap();
    format!("{tools}{}", messages.trim_end_matches(']'))
}

fn last_tool_answer(request: &ChatRequest) -> &str {
    let answer = request
        .messages
        .iter()
        .rfind(|m| m.role == MessageRole::Tool);
    &answer.expect("a tool answer").content
}

#[tokio::test]
async fn a_loaded_tool_runs_and_every_request_begins_with_the_one_before() {
    let (mut agent, provider) = looks_up(
        call(serde_json::json!({"name": "contract_tool", "args": {"input": "value"}})),
        true,
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    agent.on_event(move |event| sink.lock().unwrap().push(event));

    let result = agent.prompt("use the contract tool").await.unwrap();

    assert_eq!(result.text(), "done");
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    for pair in requests.windows(2) {
        assert!(
            wire(&pair[1]).starts_with(&wire(&pair[0])),
            "loading or running a tool changed what the provider had cached"
        );
    }
    let answers: Vec<&str> = requests[2]
        .messages
        .iter()
        .filter(|m| m.role == MessageRole::Tool)
        .map(|m| m.content.as_str())
        .collect();
    assert!(
        answers[0].contains("contract_tool(") && answers[0].contains("schema: {"),
        "{answers:?}"
    );
    assert_eq!(answers[1], "tool output");

    // The owner sees the tool that ran, with its own arguments.
    let started: Vec<(String, serde_json::Value)> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolStart {
                tool_name,
                arguments,
                ..
            } => Some((tool_name.clone(), arguments.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        started[1],
        (
            "contract_tool".to_string(),
            serde_json::json!({"input": "value"})
        )
    );
}

#[tokio::test]
async fn without_the_switch_the_tool_joins_the_list_and_there_is_no_call_tool() {
    let (mut agent, provider) = looks_up(
        BufferedReply::ToolCall {
            id: "call-tool".to_string(),
            name: "contract_tool".to_string(),
            arguments: serde_json::json!({"input": "value"}),
        },
        false,
    );
    agent.prompt("use the contract tool").await.unwrap();
    let requests = provider.requests.lock().unwrap();
    assert!(
        requests
            .iter()
            .all(|r| r.tools.iter().all(|t| t.name != "call_tool"))
    );
    assert!(requests[1].tools.iter().any(|t| t.name == "contract_tool"));
}

#[tokio::test]
async fn a_call_that_names_no_tool_or_has_no_readable_arguments_is_explained_and_not_run() {
    for (args, says) in [
        (serde_json::json!({"args": {}}), "in `name`"),
        (
            serde_json::json!({"name": "call_tool", "args": {}}),
            "in `name`",
        ),
        (
            serde_json::json!({"name": "contract_tool", "args": "{\"input\": \"va"}),
            "not a JSON object",
        ),
    ] {
        let (mut agent, provider) = looks_up(call(args.clone()), true);
        assert_eq!(agent.prompt("go").await.unwrap().text(), "done");
        let requests = provider.requests.lock().unwrap();
        let told = last_tool_answer(&requests[2]);
        assert!(told.contains(says), "{args}: {told}");
    }
}

#[test]
fn arguments_fit_only_a_tool_that_has_them_all() {
    let def = hq_core::types::ToolDefinition {
        name: "look".to_string(),
        description: String::new(),
        parameters: serde_json::json!({"required": ["action"], "properties": {
            "action": {"enum": ["file", "api"]}, "path": {"type": "string"}}}),
    };
    let fits = |args: serde_json::Value| {
        crate::session::loaded_tools::fits(&def, args.as_object().unwrap())
    };
    assert!(fits(serde_json::json!({"action": "file", "path": "a.ts"})));
    assert!(!fits(
        serde_json::json!({"action": "delete", "path": "a.ts"})
    ));
    assert!(!fits(serde_json::json!({"action": "file", "other": 1})));
    assert!(!fits(serde_json::json!({"path": "a.ts"})));
}

/// A tool that reads, or one that writes, taking the same arguments.
struct Takes {
    name: &'static str,
    reads: bool,
}

#[async_trait]
impl crate::tools::AgentTool for Takes {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "Read or write a file"
    }
    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {"repo": {}, "path": {}}})
    }
    fn is_read_only(&self) -> bool {
        self.reads
    }
    async fn execute(&self, _id: &str, _args: serde_json::Value) -> anyhow::Result<ToolResult> {
        anyhow::bail!("not run here")
    }
}

#[tokio::test]
async fn a_missing_name_is_filled_in_only_when_one_reading_tool_fits() {
    let nameless = ToolCall {
        id: "call".to_string(),
        name: "call_tool".to_string(),
        arguments: serde_json::json!({"args": {"repo": "o/r", "path": "a.ts"}}),
    };
    for (reading, expected) in [
        (vec!["look"], Ok("look")),
        (vec!["look", "peek"], Err("these fit: look, peek")),
        // The one that writes is named to the model, not run for it.
        (vec![], Err("take such arguments: change.")),
    ] {
        let mut tools: Vec<Box<dyn crate::tools::AgentTool>> = vec![Box::new(Takes {
            name: "change",
            reads: false,
        })];
        for name in reading {
            tools.push(Box::new(Takes { name, reads: true }));
        }
        let (mut agent, _) = looks_up(BufferedReply::Complete(String::new()), true);
        let mut registry = crate::governance::ToolGuardian::with_default_mode(
            vec![std::env::current_dir().unwrap()],
            SecurityProfile::Guarded,
        )
        .build_registry(tools, crate::governance::LiveUserTurn::unattended());
        registry.keep_eager_only(Vec::new());
        agent.tools = Arc::new(tokio::sync::Mutex::new(registry));
        let mut unreadable = HashMap::new();
        let run = agent
            .calls_to_run(vec![nameless.clone()], &mut unreadable)
            .await;
        match expected {
            Ok(name) => {
                assert_eq!(run[0].name, name);
                assert_eq!(run[0].arguments["path"], "a.ts");
                assert!(unreadable.is_empty());
            }
            Err(says) => assert!(unreadable["call"].contains(says), "{unreadable:?}"),
        }
    }
}

#[tokio::test]
async fn arguments_sent_under_another_name_or_beside_the_name_still_arrive() {
    for args in [
        serde_json::json!({"name": "contract_tool", "arguments": {"input": "value"}}),
        serde_json::json!({"name": "contract_tool", "input": "value"}),
    ] {
        let (mut agent, provider) = looks_up(call(args.clone()), true);
        agent.prompt("go").await.unwrap();
        let requests = provider.requests.lock().unwrap();
        assert_eq!(last_tool_answer(&requests[2]), "tool output", "{args}");
    }
}

#[tokio::test]
async fn arguments_written_as_a_json_string_are_read() {
    let (mut agent, provider) = looks_up(
        call(serde_json::json!({"name": "contract_tool", "args": "{\"input\": \"value\"}"})),
        true,
    );
    agent.prompt("go").await.unwrap();
    let requests = provider.requests.lock().unwrap();
    assert_eq!(last_tool_answer(&requests[2]), "tool output");
}
