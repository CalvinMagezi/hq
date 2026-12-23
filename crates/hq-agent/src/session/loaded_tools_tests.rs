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
