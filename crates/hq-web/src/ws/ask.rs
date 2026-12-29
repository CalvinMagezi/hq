//! Chat turns that `hq_ask` starts: an external MCP client's question, run the
//! way a typed web message is, with the outcome written back to the ask row so
//! a later MCP request can collect it.

use super::{ChatTurn, ChatTurnSlot, SharedRecord, TurnRecord, spawn_supervised, thread_history};
use crate::WsState;
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use hq_core::frames::TurnStart;
use hq_core::types::PermissionPreset;
use hq_db::ask_requests as asks;
use hq_tools::ask::{AskMode, AskRunner, AskScope, AskStart};
use serde_json::json;
use std::sync::{Arc, Weak};

pub(super) const STOPPED_REASON: &str = "The reply was stopped in the chat before it finished.";
pub(super) use asks::PANIC_REASON;
const NO_ANSWER: &str = "No reply text was saved: HQ wrote none, or the chat was deleted or archived while it ran. Open the chat, if it still exists, to see what happened.";
pub(super) const MCP_EDIT_REASON: &str =
    "A question an MCP client asked cannot be edited or regenerated.";
const BUSY: &str =
    "a reply is still running in that thread. Wait for it, or pass a different thread_id";
/// An ask's reply gets this long, far less than a chat turn, so a handful of asks cannot hold turns open for hours.
pub(super) const ASK_TURN_TIMEOUT_SECS: u64 = 30 * 60;

/// What a reply may do, by ask mode. A read-only reply gets the same preset
/// `hq chat --permission-preset read-only` uses, and is not a live user turn,
/// which also keeps tools that reach the owner's external accounts out of it.
/// A full reply is exactly what a person typing in the web chat gets.
pub(super) fn policy(mode: AskMode) -> (Option<PermissionPreset>, bool) {
    match mode {
        AskMode::ReadOnly => (Some(PermissionPreset::ReadOnly), false),
        AskMode::Full => (None, true),
    }
}

/// Marks a [`ChatTurn`] as the answer to an ask.
/// What a tainted ask's denials name as the untrusted source.
pub(super) const UNTRUSTED_ASK_SOURCE: &str = "hq_ask (untrusted)";

#[derive(Clone)]
pub(super) struct AskTurn {
    pub(super) ask_id: String,
    pub(super) mode: AskMode,
    pub(super) scope: AskScope,
    pub(super) untrusted: bool,
    pub(super) model: Option<String>,
}

impl AskTurn {
    pub(super) fn permission_preset(&self) -> Option<PermissionPreset> {
        policy(self.mode).0
    }

    /// The source a tainted ask starts with, so it works under the untrusted-content policy.
    pub(super) fn untrusted_source(&self) -> Option<String> {
        self.untrusted.then(|| UNTRUSTED_ASK_SOURCE.to_string())
    }

    pub(super) fn is_live_user_turn(&self) -> bool {
        policy(self.mode).1
    }

    /// Every ask loses the tools that change HQ itself (`hq_core::self_management`): an asker must
    /// not rewrite HQ's settings, switch its model or update it.
    ///
    /// A read-only connector ask loses the handoff list and every tool a connector may call only
    /// once the owner approves it (`connector_confirm_tools()`): owner approval is off in ask
    /// turns, so otherwise a question would read terminal panes or host files the connector
    /// cannot read directly. A full-mode connector ask already waited for the owner's approval
    /// at the gateway, so it keeps what a web chat turn has.
    pub(super) fn denied_tool_prefixes(&self) -> Vec<String> {
        let handoff = || {
            hq_tools::ask::HANDOFF_ASK_DENIED_PREFIXES
                .iter()
                .map(|p| p.to_string())
        };
        let scoped: Vec<String> = match (self.scope, self.mode) {
            (AskScope::Handoff, _) => handoff().collect(),
            (AskScope::Connector, AskMode::ReadOnly) => handoff()
                .chain(
                    hq_mcp::gateway::connector_confirm_tools()
                        .iter()
                        .map(|t| t.to_string()),
                )
                .collect(),
            (AskScope::Connector, AskMode::Full) | (AskScope::Full, _) => Vec::new(),
        };
        scoped
            .into_iter()
            // Another program's question never passes work to a topic chat.
            .chain([hq_tools::send_to_topic::TOOL.to_string()])
            .chain(
                // An ask turn is not the owner typing: it loses every tool that changes HQ itself
                // (one table).
                hq_core::self_management::withheld_names(hq_core::self_management::Provenance::Ask)
                    .into_iter()
                    .map(String::from),
            )
            .collect()
    }
}

