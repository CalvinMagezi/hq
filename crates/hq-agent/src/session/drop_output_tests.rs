use super::*;
use crate::governance::{LiveUserTurn, ToolGuardian};
use crate::session::SessionConfig;
use async_trait::async_trait;
use hq_core::types::{SecurityProfile, ToolCall, ToolResult, ToolResultContent};
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use std::pin::Pin;
use std::sync::Arc;
use tokio_stream::Stream;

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
    ) -> anyhow::Result<Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>> {
        anyhow::bail!("not used")
    }
}

struct Named(&'static str);

#[async_trait]
impl crate::tools::AgentTool for Named {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "test tool"
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    async fn execute(&self, _: &str, _: Value) -> anyhow::Result<ToolResult> {
        Ok(ToolResult {
            content: vec![ToolResultContent {
                r#type: "text".into(),
                text: "ok".into(),
            }],
            details: None,
            context_modifier: None,
        })
    }
}

/// A session with `tool_output_read` registered (unless `read_tool` is false), the vault set and
/// the tool switched on.
fn session(vault: Option<&std::path::Path>, read_tool: bool, on: bool) -> AgentSession {
    let mut tools: Vec<Box<dyn crate::tools::AgentTool>> = vec![Box::new(Named("web_fetch"))];
    if read_tool {
        tools.push(Box::new(Named(READ_TOOL)));
    }
    let registry = ToolGuardian::with_default_mode(
        vec![std::env::current_dir().unwrap()],
        SecurityProfile::Guarded,
    )
    .build_registry(tools, LiveUserTurn::unattended());
    let mut s = AgentSession::new(Arc::new(NoProvider), registry, SessionConfig::default());
    if let Some(v) = vault {
        s.set_vault_path(v.to_path_buf());
    }
    s.set_drop_tool_output(on);
    s
}

fn msg(role: MessageRole, content: &str) -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role,
        content: content.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

fn call(id: &str, tool: &str) -> ChatMessage {
    let mut m = msg(MessageRole::Assistant, "");
    m.tool_calls = vec![ToolCall {
        id: id.into(),
        name: tool.into(),
        arguments: json!({}),
    }];
    m
}

fn result(id: &str, body: &str) -> ChatMessage {
    let mut m = msg(MessageRole::Tool, body);
    m.tool_call_id = Some(id.into());
    m
}

fn big() -> String {
    "line of fetched page text\n".repeat(400)
}

/// One finished step (call c1, a big result), then the step's own drop call.
fn with_history(s: &mut AgentSession) {
    s.push_message(msg(MessageRole::User, "look it up"));
    s.push_message(call("c1", "web_fetch"));
    s.push_message(result("c1", &big()));
    s.push_message(msg(MessageRole::Assistant, "read it"));
}

fn spilled_files(vault: &std::path::Path) -> usize {
    std::fs::read_dir(vault.join("_data/spill"))
        .map(|d| {
            d.flatten()
                .map(|s| std::fs::read_dir(s.path()).map(|f| f.count()).unwrap_or(0))
                .sum()
        })
        .unwrap_or(0)
}

#[test]
fn a_result_becomes_a_stub_with_a_readable_spill_and_the_pair_stays_valid() {
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    with_history(&mut s);
    let (len, generation, before) = (
        s.messages.len(),
        s.compaction_generation,
        s.message_tokens[2],
    );
    let step_start = s.messages.len();
    let reply = s.drop_tool_output(&json!({"ids": ["c1"]}), step_start);

    assert!(
        reply.starts_with("Dropped 1 result(s), freed about "),
        "{reply}"
    );
    assert_eq!(s.messages.len(), len);
    let stub = &s.messages[2];
    assert_eq!(stub.role, MessageRole::Tool);
    assert_eq!(stub.tool_call_id.as_deref(), Some("c1"));
    assert!(stub.content.starts_with(STUB_PREFIX), "{}", stub.content);
    assert!(stub.content.contains("web_fetch") && stub.content.contains("tool_output_read"));
    assert_eq!(
        s.messages[1].tool_calls[0].id, "c1",
        "the call is untouched"
    );
    // Token counts follow the content, and a precomputed summary no longer matches.
    assert_eq!(s.message_tokens[2], message_token_estimate(stub));
    assert!(s.message_tokens[2] < before);
    assert_eq!(s.compaction_generation, generation + 1);
    // The full text is on disk behind the ref in the stub.
    let r = stub
        .content
        .split_whitespace()
        .find_map(|w| w.strip_prefix("spill:").map(|_| w))
        .unwrap()
        .trim_matches(|c| c == '"' || c == ',' || c == '.');
    let (full, _) = hq_tools::spill::read(vault.path(), r, 0, 1_000_000).unwrap();
    assert!(full.contains("fetched page text"));
}

#[test]
fn only_tool_results_change() {
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    // A user and a system message that carry a tool_call_id, and an assistant call id: none of
    // them is a tool result.
    let mut user = msg(MessageRole::User, &big());
    user.tool_call_id = Some("u1".into());
    let mut system = msg(MessageRole::System, &big());
    system.tool_call_id = Some("s1".into());
    s.push_message(user);
    s.push_message(system);
    s.push_message(call("a1", "web_fetch"));
    s.push_message(msg(
        MessageRole::User,
        "[CONTEXT SUMMARY - 4 earlier messages]",
    ));
    let before: Vec<String> = s.messages.iter().map(|m| m.content.clone()).collect();
    let calls_before = s.messages[2].tool_calls[0].id.clone();
    let n = s.messages.len();
    let reply = s.drop_tool_output(&json!({"ids": ["u1", "s1", "a1"]}), n);

    assert!(reply.starts_with("Dropped 0 result(s)"), "{reply}");
    let after: Vec<String> = s.messages.iter().map(|m| m.content.clone()).collect();
    assert_eq!(before, after);
    assert_eq!(s.messages[2].tool_calls[0].id, calls_before);
    assert_eq!(spilled_files(vault.path()), 0);
}

#[test]
fn dropping_changes_no_taint_and_no_owner_text() {
    // Nothing that decides taint, approvals or provenance reads message text: the tracker is
    // marked when a tool returns, and `previous_owner_message` looks at user messages only.
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    let taint = crate::governance::TaintTracker::new();
    s.set_taint(taint.clone());
    with_history(&mut s);
    taint.mark("web_fetch");
    let owner = s.previous_owner_message();
    let n = s.messages.len();
    s.drop_tool_output(&json!({"ids": ["c1"]}), n);
    assert!(taint.is_tainted(), "a dropped result stays counted as read");
    assert_eq!(s.previous_owner_message(), owner);
    // And the other direction: a clean session is not made tainted by dropping.
    let mut clean = session(Some(vault.path()), true, true);
    let t2 = crate::governance::TaintTracker::new();
    clean.set_taint(t2.clone());
    with_history(&mut clean);
    let n = clean.messages.len();
    clean.drop_tool_output(&json!({"ids": ["c1"]}), n);
    assert!(!t2.is_tainted());
}

#[test]
fn nothing_is_dropped_without_a_vault_a_read_tool_or_the_switch() {
    let vault = tempfile::tempdir().unwrap();
    for (s, why) in [
        (session(None, true, true), "cannot keep"),
        (
            session(Some(vault.path()), false, true),
            "no tool_output_read",
        ),
        (session(Some(vault.path()), true, false), "cannot keep"),
    ] {
        let mut s = s;
        with_history(&mut s);
        let n = s.messages.len();
        let reply = s.drop_tool_output(&json!({"ids": ["c1"]}), n);
        assert!(
            reply.starts_with("Nothing dropped") && reply.contains(why),
            "{reply}"
        );
        assert_eq!(s.messages[2].content, big());
    }
    assert_eq!(spilled_files(vault.path()), 0);
}

#[test]
fn a_failed_spill_write_drops_nothing() {
    // The vault path is a file, so the spill directory cannot be made.
    let dir = tempfile::tempdir().unwrap();
    let not_a_dir = dir.path().join("file");
    std::fs::write(&not_a_dir, "x").unwrap();
    let mut s = session(Some(&not_a_dir), true, true);
    with_history(&mut s);
    let (generation, tokens) = (s.compaction_generation, s.message_tokens.clone());
    let n = s.messages.len();
    let reply = s.drop_tool_output(&json!({"ids": ["c1"]}), n);
    assert!(reply.starts_with("Dropped 0 result(s)"), "{reply}");
    assert!(reply.contains("could not be kept"), "{reply}");
    assert_eq!(s.messages[2].content, big());
    assert_eq!(s.compaction_generation, generation);
    assert_eq!(s.message_tokens, tokens);
}

#[test]
fn this_steps_results_and_stubs_are_not_dropped_or_spilled_again() {
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    with_history(&mut s);
    // The step in flight: its call and result are at or after `step_start`.
    s.push_message(call("c2", "web_fetch"));
    let step_start = s.messages.len();
    s.push_message(result("c2", &big()));
    let reply = s.drop_tool_output(&json!({"ids": ["c2"]}), step_start);
    assert!(reply.contains("not seen this result yet"), "{reply}");
    assert_eq!(s.messages[step_start].content, big());

    // A result that is already a stub is not written out a second time.
    let first = s.drop_tool_output(&json!({"ids": ["c1"]}), step_start);
    assert!(first.starts_with("Dropped 1"), "{first}");
    let files = spilled_files(vault.path());
    let stub = s.messages[2].content.clone();
    let again = s.drop_tool_output(&json!({"ids": ["c1"]}), step_start);
    assert!(again.contains("already dropped"), "{again}");
    assert_eq!(spilled_files(vault.path()), files);
    assert_eq!(s.messages[2].content, stub);
}

#[test]
fn no_ids_lists_what_can_be_dropped_with_the_call_ids() {
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    with_history(&mut s);
    let n = s.messages.len();
    let listing = s.drop_tool_output(&json!({}), n);
    assert!(listing.contains("c1, web_fetch"), "{listing}");
    s.drop_tool_output(&json!({"ids": ["c1"]}), n);
    let after = s.drop_tool_output(&json!({}), n);
    assert!(after.starts_with("No tool results"), "{after}");
}

#[tokio::test]
async fn the_schema_is_declared_the_same_on_every_request_or_not_at_all() {
    let vault = tempfile::tempdir().unwrap();
    let names = |r: &ChatRequest| r.tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>();

    let mut on = session(Some(vault.path()), true, true);
    let first = on.build_turn_request(true).await;
    assert!(names(&first).contains(&DROP_TOOL.to_string()));
    with_history(&mut on);
    let n = on.messages.len();
    on.drop_tool_output(&json!({"ids": ["c1"]}), n);
    let later = on.build_turn_request(true).await;
    assert_eq!(
        serde_json::to_string(&first.tools).unwrap(),
        serde_json::to_string(&later.tools).unwrap(),
        "the cached prefix does not change after a drop"
    );
    let def = definition();
    assert!(def.description.len() < 200, "{}", def.description);

    // Not offered: switched off (a sub-agent never turns it on), no vault, no read tool, or a
    // backend that runs its own tools.
    for s in [
        session(Some(vault.path()), true, false),
        session(None, true, true),
        session(Some(vault.path()), false, true),
    ] {
        assert!(!names(&s.build_turn_request(true).await).contains(&DROP_TOOL.to_string()));
    }
    assert!(!names(&on.build_turn_request(false).await).contains(&DROP_TOOL.to_string()));
}

#[test]
fn an_unattended_session_gets_the_tool_and_a_new_session_does_not_until_enabled() {
    // `session()` builds with `LiveUserTurn::unattended()` and the default config
    // (`is_live_user_turn: false`): an unattended turn is offered it like a chat.
    let vault = tempfile::tempdir().unwrap();
    let s = session(Some(vault.path()), true, true);
    assert!(!s.config.is_live_user_turn);
    assert!(s.offers_drop_tool(&s.tools.try_lock().unwrap()));
    // `AgentSession::new` leaves it off, which is what `AgentService` sub-agents keep.
    let mut sub = session(Some(vault.path()), true, false);
    sub.drop_tool_output = false;
    assert!(!sub.offers_drop_tool(&sub.tools.try_lock().unwrap()));
}

#[test]
fn a_drop_call_in_a_step_is_answered_by_process_tool_results() {
    let vault = tempfile::tempdir().unwrap();
    let mut s = session(Some(vault.path()), true, true);
    with_history(&mut s);
    let drop_call = ToolCall {
        id: "d1".into(),
        name: DROP_TOOL.into(),
        arguments: json!({"ids": ["c1", "f2"]}),
    };
    let fetch = ToolCall {
        id: "f2".into(),
        name: "web_fetch".into(),
        arguments: json!({}),
    };
    let mut step = call("d1", DROP_TOOL);
    step.tool_calls.push(fetch.clone());
    s.push_message(step);
    s.process_tool_results(
        &[drop_call, fetch],
        vec![(String::new(), None), (big(), None)],
    );
    assert!(s.messages[2].content.starts_with(STUB_PREFIX));
    let reply = &s.messages[s.messages.len() - 2];
    assert_eq!(reply.tool_call_id.as_deref(), Some("d1"));
    assert!(
        reply.content.contains("Dropped 1 result(s)"),
        "{}",
        reply.content
    );
    assert!(
        reply.content.contains("f2: not dropped"),
        "{}",
        reply.content
    );
    assert_eq!(
        s.messages.last().unwrap().content,
        big(),
        "this step's result is whole"
    );
}

fn stub_ref(s: &AgentSession) -> String {
    let stub = &s.messages[2].content;
    let start = stub.find("spill:").unwrap();
    stub[start..]
        .split([',', ' '])
        .next()
        .unwrap()
        .trim_end_matches('.')
        .to_string()
}

/// Drops `c1` in a session that had read `before`, reads `read` back (the stub's own ref when
/// `None`) through the governed tool, and returns the chat's taint afterwards.
async fn taint_after_read_back(before: Option<&str>, read: Option<&str>) -> Option<String> {
    let vault = tempfile::tempdir().unwrap();
    let guardian = ToolGuardian::with_default_mode(
        vec![std::env::current_dir().unwrap()],
        SecurityProfile::Guarded,
    );
    let taint = guardian.taint().clone();
    let registry =
        guardian.build_registry(vec![Box::new(Named(READ_TOOL))], LiveUserTurn::unattended());
    let mut s = AgentSession::new(Arc::new(NoProvider), registry, SessionConfig::default());
    s.set_vault_path(vault.path().to_path_buf());
    s.set_drop_tool_output(true);
    s.set_taint(taint.clone());
    with_history(&mut s);
    if let Some(source) = before {
        taint.mark(source);
    }
    let step_start = s.messages.len();
    s.drop_tool_output(&json!({"ids": ["c1"]}), step_start);
    let reference = read.map_or_else(|| stub_ref(&s), str::to_string);
    let tools = s.tools.lock().await;
    let tool = tools.get(READ_TOOL).unwrap();
    tool.execute("r", json!({"ref": reference})).await.unwrap();
    taint.source()
}

#[tokio::test]
async fn reading_back_dropped_output_keeps_the_taint_the_chat_had() {
    use crate::governance::SOFT_SOURCE;
    assert_eq!(taint_after_read_back(None, None).await, None);
    assert_eq!(
        taint_after_read_back(Some(SOFT_SOURCE), None)
            .await
            .as_deref(),
        Some(SOFT_SOURCE)
    );
}

#[tokio::test]
async fn any_other_spill_read_still_taints() {
    let other = Some("spill:other/web_fetch-1");
    assert_eq!(
        taint_after_read_back(None, other).await.as_deref(),
        Some(READ_TOOL)
    );
    // A soft chat turns hard on a spill it did not write.
    use crate::governance::SOFT_SOURCE;
    assert_eq!(
        taint_after_read_back(Some(SOFT_SOURCE), other)
            .await
            .as_deref(),
        Some(READ_TOOL)
    );
    assert_eq!(
        taint_after_read_back(Some("web_fetch"), None)
            .await
            .as_deref(),
        Some("web_fetch")
    );
}
