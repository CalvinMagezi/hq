//! Context window management: token estimation, compaction, preemptive summarization.

use hq_core::types::{ChatMessage, MessageRole, SessionEvent};
use hq_llm::provider::ChatRequest;
use tracing::{debug, info, warn};

use super::{AgentSession, PrecomputedSummary};

pub use hq_core::tokens::count_tokens_char_weighted as estimate_token_count;

/// Every compaction summary starts with this, so later compactions leave it in place.
const SUMMARY_PREFIX: &str = "[CONTEXT SUMMARY";

/// How many of the newest messages a compaction keeps as they are.
pub(super) const KEEP_RECENT: usize = 10;
/// Tool rounds a run makes before a summary is written ahead of need.
const PREEMPT_AFTER_STEPS: u32 = 3;

/// A compaction whose summary failed puts the (tool-pruned) messages back when they are at most
/// this many tokens, instead of dropping them.
const RESTORE_ON_FAILURE_TOKENS: usize = 8_000;

/// Room for the owner's own words beside a summary, in tokens, and how many of their newest
/// messages it is shared by.
const OWN_WORDS_TOKENS: usize = 2_000;
const OWN_WORDS_MESSAGES: usize = 3;

/// Characters of a tool call's arguments shown to the summarizer.
const TOOL_ARGS_CHARS: usize = 300;

fn is_summary(m: &ChatMessage) -> bool {
    m.role == MessageRole::User && m.content.starts_with(SUMMARY_PREFIX)
}

/// Where the messages after the leading summaries begin. Earlier summaries are never rewritten:
/// each compaction summarizes only what came after them, so detail is summarized once.
pub(super) fn summaries_end(messages: &[ChatMessage]) -> usize {
    messages.iter().take_while(|m| is_summary(m)).count()
}

/// The end of the range to compact, `messages[start..cut]`, keeping about the newest `keep`.
/// The cut never lands on a tool result, so a call and its results stay together. It moves back
/// first (keeping more), and forward only when moving back would leave nothing to compact.
fn compact_cut(messages: &[ChatMessage], start: usize, keep: usize) -> Option<usize> {
    let len = messages.len();
    if len <= start + keep {
        return None;
    }
    let ideal = len - keep;
    let at_result = |i: usize| {
        i < len
            && (messages[i].role == MessageRole::Tool
                || hq_core::types::is_context_meter_message(&messages[i]))
    };
    let mut back = ideal;
    while back > start && at_result(back) {
        back -= 1;
    }
    if back > start + 1 {
        return Some(back);
    }
    let mut forward = ideal;
    while forward < len && at_result(forward) {
        forward += 1;
    }
    (forward > start && forward < len).then_some(forward)
}

/// The messages as the summarizer reads them, tool calls and their arguments included.
fn render_for_summary(messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    for m in messages {
        if hq_core::types::is_context_meter_message(m) {
            continue;
        }
        let role = format!("{:?}", m.role).to_lowercase();
        out.push_str(&format!("[{role}] {}\n", m.content));
        for call in &m.tool_calls {
            let args = call.arguments.to_string();
            let args: String = args.chars().take(TOOL_ARGS_CHARS).collect();
            out.push_str(&format!("  -> called {}({args})\n", call.name));
        }
    }
    out
}

/// The owner's newest messages among `messages`, word for word, to stand under a summary of them.
/// In a long run the request itself is the oldest message, and a summary of it is a retelling:
/// "only the March ones" is exactly the kind of thing a retelling drops.
fn own_words(messages: &[ChatMessage]) -> String {
    let asked: Vec<&ChatMessage> = messages
        .iter()
        .filter(|m| m.role == MessageRole::User && !m.content.trim().is_empty())
        .filter(|m| !is_summary(m) && !hq_core::types::is_context_meter_message(m))
        .filter(|m| !m.content.starts_with("[HQ]"))
        .collect();
    let mut left = OWN_WORDS_TOKENS;
    let mut kept = Vec::new();
    for m in asked.iter().rev().take(OWN_WORDS_MESSAGES) {
        // What came with the words from elsewhere stays in the summary and the spilled text.
        let own = m.content.split(crate::context::trust::UNTRUSTED_HEADER);
        let own = own.map(str::trim).next().unwrap_or_default();
        if own.is_empty() || left == 0 {
            continue;
        }
        let own = hq_core::tokens::truncate_with_strategy(
            own,
            left,
            hq_core::tokens::TruncationStrategy::MiddleOut,
        );
        left = left.saturating_sub(estimate_token_count(&own));
        kept.push(own);
    }
    if kept.is_empty() {
        return String::new();
    }
    kept.reverse();
    format!(
        "\n\n## The newest requests in this part, word for word\n{}",
        kept.join("\n\n")
    )
}

