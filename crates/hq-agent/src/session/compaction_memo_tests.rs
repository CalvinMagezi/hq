//! Each "turn" here is a new session loading the same saved history, as a chat surface does.

use std::pin::Pin;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::MessageRole;
use hq_llm::provider::{ChatRequest, ChatResponse, LlmProvider, StreamChunk};
use tokio_stream::Stream;

use super::*;
use crate::governance::{LiveUserTurn, ToolGuardian};
use crate::session::SessionConfig;

/// Answers every request with a numbered summary, or fails while `down`.
#[derive(Default)]
struct Summarizer {
    /// The size of each request, in bytes of message text.
    asked: Mutex<Vec<usize>>,
    down: std::sync::atomic::AtomicBool,
}

impl Summarizer {
    fn calls(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl LlmProvider for Summarizer {
    fn name(&self) -> &str {
        "summarizer"
    }

    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse> {
        let mut asked = self.asked.lock().unwrap();
        asked.push(request.messages.iter().map(|m| m.content.len()).sum());
        anyhow::ensure!(
            !self.down.load(std::sync::atomic::Ordering::Relaxed),
            "unreachable"
        );
        Ok(ChatResponse {
            cut_short: false,
            message: said(
                MessageRole::Assistant,
                format!("summary number {}", asked.len()),
            ),
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            provider_cost_usd: None,
            model: "scripted".into(),
        })
    }

    async fn chat_stream(
        &self,
        _request: &ChatRequest,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>> {
        anyhow::bail!("whole answers only")
    }
}

fn said(role: MessageRole, content: String) -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role,
        content,
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

/// The size of a long message, in characters.
const LONG: usize = 20_000;

/// `n` saved messages of about `size` characters each, owner and HQ in turn.
fn chat(n: usize, size: usize) -> Vec<ChatMessage> {
    (0..n)
        .map(|i| {
            let role = if i % 2 == 0 {
                MessageRole::User
            } else {
                MessageRole::Assistant
            };
            said(role, format!("message {i}: {}", "word ".repeat(size / 5)))
        })
        .collect()
}

/// A long early part and then `n` short messages: over the threshold until the early part is
/// summarized.
fn long_then_short(n: usize) -> Vec<ChatMessage> {
    let mut saved = chat(8, LONG);
    saved.extend(chat(n, 100));
    saved
}

struct Turns {
    cache: Arc<CompactionCache>,
    provider: Arc<Summarizer>,
    model: &'static str,
    window: usize,
    vault: Option<std::path::PathBuf>,
}

impl Turns {
    fn new() -> Self {
        Self {
            cache: Arc::default(),
            provider: Arc::default(),
            model: "model-a",
            window: 40_000,
            vault: None,
        }
    }

    /// A new session holding `saved`, as `chat` (or as no chat).
    fn session(&self, chat: Option<&str>, saved: &[ChatMessage]) -> AgentSession {
        let registry = ToolGuardian::with_default_mode(
            vec![std::env::temp_dir()],
            hq_core::types::SecurityProfile::Standard,
        )
        .build_registry(Vec::new(), LiveUserTurn::unattended());
        let config = SessionConfig {
            model: self.model.into(),
            context_window: self.window,
            ..SessionConfig::default()
        };
        let mut session = AgentSession::new(self.provider.clone(), registry, config);
        if let Some(vault) = &self.vault {
            session.set_vault_path(vault.clone());
        }
        for m in saved {
            session.push_message(m.clone());
        }
        if let Some(chat) = chat {
            session.keep_compactions_in(self.cache.clone(), chat);
        }
        session
    }

    /// One message in `chat`: the history is loaded, the owner's words are added and room is made.
    /// Returns what the model would be sent.
    async fn turn(&self, chat: Option<&str>, saved: &[ChatMessage]) -> Vec<String> {
        let mut session = self.session(chat, saved);
        session.push_message(said(MessageRole::User, "and now?".into()));
        session.check_compaction(0).await;
        session.messages.iter().map(|m| m.content.clone()).collect()
    }
}

#[tokio::test]
async fn an_unchanged_prefix_is_summarized_once() {
    let turns = Turns::new();
    let mut sent = Vec::new();
    for n in [10, 12, 14, 16, 18] {
        sent.push(turns.turn(Some("c1"), &long_then_short(n)).await);
    }
    assert_eq!(turns.provider.calls(), 1, "{:?}", turns.provider.asked);
    for (turn, messages) in sent.iter().enumerate() {
        assert!(messages[0].contains("summary number 1"), "turn {turn}");
    }
    // The messages said since the summary are sent as they were, and the summary is the same
    // bytes each turn, so a provider's prompt cache keeps working.
    assert_eq!(sent[0][0], sent[4][0]);
    assert!(sent[4].len() > sent[0].len());
    assert_eq!(sent[4].last().unwrap(), "and now?");
}

/// The finding itself: with nothing kept, every message pays for the same summary again.
#[tokio::test]
async fn without_a_chat_every_message_is_summarized_again() {
    let turns = Turns::new();
    for n in [10, 12, 14] {
        turns.turn(None, &long_then_short(n)).await;
    }
    assert_eq!(turns.provider.calls(), 3);
    assert!(
        turns
            .provider
            .asked
            .lock()
            .unwrap()
            .iter()
            .all(|b| *b > 40_000)
    );
}

/// A first turn may carry a note beside the question and a retry none: the history is the same.
#[tokio::test]
async fn a_retry_of_the_same_history_reuses_the_summary() {
    let turns = Turns::new();
    let saved = long_then_short(12);
    let mut noted = turns.session(Some("c1"), &saved);
    noted.push_message(said(MessageRole::User, "a turn note".into()));
    noted.push_message(said(MessageRole::User, "and now?".into()));
    noted.check_compaction(0).await;
    turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 1);
}

#[tokio::test]
async fn a_short_chat_is_left_as_it_is_and_costs_nothing() {
    let turns = Turns::new();
    let saved = chat(20, 100);
    let sent = turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 0);
    assert_eq!(sent.len(), 21);
    assert!(turns.cache.lock().is_empty());
}

#[tokio::test]
async fn a_message_changed_or_removed_is_never_answered_from_the_old_summary() {
    let saved = long_then_short(12);
    let mut edited = saved.clone();
    edited[3].content.push_str(" and one more thing");
    let mut removed = saved.clone();
    removed.remove(2);
    for changed in [edited, removed] {
        let turns = Turns::new();
        turns.turn(Some("c1"), &saved).await;
        let sent = turns.turn(Some("c1"), &changed).await;
        assert_eq!(turns.provider.calls(), 2);
        assert!(sent[0].contains("summary number 2"));
        assert!(!sent.iter().any(|m| m.contains("summary number 1")));
    }
}

#[tokio::test]
async fn a_summary_stays_in_its_chat_and_with_its_model() {
    let mut turns = Turns::new();
    let saved = long_then_short(12);
    turns.turn(Some("c1"), &saved).await;
    let other = turns.turn(Some("c2"), &saved).await;
    assert!(other[0].contains("summary number 2"));
    turns.model = "model-b";
    let sent = turns.turn(Some("c1"), &saved).await;
    assert!(sent[0].contains("summary number 3"));
}

#[tokio::test]
async fn only_what_is_new_is_summarized_when_the_chat_fills_up_again() {
    let turns = Turns::new();
    let mut saved = long_then_short(12);
    turns.turn(Some("c1"), &saved).await;
    saved.extend(chat(8, LONG));
    saved.extend(chat(10, 100));
    let sent = turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 2);
    let asked = turns.provider.asked.lock().unwrap().clone();
    assert!(
        asked[1] < asked[0] * 3 / 2,
        "the first part was not sent again: {asked:?}"
    );
    assert!(sent[0].contains("summary number 1"));
    assert!(sent[1].contains("summary number 2"));
    // Both are there for the message after that.
    let later = turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 2);
    assert_eq!(later[..2], sent[..2]);
}