/// What the caller is told when a run did not complete. The run's own text can carry provider error bodies, so it is logged and not passed on.
pub(super) fn failure_reason(text: &str) -> String {
    tracing::warn!(detail = %text.trim().chars().take(500).collect::<String>(), "a reply did not complete");
    asks::INCOMPLETE_REASON.to_string()
}

pub(super) fn settle_failed(db: &hq_db::Database, ask_id: &str, reason: &str) {
    let settled =
        db.with_conn(|c| asks::settle(c, ask_id, asks::STATUS_FAILED, None, Some(reason)));
    if let Err(e) = settled {
        tracing::warn!(ask_id, "could not record a failed ask: {e}");
    }
}

/// Ends the ask when its reply finishes. The answer is the text of the saved
/// assistant message, which never holds tool arguments or results: those live
/// in the message's meta.
pub(super) fn settle_finished(
    db: &hq_db::Database,
    ask_id: &str,
    saved: Option<&hq_db::chat::ChatMessage>,
    failure: Option<&str>,
) {
    let answer = match (failure, saved) {
        (Some(reason), _) => return settle_failed(db, ask_id, reason),
        (None, Some(m)) if !m.content.trim().is_empty() => m,
        (None, _) => return settle_failed(db, ask_id, NO_ANSWER),
    };
    let settled = db.with_conn(|c| {
        asks::settle(
            c,
            ask_id,
            asks::STATUS_ANSWERED,
            Some((&answer.content, &answer.message_id)),
            None,
        )
    });
    if let Err(e) = settled {
        tracing::warn!(ask_id, "could not record an answered ask: {e}");
    }
}

/// Posts the question as a user message and starts HQ's reply. Any error means
/// nothing was posted and no reply runs.
/// A reply's own cap, which can only be lower than the owner's.
fn with_budget(
    config: Arc<hq_core::config::HqConfig>,
    budget_usd: Option<f64>,
) -> Arc<hq_core::config::HqConfig> {
    let Some(budget) = budget_usd else {
        return config;
    };
    let mut changed = (*config).clone();
    changed.budget.session_cap_usd = Some(
        changed
            .budget
            .session_cap_usd
            .map_or(budget, |own| own.min(budget)),
    );
    Arc::new(changed)
}

async fn start_ask_turn(state: &Arc<WsState>, req: &AskStart<'_>) -> Result<String> {
    let mut turns = state.active_chat_turns.write().await;
    if turns.contains_key(req.thread_id) {
        bail!(BUSY);
    }
    let config = hq_core::config::HqConfig::load_cached()
        .ok()
        .map(Arc::new)
        .or_else(|| state.hq_config.clone())
        .ok_or_else(|| anyhow!("HQ's config could not be read"))?;
    let config = with_budget(config, req.budget_usd);
    let history = thread_history(&state.db, req.thread_id, &config.context_fold);
    let meta = json!({"source": {
        "kind": "mcp",
        "caller": req.caller,
        "scope": req.scope.as_str(),
        "mode": req.mode.as_str(),
        "ask_id": req.ask_id,
    }});
    let message = state.db.with_conn(|c| {
        hq_db::chat::add_message_with_meta(c, req.thread_id, "user", req.question, Some(&meta))
    })?;
    let saved = hq_db::chat::StoredMessage {
        message,
        meta: Some(meta),
        recorded_via: None,
        marks: Default::default(),
    };
    state.broadcast(
        &TurnStart {
            thread_id: Some(req.thread_id.to_string()),
            user_message: serde_json::json!(saved),
            ..Default::default()
        }
        .wire(),
    );

    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
    super::journal::keep(state, req.thread_id, &record);
    let turn = ChatTurn {
        db: state.db.clone(),
        tx: state.tx.clone(),
        turns: state.active_chat_turns.clone(),
        tid: Some(req.thread_id.to_string()),
        record: record.clone(),
        ask: Some(AskTurn {
            ask_id: req.ask_id.to_string(),
            mode: req.mode,
            scope: req.scope,
            untrusted: req.untrusted,
            model: req.model.map(str::to_string),
        }),
        spoken: None,
        offer: None,
        device: None,
        secret_requests: state.secret_requests.clone(),
    };
    let abort = spawn_supervised(turn, config, req.question.to_string(), history, Vec::new());
    turns.insert(
        req.thread_id.to_string(),
        ChatTurnSlot {
            abort,
            record,
            ask_id: Some(req.ask_id.to_string()),
        },
    );
    Ok(format!("turn-{}", uuid::Uuid::new_v4().simple()))
}