/// The text of a summary call, or why there is none. An empty answer is a failed one: kept, it
/// would replace the messages with nothing.
fn written(response: anyhow::Result<hq_llm::provider::ChatResponse>) -> anyhow::Result<String> {
    let text = response?.message.content;
    anyhow::ensure!(!text.trim().is_empty(), "the summary came back empty");
    Ok(text)
}

/// Build a summary-request ChatRequest from a slice of messages.
fn build_summary_request(model: &str, messages: &[ChatMessage]) -> ChatRequest {
    let turns_count = messages.len();
    let history = render_for_summary(messages);
    let prompt = format!(
        "You are summarizing part of a conversation to preserve context after compaction. \
         Earlier summaries stay in place, so summarize only these messages. \
         Use this exact format:\n\n\
         ## Conversation Summary\n\
         **Turns summarized:** {turns_count}\n\n\
         ### User Goal\n\
         One sentence describing what the user is trying to accomplish.\n\n\
         ### What Was Done\n\
         - Bullet points of completed actions, decisions made (with the reason), and key outputs\n\
         - Keep exact file paths with line numbers, function names, commands, error text and config values\n\
         - Note any errors encountered and how they were resolved, and approaches that failed and why\n\n\
         ### Current State\n\
         What is the system/code/task state right now? What was the last thing discussed?\n\n\
         ### Pending / Next Steps\n\
         - What remains to be done, including everything the user asked for that is not done yet\n\
         - Any open questions or blockers\n\n\
         ### Key Context\n\
         - Important constraints, preferences, or decisions that must not be forgotten\n\
         - Specific values: model names, ports, paths, credentials references, versions\n\n\
         Keep the summary under 800 tokens. Every token should carry information. \
         No pleasantries or meta-commentary. Never copy secrets.\n\n\
         ---\n\n\
         Conversation to summarize:\n\n{history}",
    );
    ChatRequest {
        model: model.to_string(),
        messages: vec![ChatMessage {
            image_parts: Vec::new(),
            role: MessageRole::User,
            content: prompt,
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.0),
        max_tokens: Some(2000),
    }
}

pub(super) fn summary_message(content: String) -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role: MessageRole::User,
        content,
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

impl AgentSession {
    /// Estimate total tokens in the conversation (O(1) via cached per-message counts).
    pub(super) fn estimate_tokens(&self) -> usize {
        self.system_prompt_tokens
            + self.tool_schema_tokens
            + self.message_tokens.iter().sum::<usize>()
    }

    /// `hq_tools::spill::write`, remembering a spill made while the chat was clean so reading it
    /// back leaves it clean.
    pub(super) fn spill(
        &self,
        vault: &std::path::Path,
        label: &str,
        text: &str,
    ) -> anyhow::Result<String> {
        let reference = hq_tools::spill::write(vault, &self.session_id, label, text)?;
        if let Some(taint) = &self.taint {
            taint.note_spill(&reference);
        }
        Ok(reference)
    }

    /// Keeps the full text of messages about to leave live history, when this session knows its
    /// vault, and returns the note that points at it.
    /// The second value is the ref itself, when the text was kept.
    fn spill_note(&self, messages: &[ChatMessage]) -> (String, Option<String>) {
        let Some(vault) = &self.vault_path else {
            return Default::default();
        };
        match self.spill(vault, "compacted", &render_for_summary(messages)) {
            Ok(r) => (
                format!(" Full text kept as {r}; tool_output_read(\"{r}\") returns it."),
                Some(r),
            ),
            Err(e) => {
                debug!(error = %e, "compact: could not spill the compacted messages");
                Default::default()
            }
        }
    }

    /// Compact the message history when context is getting full.
    ///
    /// Keeps the newest messages and summarizes the ones between the earlier summaries and them,
    /// so an earlier summary is never summarized again. The cut never separates a tool call from
    /// its results. The compacted messages' full text is kept on disk (`hq_tools::spill`). If the
    /// summary call fails, small batches go back as they were; larger ones become a note that
    /// names where their full text is.
    ///
    /// In a chat, summaries an earlier turn wrote of the same messages are put back first, and
    /// only what they do not cover is summarized (`compaction_memo`).
    pub async fn compact(&mut self) {
        self.reuse_compactions();
        let start = summaries_end(&self.messages);
        let Some(mut cut) = compact_cut(&self.messages, start, KEEP_RECENT) else {
            return;
        };

        let precomputed = {
            let mut lock = self.precomputed.lock().await;
            lock.take()
        };
        let precomputed = precomputed.filter(|p| {
            p.generation == self.compaction_generation
                && p.start == start
                && p.covers_up_to > start
                && p.covers_up_to <= cut
        });

        let old_len = self.messages.len();
        if let Some(p) = &precomputed {
            cut = p.covers_up_to;
        }
        let mut older: Vec<ChatMessage> = self.messages.drain(start..cut).collect();
        self.message_tokens.drain(start..cut);
        self.compaction_generation += 1;
        // A summary still being written is of messages that have moved; the next one may start.
        if let Some(handle) = self.preemptive_handle.take() {
            handle.abort();
        }
        let own_words = own_words(&older);
        let (kept, spill) = self.spill_note(&older);
        let count = older.len();

        if let Some(summary) = precomputed {
            self.insert_message(
                start,
                summary_message(format!(
                    "{SUMMARY_PREFIX} - {} earlier messages compacted (preemptive).{kept}]\n{}{own_words}",
                    older.len(),
                    summary.text,
                )),
            );
            self.keep_compaction(start, count, spill);
            self.finish_compaction(old_len, "compacted via preemptive summary (instant)");
            return;
        }

        // Deterministic pre-pass (no LLM): shrink oversized tool-result
        // messages before reaching for a summarization call. Mirrors
        // `microcompact_result`'s per-call pass but runs a second, stricter
        // time at compaction, since these messages are leaving live history
        // either way and only their gist matters to a downstream summary.
        let pruned_tokens = crate::context::compactor::prune_tool_results(
            &mut older,
            crate::context::compactor::PRE_COMPACT_TOOL_RESULT_CAP,
        );
        // Same counting convention `prune_tool_results` itself used to decide
        // truncation points (`count_tokens_fast`), not `estimate_token_count`'s
        // heavier heuristic — mixing the two would make the skip-threshold
        // comparison below meaningless.
        let pruned_total: usize = older
            .iter()
            .map(|m| hq_core::tokens::count_tokens_fast(&m.content))
            .sum();
        if pruned_tokens > 0 {
            debug!(
                pruned_tokens,
                pruned_total, "compact: deterministic tool-result pruning pass"
            );
        }

        // Common case: one bloated tool output padded out an otherwise-small
        // batch. Once pruned, the batch is already smaller than a summary
        // would be — skip the LLM round-trip entirely and fold it back in
        // as-is.
        if pruned_total <= crate::context::compactor::DETERMINISTIC_SKIP_THRESHOLD {
            let joined = render_for_summary(&older);
            self.insert_message(
                start,
                summary_message(format!(
                    "{SUMMARY_PREFIX} - {} earlier messages compacted (deterministic, no LLM).{kept}]\n{}",
                    older.len(),
                    joined
                )),
            );
            self.keep_compaction(start, count, spill);
            self.finish_compaction(old_len, "compacted via deterministic pruning (no LLM call)");
            return;
        }

        let summary_request = build_summary_request(&self.config.model, &older);
        let ctx = self.session_context();
        let call = hq_llm::SESSION_CONTEXT.scope(ctx, self.provider.chat(&summary_request));
        let Some(summary) = super::stream::unless_cancelled(&self.cancel, call).await else {
            // Stopped mid-summary: the messages go back, so nothing is lost.
            for (i, m) in older.into_iter().enumerate() {
                self.insert_message(start + i, m);
            }
            return;
        };
        match written(summary) {
            Ok(summary) => {
                self.insert_message(
                    start,
                    summary_message(format!(
                        "{SUMMARY_PREFIX} - {} earlier messages compacted.{kept}]\n{summary}{own_words}",
                        older.len(),
                    )),
                );
                self.keep_compaction(start, count, spill);
                self.finish_compaction(old_len, "compacted via LLM summarization");
            }
            Err(e) if pruned_total <= RESTORE_ON_FAILURE_TOKENS => {
                // Pruning alone made room: put the messages back rather than lose them.
                for (i, m) in older.into_iter().enumerate() {
                    self.insert_message(start + i, m);
                }
                self.finish_compaction(
                    old_len,
                    "compaction summary failed; kept the pruned messages",
                );
                warn!(error = %e, "compaction summary failed, kept the messages with tool output pruned");
            }
            Err(e) => {
                let gist = hq_core::tokens::truncate_with_strategy(
                    &render_for_summary(&older),
                    crate::context::compactor::DETERMINISTIC_SKIP_THRESHOLD * 2,
                    hq_core::tokens::TruncationStrategy::MiddleOut,
                );
                self.insert_message(
                    start,
                    summary_message(format!(
                        "{SUMMARY_PREFIX} - {} earlier messages could not be summarized and are shown cut.{kept}]\n{gist}{own_words}",
                        older.len(),
                    )),
                );
                // A cut copy is not worth keeping: the next turn asks for the summary again.
                self.forget_compaction_place();
                self.finish_compaction(old_len, "compaction summary failed; kept a cut copy");
                warn!(error = %e, "compaction summary failed, kept a cut copy and the spilled full text");
            }
        }
    }

    fn finish_compaction(&mut self, old_len: usize, how: &'static str) {
        let new_len = self.messages.len();
        self.emit(SessionEvent::Compaction {
            old_messages: old_len,
            new_messages: new_len,
        });
        info!(old = old_len, new = new_len, "{how}");
    }

    /// Check if compaction or preemptive summarization is needed, and act. `steps` is how many
    /// tool rounds this run has made. Returns true if compaction was triggered.
    pub(super) async fn check_compaction(&mut self, steps: u32) -> bool {
        let estimated = self.estimate_tokens();
        let threshold =
            (self.config.context_window as f64 * self.config.compaction_threshold) as usize;
        let compacted = if estimated > threshold {
            info!(
                estimated_tokens = estimated,
                threshold, "compacting context"
            );
            // What an earlier turn summarized may be room enough.
            if !self.reuse_compactions() || self.estimate_tokens() > threshold {
                self.compact().await;
            }
            true
        } else {
            false
        };
        let estimated = self.estimate_tokens();

        // A summary written ahead is thrown away when the run ends, so only a run that is
        // already long asks for one. A chat reply of a step or two would pay for it each time.
        let stopped = self.cancel.load(std::sync::atomic::Ordering::Relaxed);
        if !stopped && self.preemptive_handle.is_none() && steps >= PREEMPT_AFTER_STEPS {
            let preemptive_threshold =
                (self.config.context_window as f64 * self.config.preemptive_threshold) as usize;
            if estimated > preemptive_threshold {
                self.spawn_preemptive_summarizer();
            }
        }

        compacted
    }

    /// Spawn a background task to precompute a summary for instant use at next compaction. It
    /// summarizes the same range `compact` would cut now; `compact` uses it only if no other
    /// compaction moved the messages in between.
    pub(super) fn spawn_preemptive_summarizer(&mut self) {
        let start = summaries_end(&self.messages);
        let Some(covers_up_to) = compact_cut(&self.messages, start, KEEP_RECENT) else {
            return;
        };
        if covers_up_to < start + 5 {
            return;
        }
        let snapshot: Vec<ChatMessage> = self.messages[start..covers_up_to].to_vec();
        let generation = self.compaction_generation;

        let provider = self.provider.clone();
        let model = self.config.model.clone();
        let precomputed = self.precomputed.clone();
        let sid = self.session_id.clone();
        let turn = self.tool_call_count as i64;
        let origin = self.ledger_origin();

        self.preemptive_handle = Some(tokio::spawn(async move {
            let request = build_summary_request(&model, &snapshot);
            let ctx = hq_llm::SessionContext {
                session_id: sid,
                turn_idx: turn,
                origin,
            };
            let summary = hq_llm::SESSION_CONTEXT
                .scope(ctx, provider.chat(&request))
                .await;
            match written(summary) {
                Ok(text) => {
                    let mut lock = precomputed.lock().await;
                    *lock = Some(PrecomputedSummary {
                        text,
                        start,
                        covers_up_to,
                        generation,
                    });
                    info!(covers_up_to, "preemptive summary ready");
                }
                Err(e) => {
                    warn!(error = %e, "preemptive summarization failed (will fall back to sync)");
                }
            }
        }));
    }

    /// Apply microcompact truncation to an oversized tool result.
    ///
    /// Delegates to `hq_core::microcompact::microcompact` for deduplication and head+tail, and
    /// keeps the full output on disk (`hq_tools::spill`) when the session knows its vault, so the
    /// agent can read what was cut.
    pub(super) fn microcompact_result(&self, tool_name: &str, result_text: String) -> String {
        use hq_core::microcompact::{MicrocompactStrategy, microcompact as canonical_microcompact};

        let mc = canonical_microcompact(&result_text);

        if mc.strategy == MicrocompactStrategy::PassThrough {
            return result_text;
        }

        debug!(
            tool = %tool_name,
            original_tokens = mc.original_tokens,
            compacted_tokens = mc.compacted_tokens,
            strategy = ?mc.strategy,
            "microcompact: truncated tool result"
        );

        let Some(vault) = &self.vault_path else {
            return mc.text;
        };
        match self.spill(vault, tool_name, &result_text) {
            Ok(r) => format!(
                "{}\n\n[Output cut to fit; the full {} tokens are kept as {r}. tool_output_read(\"{r}\") reads any part of it, and its `find` searches it.]",
                mc.text, mc.original_tokens
            ),
            Err(e) => {
                debug!(error = %e, "microcompact: could not spill the full output");
                mc.text
            }
        }
    }
}

#[cfg(test)]
mod meter_compaction_tests {
    use super::*;
    use hq_core::types::ToolCall;

    fn mk(role: MessageRole, content: &str) -> ChatMessage {
        ChatMessage {
            image_parts: Vec::new(),
            role,
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
        }
    }

    #[test]
    fn compact_cut_keeps_meter_attached_to_its_tool_batch_and_summary_skips_it() {
        let mut call = mk(MessageRole::Assistant, "");
        call.tool_calls.push(ToolCall {
            id: "t1".into(),
            name: "read".into(),
            arguments: serde_json::json!({}),
        });
        let mut res = mk(MessageRole::Tool, "file contents");
        res.tool_call_id = Some("t1".into());
        let meter = mk(
            MessageRole::User,
            "[meter] step 1 | context 4k of 200k tokens | 0.2 min",
        );

        let messages = vec![
            mk(MessageRole::User, "q0"),
            mk(MessageRole::Assistant, "a0"),
            call,
            res,
            meter,
            mk(MessageRole::Assistant, "a1"),
        ];

        // Ideal cut (6 - 2 = 4) lands on the meter; compact_cut backs up past meter and tool result to 2.
        let cut = compact_cut(&messages, 0, 2).expect("cut found");
        assert_eq!(cut, 2);

        let rendered = render_for_summary(&messages);
        assert!(
            !rendered.contains("[meter]"),
            "compaction summary input must omit meter lines"
        );
        assert!(rendered.contains("file contents"));
    }
}