#[tokio::test]
async fn a_failed_summary_is_asked_for_again() {
    let turns = Turns::new();
    let saved = long_then_short(12);
    turns
        .provider
        .down
        .store(true, std::sync::atomic::Ordering::Relaxed);
    turns.turn(Some("c1"), &saved).await;
    assert!(turns.cache.lock().is_empty());
    turns
        .provider
        .down
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let sent = turns.turn(Some("c1"), &saved).await;
    assert!(sent[0].contains("summary number 2"));
}

/// A service that says "too long" compacts whatever the threshold says. What was kept is used
/// first, and what was said since is still summarized, so the retry is no bigger than before.
#[tokio::test]
async fn an_overflow_uses_what_was_kept_and_summarizes_the_rest() {
    let turns = Turns::new();
    let mut saved = long_then_short(10);
    turns.turn(Some("c1"), &saved).await;
    saved.extend(chat(10, 5_000));
    saved.extend(chat(10, 100));
    let mut session = turns.session(Some("c1"), &saved);
    session.compact().await;
    assert_eq!(turns.provider.calls(), 2);
    assert!(turns.provider.asked.lock().unwrap()[1] < 70_000);
    assert!(session.messages[0].content.contains("summary number 1"));
    assert!(session.messages[1].content.contains("summary number 2"));
    assert_eq!(session.messages.len(), 2 + KEEP_RECENT);
}