/// The MCP client that asked a stored user message, from its meta.
pub(super) use hq_agent::fold::mcp_caller;

/// Whether editing or regenerating from `message_id` would touch a question an MCP client asked:
/// that message or a later one is MCP-sourced, or the user message it answers is.
pub(super) fn replaces_mcp_question(
    db: &hq_db::Database,
    thread_id: &str,
    message_id: &str,
) -> bool {
    let Ok(messages) = db.with_conn(|c| hq_db::chat::get_messages_page(c, thread_id, 5000, None))
    else {
        return true;
    };
    let Some(at) = messages
        .iter()
        .position(|m| m.message.message_id == message_id)
    else {
        return false;
    };
    let from_mcp = |m: &hq_db::chat::StoredMessage| {
        m.message.role == "user" && mcp_caller(m.meta.as_ref()).is_some()
    };
    let answers_one = messages[..at]
        .iter()
        .rev()
        .find(|m| m.message.role == "user")
        .is_some_and(from_mcp);
    messages[at..].iter().any(from_mcp) || answers_one
}

/// Fails the asks a previous process left pending. At startup no reply is
/// running, so each of them belongs to a turn that died with that process.
pub(crate) fn reconcile_asks_after_restart(db: &hq_db::Database) -> usize {
    db.with_conn(|c| asks::fail_all_pending(c, asks::RESTART_REASON))
        .unwrap_or_else(|e| {
            tracing::warn!("could not fail the asks left pending by the last run: {e}");
            0
        })
}

/// The seam `hq_ask` uses to reach this server's chat. It holds the state
/// weakly: the tool registry outlives nothing it needs to keep alive.
pub(crate) struct WebAskRunner {
    state: Weak<WsState>,
}

impl WebAskRunner {
    pub(crate) fn new(state: &Arc<WsState>) -> Self {
        Self {
            state: Arc::downgrade(state),
        }
    }
}

#[async_trait]
impl AskRunner for WebAskRunner {
    async fn start(&self, req: &AskStart<'_>) -> Result<String> {
        let state = self
            .state
            .upgrade()
            .ok_or_else(|| anyhow!("the HQ web server is shutting down"))?;
        start_ask_turn(&state, req).await
    }

    async fn turn_active(&self, thread_id: &str) -> bool {
        match self.state.upgrade() {
            Some(state) => state.active_chat_turns.read().await.contains_key(thread_id),
            None => false,
        }
    }

    async fn stop(&self, thread_id: &str) {
        if let Some(state) = self.state.upgrade() {
            super::stop_chat_turn(&state, thread_id).await;
        }
    }