#[tokio::test]
async fn a_stack_of_summaries_is_written_over_as_one() {
    let mut turns = Turns::new();
    // A quarter of this window's threshold holds one summary and not two.
    turns.window = 16_000;
    let mut saved = long_then_short(10);
    turns.turn(Some("c1"), &saved).await;
    saved.extend(chat(8, LONG));
    saved.extend(chat(10, 100));
    turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 2);
    // The two together were not kept, so the next message writes one over all of it.
    let sent = turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 3);
    assert!(sent[0].contains("summary number 3"));
    assert!(!sent[1].contains("[CONTEXT SUMMARY"));
    // And that one is kept.
    turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 3);
}

#[tokio::test]
async fn the_least_used_chat_is_dropped_and_simply_summarized_again() {
    let turns = Turns::new();
    let saved = long_then_short(10);
    for n in 0..=MAX_CHATS {
        turns.turn(Some(&format!("c{n}")), &saved).await;
    }
    assert_eq!(turns.cache.lock().len(), MAX_CHATS);
    let calls = turns.provider.calls();
    turns.turn(Some(&format!("c{MAX_CHATS}")), &saved).await;
    assert_eq!(turns.provider.calls(), calls);
    turns.turn(Some("c0"), &saved).await;
    assert_eq!(turns.provider.calls(), calls + 1);
}

#[tokio::test]
async fn an_old_summary_is_not_used() {
    let Some(long_ago) = Instant::now().checked_sub(MAX_AGE) else {
        // The machine has not been up for a day.
        return;
    };
    let turns = Turns::new();
    let saved = long_then_short(10);
    turns.turn(Some("c1"), &saved).await;
    turns.cache.lock()[0].segments[0].made = long_ago;
    turns.turn(Some("c1"), &saved).await;
    assert_eq!(turns.provider.calls(), 2);
}

/// The kept summary names a file with the full text, and reading it back must not look like
/// reading something unknown.
#[tokio::test]
async fn the_full_text_named_by_a_kept_summary_reads_back_as_clean() {
    let vault = tempfile::tempdir().unwrap();
    let mut turns = Turns::new();
    turns.vault = Some(vault.path().to_path_buf());
    let saved = long_then_short(10);
    turns.turn(Some("c1"), &saved).await;

    let mut session = turns.session(Some("c1"), &saved);
    let taint = crate::governance::TaintTracker::new();
    session.set_taint(taint.clone());
    session.check_compaction(0).await;
    assert_eq!(turns.provider.calls(), 1);
    let summary = &session.messages[0].content;
    let from = summary.find("spill:").unwrap();
    let reference = &summary[from..from + summary[from..].find(';').unwrap()];
    assert_eq!(taint.spill_was_soft(reference), Some(false));
    assert!(hq_tools::spill::read(vault.path(), reference, 0, 100).is_ok());
}