    async fn steer(&self, thread_id: &str, message: &str) -> bool {
        let Some(state) = self.state.upgrade() else {
            return false;
        };
        let turns = state.active_chat_turns.read().await;
        let Some(slot) = turns.get(thread_id) else {
            return false;
        };
        super::steer::inject(&slot.record, message.to_string());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::SessionEvent;
    use hq_tools::ask::{RunnerCell, create_ask_tools_with};
    use serde_json::Value;
    use std::sync::OnceLock;
    use std::time::Duration;

    fn state() -> Arc<WsState> {
        let vault = std::env::temp_dir().join(format!("hq-ask-test-{}", uuid::Uuid::new_v4()));
        let mut state = WsState::new(vault, None);
        // Pinned, so the tests do not depend on a readable config file in the environment.
        state.hq_config = Some(Arc::new(hq_core::config::HqConfig::default()));
        Arc::new(state)
    }

    fn open_ask(state: &WsState, external: Option<&str>) -> asks::AskRow {
        state
            .db
            .with_conn(|c| {
                asks::open(
                    c,
                    &asks::NewAsk {
                        thread: asks::ThreadTarget::New { title: "q" },
                        external_id: external,
                        scope: "full",
                        mode: "read_only",
                        caller: "claude-code",
                        fingerprint: "f",
                    },
                )
            })
            .unwrap()
            .row
    }

    fn turn_for(
        state: &WsState,
        ask: &asks::AskRow,
        mode: AskMode,
        record: SharedRecord,
    ) -> ChatTurn {
        ChatTurn {
            db: state.db.clone(),
            tx: state.tx.clone(),
            turns: state.active_chat_turns.clone(),
            tid: Some(ask.thread_id.clone()),
            record,
            ask: Some(AskTurn {
                ask_id: ask.ask_id.clone(),
                mode,
                scope: AskScope::Full,
                untrusted: false,
                model: None,
            }),
            spoken: None,
            offer: None,
            device: None,
            secret_requests: state.secret_requests.clone(),
        }
    }

    async fn a_task_id() -> tokio::task::Id {
        tokio::spawn(async {}).id()
    }

    fn fetch(state: &WsState, ask: &asks::AskRow) -> asks::AskRow {
        state
            .db
            .with_conn(|c| asks::get(c, &ask.ask_id))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_read_only_connector_ask_loses_the_tools_a_connector_needs_approval_for() {
        let turn = |scope, mode| AskTurn {
            ask_id: "a".into(),
            mode,
            scope,
            untrusted: false,
            model: None,
        };
        let denied = turn(AskScope::Connector, AskMode::ReadOnly).denied_tool_prefixes();
        let blocks = |tool: &str| denied.iter().any(|p| tool.starts_with(p.as_str()));
        for tool in [
            "host_read",
            "host_lockdown",
            "convert_to_markdown",
            "ocr_extract_text",
            "read_file",
            "grep",
            "find_files",
            "list_dir",
            "git_diff",
            "google_workspace",
            "call_researcher",
            "config_edit",
        ] {
            assert!(blocks(tool), "{tool}");
        }
        assert!(!blocks("vault_read") && !blocks("vault_search"));
        // No ask, full or not, writes what HQ loads or runs later.
        let full = turn(AskScope::Connector, AskMode::Full).denied_tool_prefixes();
        for tool in ["skill_manage", "slash_command_manage", "watch_create"] {
            assert!(full.iter().any(|p| p == tool), "{tool}");
        }
        // The full key's read-only asks and an approved full connector ask are unchanged.
        for (scope, mode) in [
            (AskScope::Full, AskMode::ReadOnly),
            (AskScope::Connector, AskMode::Full),
        ] {
            assert_eq!(
                turn(scope, mode).denied_tool_prefixes(),
                std::iter::once(hq_tools::send_to_topic::TOOL)
                    .chain(hq_core::self_management::withheld_names(
                        hq_core::self_management::Provenance::Ask
                    ))
                    .map(String::from)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn an_untrusted_ask_starts_tainted_and_a_plain_one_does_not() {
        let turn = |untrusted| AskTurn {
            ask_id: "a".into(),
            mode: AskMode::Full,
            scope: AskScope::Full,
            untrusted,
            model: None,
        };
        assert_eq!(
            turn(true).untrusted_source().as_deref(),
            Some(UNTRUSTED_ASK_SOURCE)
        );
        assert_eq!(turn(false).untrusted_source(), None);
    }

    #[test]
    fn read_only_asks_get_the_read_only_preset_and_no_live_turn_while_full_asks_match_the_web() {
        assert_eq!(
            policy(AskMode::ReadOnly),
            (Some(PermissionPreset::ReadOnly), false)
        );
        assert_eq!(policy(AskMode::Full), (None, true));
        let read_only = AskTurn {
            ask_id: "a".into(),
            mode: AskMode::ReadOnly,
            scope: AskScope::Full,
            untrusted: false,
            model: None,
        };
        assert_eq!(
            read_only.permission_preset(),
            Some(PermissionPreset::ReadOnly)
        );
        assert!(!read_only.is_live_user_turn());
    }

    #[tokio::test]
    async fn the_answer_is_the_reply_text_and_carries_none_of_the_tool_work() {
        let state = state();
        let ask = open_ask(&state, None);
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        {
            let mut r = record.lock().unwrap();
            r.observe(&SessionEvent::ToolStart {
                tool_name: "vault_read".into(),
                tool_call_id: "c1".into(),
                arguments: json!({"path": "TOOL-ARGUMENT-MARKER"}),
            });
            r.observe(&SessionEvent::ToolEnd {
                tool_name: "vault_read".into(),
                tool_call_id: "c1".into(),
                result: "TOOL-OUTPUT-MARKER".into(),
            });
        }
        let turn = turn_for(&state, &ask, AskMode::ReadOnly, record);

        turn.finish("The final answer.", false, a_task_id().await, None)
            .await;

        let row = fetch(&state, &ask);
        assert_eq!(row.status, asks::STATUS_ANSWERED);
        assert_eq!(row.answer.as_deref(), Some("The final answer."));
        let everything = serde_json::to_string(&row).unwrap();
        assert!(
            !everything.contains("TOOL-OUTPUT-MARKER")
                && !everything.contains("TOOL-ARGUMENT-MARKER")
        );
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &ask.thread_id, 10, None))
            .unwrap();
        assert_eq!(
            row.answer_message_id.as_deref(),
            Some(saved[0].message.message_id.as_str())
        );
        assert!(
            saved[0].meta.as_ref().unwrap()["tool_steps"].is_array(),
            "the chat still shows the tool work"
        );
    }

    #[tokio::test]
    async fn a_run_that_did_not_complete_fails_the_ask_with_its_reason() {
        let state = state();
        let ask = open_ask(&state, None);
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        record
            .lock()
            .unwrap()
            .observe(&SessionEvent::TextDelta("half an ans".into()));
        let turn = turn_for(&state, &ask, AskMode::ReadOnly, record);

        turn.finish(
            "",
            true,
            a_task_id().await,
            Some("Session error: provider down"),
        )
        .await;

        let row = fetch(&state, &ask);
        assert_eq!(row.status, asks::STATUS_FAILED);
        assert_eq!(row.error.as_deref(), Some("Session error: provider down"));
        assert!(
            row.answer.is_none(),
            "a partial reply is not handed back as an answer"
        );
    }

    #[tokio::test]
    async fn a_reply_with_tools_but_no_text_fails_the_ask_instead_of_answering_with_nothing() {
        let state = state();
        let ask = open_ask(&state, None);
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        record.lock().unwrap().observe(&SessionEvent::ToolStart {
            tool_name: "vault_list".into(),
            tool_call_id: "c".into(),
            arguments: json!({}),
        });
        turn_for(&state, &ask, AskMode::ReadOnly, record)
            .finish("", false, a_task_id().await, None)
            .await;
        assert_eq!(fetch(&state, &ask).error.as_deref(), Some(NO_ANSWER));
    }

    #[tokio::test]
    async fn a_panicking_ask_turn_fails_the_ask() {
        let state = state();
        let ask = open_ask(&state, None);
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        let turn = turn_for(&state, &ask, AskMode::ReadOnly, record.clone());
        let task = tokio::spawn(async { panic!("boom") });
        state.active_chat_turns.write().await.insert(
            ask.thread_id.clone(),
            ChatTurnSlot {
                abort: task.abort_handle(),
                record,
                ask_id: Some(ask.ask_id.clone()),
            },
        );
        turn.supervise(task).await;
        assert_eq!(fetch(&state, &ask).error.as_deref(), Some(PANIC_REASON));
        assert!(state.active_chat_turns.read().await.is_empty());
    }

    #[tokio::test]
    async fn stopping_the_chat_fails_its_ask_and_a_late_finish_cannot_undo_that() {
        let state = state();
        let ask = open_ask(&state, None);
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        let task = tokio::spawn(std::future::pending::<()>());
        state.active_chat_turns.write().await.insert(
            ask.thread_id.clone(),
            ChatTurnSlot {
                abort: task.abort_handle(),
                record: record.clone(),
                ask_id: Some(ask.ask_id.clone()),
            },
        );

        super::super::stop_chat_turn(&state, &ask.thread_id).await;
        assert_eq!(fetch(&state, &ask).error.as_deref(), Some(STOPPED_REASON));

        let late = turn_for(&state, &ask, AskMode::ReadOnly, record);
        late.finish("too late", true, a_task_id().await, None).await;
        assert_eq!(fetch(&state, &ask).status, asks::STATUS_FAILED);
    }

    #[tokio::test]
    async fn the_question_lands_in_the_thread_as_a_user_turn_marked_with_its_caller() {
        let state = state();
        let ask = open_ask(&state, None);
        let mut rx = state.tx.subscribe();
        let runner = WebAskRunner::new(&state);

        let turn_id = runner
            .start(&AskStart {
                ask_id: &ask.ask_id,
                thread_id: &ask.thread_id,
                question: "What is on my plate?",
                mode: AskMode::ReadOnly,
                scope: AskScope::Full,
                untrusted: false,
                model: None,
                budget_usd: None,
                caller: "claude-code",
            })
            .await
            .unwrap();
        // The reply task has not been polled yet; stop it before it could reach a model.
        let slot = state
            .active_chat_turns
            .write()
            .await
            .remove(&ask.thread_id)
            .expect("a reply is registered");
        slot.abort.abort();

        assert!(turn_id.starts_with("turn-"));
        assert_eq!(slot.ask_id.as_deref(), Some(ask.ask_id.as_str()));
        let saved = state
            .db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &ask.thread_id, 10, None))
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            (
                saved[0].message.role.as_str(),
                saved[0].message.content.as_str()
            ),
            ("user", "What is on my plate?")
        );
        let source = &saved[0].meta.as_ref().unwrap()["source"];
        assert_eq!(
            (source["kind"].as_str(), source["caller"].as_str()),
            (Some("mcp"), Some("claude-code"))
        );
        assert_eq!(source["ask_id"], ask.ask_id.as_str());

        let frame: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(frame["type"], "turn_start");
        assert_eq!(
            frame["user_message"]["meta"]["source"]["caller"],
            "claude-code"
        );
        assert_eq!(
            frame["user_message"]["message_id"],
            saved[0].message.message_id.as_str()
        );
    }

    #[tokio::test]
    async fn a_thread_with_a_reply_running_refuses_the_ask_and_posts_nothing() {
        let state = state();
        let ask = open_ask(&state, None);
        let task = tokio::spawn(std::future::pending::<()>());
        let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::default()));
        state.active_chat_turns.write().await.insert(
            ask.thread_id.clone(),
            ChatTurnSlot {
                abort: task.abort_handle(),
                record,
                ask_id: None,
            },
        );
        let runner = WebAskRunner::new(&state);

        let err = runner
            .start(&AskStart {
                ask_id: &ask.ask_id,
                thread_id: &ask.thread_id,
                question: "q",
                mode: AskMode::ReadOnly,
                scope: AskScope::Full,
                untrusted: false,
                model: None,
                budget_usd: None,
                caller: "c",
            })
            .await
            .unwrap_err();

        assert!(err.to_string().contains("still running"), "{err}");
        assert!(
            state
                .db
                .with_conn(|c| hq_db::chat::get_messages(c, &ask.thread_id, 10))
                .unwrap()
                .is_empty()
        );
        assert!(runner.turn_active(&ask.thread_id).await);
    }

    #[tokio::test]
    async fn the_tool_and_the_web_runner_work_together_across_requests() {
        let state = state();
        let cell: RunnerCell = Arc::new(OnceLock::new());
        let runner: Arc<dyn AskRunner> = Arc::new(WebAskRunner::new(&state));
        cell.set(runner).ok();
        let db = Arc::new(state.db.clone());
        let mut tools = create_ask_tools_with(db, cell);
        let result_tool = tools.pop().unwrap();
        let ask_tool = tools.pop().unwrap();

        let first = ask_tool
            .execute(json!({"question": "Summarise today.", "external_id": "k1", "wait_secs": 0, "caller": "claude-code"}))
            .await
            .unwrap();
        assert_eq!(first["status"], "pending");
        let (ask_id, thread) = (
            first["ask_id"].as_str().unwrap(),
            first["thread_id"].as_str().unwrap(),
        );
        let again = ask_tool
            .execute(json!({"question": "Summarise today.", "external_id": "k1", "wait_secs": 0}))
            .await
            .unwrap();
        assert_eq!(
            (again["ask_id"].as_str(), again["status"].as_str()),
            (Some(ask_id), Some("pending"))
        );
        let user_turns = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, thread, 10))
            .unwrap();
        assert_eq!(user_turns.len(), 1, "the retry posted nothing");

        // The reply finishes on the server; a separate request collects it.
        let slot = state
            .active_chat_turns
            .write()
            .await
            .remove(thread)
            .expect("the reply is running");
        slot.abort.abort();
        let reply = state
            .db
            .with_conn(|c| hq_db::chat::add_message(c, thread, "assistant", "Three meetings."))
            .unwrap();
        settle_finished(&state.db, ask_id, Some(&reply), None);
        let got = result_tool
            .execute(json!({"ask_id": ask_id, "wait_secs": 1}))
            .await
            .unwrap();
        assert_eq!(
            (got["status"].as_str(), got["answer"].as_str()),
            (Some("answered"), Some("Three meetings."))
        );
    }

    #[tokio::test]
    async fn after_a_restart_a_pending_ask_resolves_to_failed_instead_of_hanging() {
        let state = state();
        let ask = open_ask(&state, None);
        state
            .db
            .with_conn(|c| asks::set_turn(c, &ask.ask_id, "turn-old"))
            .unwrap();
        assert_eq!(reconcile_asks_after_restart(&state.db), 1);
        let row = fetch(&state, &ask);
        assert_eq!(row.status, asks::STATUS_FAILED);
        assert_eq!(row.error.as_deref(), Some(asks::RESTART_REASON));

        // The same sweep through a result call that waits on a pending ask with no live turn.
        let other = open_ask(&state, None);
        state
            .db
            .with_conn(|c| asks::set_turn(c, &other.ask_id, "turn-old"))
            .unwrap();
        let cell: RunnerCell = Arc::new(OnceLock::new());
        let runner: Arc<dyn AskRunner> = Arc::new(WebAskRunner::new(&state));
        cell.set(runner).ok();
        let tool = create_ask_tools_with(Arc::new(state.db.clone()), cell)
            .pop()
            .unwrap();
        let got = tokio::time::timeout(
            Duration::from_secs(5),
            tool.execute(json!({"ask_id": other.ask_id, "wait_secs": 30})),
        )
        .await
        .expect("did not hang")
        .unwrap();
        assert_eq!(got["status"], "failed");
    }

    #[tokio::test]
    async fn a_session_driver_turn_is_refused_in_a_thread_a_read_only_ask_owns() {
        let state = state();
        let ask = open_ask(&state, None);
        let started = super::super::start_driver_turn(
            &state,
            &ask.thread_id,
            "p".into(),
            json!({"session_id": "s"}),
        )
        .await;
        assert_eq!(started, super::super::DriverStart::Refused);
        assert!(state.active_chat_turns.read().await.is_empty());
    }

    #[tokio::test]
    async fn a_read_only_ask_into_the_owners_chat_does_not_stop_hqs_own_replies_there() {
        let state = state();
        let main = state
            .db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
            .unwrap();
        let (typed, _) = mixed_thread(&state);
        for thread in [&main, &typed] {
            state
                .db
                .with_conn(|c| {
                    asks::open(
                        c,
                        &asks::NewAsk {
                            thread: asks::ThreadTarget::Existing(thread),
                            external_id: None,
                            scope: "full",
                            mode: "read_only",
                            caller: "claude-code",
                            fingerprint: thread,
                        },
                    )
                })
                .unwrap();
            assert!(
                !state
                    .db
                    .with_conn(|c| hq_db::ask_requests::thread_is_read_only_asks(c, thread))
                    .unwrap()
            );
            let started = super::super::start_driver_turn(
                &state,
                thread,
                "p".into(),
                json!({"session_id": "s"}),
            )
            .await;
            assert_ne!(started, super::super::DriverStart::Refused);
            state
                .active_chat_turns
                .write()
                .await
                .remove(thread.as_str());
        }
    }

    fn mcp_meta(caller: &str) -> serde_json::Value {
        json!({"source": {"kind": "mcp", "caller": caller}})
    }

    /// An MCP question, its reply, then a message the owner typed and its reply.
    fn mixed_thread(state: &WsState) -> (String, Vec<String>) {
        let thread = state
            .db
            .with_conn(|c| Ok(hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id))
            .unwrap();
        let add = |role: &str, text: &str, meta: Option<&serde_json::Value>| {
            state
                .db
                .with_conn(|c| hq_db::chat::add_message_with_meta(c, &thread, role, text, meta))
                .unwrap()
                .message_id
        };
        let ids = vec![
            add("user", "MCP QUESTION", Some(&mcp_meta("claude-code"))),
            add("assistant", "reply one", None),
            add("user", "owner words", None),
            add("assistant", "reply two", None),
        ];
        (thread, ids)
    }

    #[test]
    fn later_turns_see_an_mcp_question_marked_as_untrusted() {
        let state = state();
        let (thread, _) = mixed_thread(&state);
        let history =
            super::super::thread_history(&state.db, &thread, &Default::default()).messages;
        assert!(
            history[0]
                .content
                .starts_with("[Untrusted message from MCP client claude-code;"),
            "{}",
            history[0].content
        );
        assert!(history[0].content.ends_with("MCP QUESTION"));
        assert_eq!(
            history[2].content, "owner words",
            "the owner's own text is untouched"
        );
    }

    #[test]
    fn an_mcp_question_or_the_reply_to_it_cannot_be_edited_or_regenerated() {
        let state = state();
        let (thread, ids) = mixed_thread(&state);
        assert!(
            replaces_mcp_question(&state.db, &thread, &ids[0]),
            "edit the question"
        );
        assert!(
            replaces_mcp_question(&state.db, &thread, &ids[1]),
            "regenerate its reply"
        );
        assert!(
            replaces_mcp_question(&state.db, &thread, &ids[2]),
            "an edit that would delete it"
        );
        assert!(
            !replaces_mcp_question(&state.db, &thread, &ids[3]),
            "the owner's own reply is free"
        );
        assert!(
            !replaces_mcp_question(&state.db, &thread, "no-such"),
            "unknown ids are the old path's business"
        );
    }

    #[tokio::test]
    async fn the_server_refuses_to_edit_an_mcp_question_and_deletes_nothing() {
        let state = state();
        let (thread, ids) = mixed_thread(&state);
        let mut rx = state.tx.subscribe();

        super::super::handle_chat(
            &state,
            super::super::ChatRequest {
                text: "changed".into(),
                thread_id: Some(thread.clone()),
                files: Vec::new(),
                client_id: Some("local-1".into()),
                replace_from: Some(ids[0].clone()),
                source: None,
                device: None,
                via: "web",
                reply_to: None,
                off_record: false,
                topic: Default::default(),
                screen: None,
                shared: None,
                new_stream: false,
                talk: None,
                adds_to: None,
            },
        )
        .await;

        let ev: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(ev["type"], "chat_rejected");
        assert_eq!(ev["reason"], MCP_EDIT_REASON);
        let left = state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, &thread, 10))
            .unwrap();
        assert_eq!(left.len(), 4);
        assert!(state.active_chat_turns.read().await.is_empty());
    }
}
