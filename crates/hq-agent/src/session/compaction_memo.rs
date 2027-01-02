//! The summaries a chat's compactions wrote, kept in memory for its next message.
//!
//! A chat turn rebuilds its history from the saved messages, so a history past the compaction
//! threshold would be summarized again on every message. A summary is kept under the chat it was
//! written in, with a fingerprint of exactly the messages it stands for, and is put back only when
//! a later turn starts with those same messages. An edit, an undo, a deletion, a fold or an
//! off-the-record stretch ending changes the fingerprint, and the messages are summarized afresh.
//!
//! Nothing is written to disk and this is not a second history: losing an entry (a restart, the
//! age limit, the size limit) costs one summary call.

use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hq_core::types::{ChatMessage, SessionEvent};
use tracing::warn;

use super::context::{KEEP_RECENT, summaries_end, summary_message};
use super::{AgentSession, estimate_token_count};

/// Chats kept at once. The least recently used one goes first.
const MAX_CHATS: usize = 16;
/// Summary text kept over all chats.
const MAX_BYTES: usize = 1_000_000;
/// A summary names the file holding the full text, which is deleted after
/// [`hq_tools::spill::SPILL_RETENTION_DAYS`], so it is not kept anywhere near that long.
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// The part of the compaction threshold that a stack of summaries may fill. Each is a little
/// longer than it need be beside one written over all of them, and they are never rewritten, so
/// past this the next turn writes that one.
const STACK_SHARE: usize = 4;

/// One summary, standing for the saved messages from where the one before it ends up to `upto`.
#[derive(Clone)]
struct Segment {
    upto: usize,
    /// Of the saved messages `[..upto]`.
    fingerprint: String,
    /// The message that took their place.
    message: String,
    /// The ref of their full text, if it was kept.
    spill: Option<String>,
    made: Instant,
}

struct Entry {
    chat: String,
    model: String,
    segments: Vec<Segment>,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.segments.iter().map(|s| s.message.len()).sum()
    }
}

/// Every chat's kept summaries, the most recently used last.
#[derive(Default)]
pub(crate) struct CompactionCache {
    entries: Mutex<Vec<Entry>>,
}

impl CompactionCache {
    /// The one the chat surfaces share, so the web and a relay serve the same main chat.
    pub(crate) fn global() -> Arc<Self> {
        static GLOBAL: LazyLock<Arc<CompactionCache>> = LazyLock::new(Arc::default);
        GLOBAL.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The summaries of `chat` that still stand for the start of a history with these
    /// `fingerprints`. The rest are forgotten.
    fn matching(&self, chat: &str, model: &str, fingerprints: &[String]) -> Vec<Segment> {
        let mut entries = self.lock();
        let Some(at) = entries
            .iter()
            .position(|e| e.chat == chat && e.model == model)
        else {
            return Vec::new();
        };
        let mut entry = entries.remove(at);
        let good = entry
            .segments
            .iter()
            .take_while(|s| {
                s.made.elapsed() < MAX_AGE
                    && s.upto
                        .checked_sub(1)
                        .and_then(|last| fingerprints.get(last))
                        == Some(&s.fingerprint)
            })
            .count();
        entry.segments.truncate(good);
        let segments = entry.segments.clone();
        if !segments.is_empty() {
            entries.push(entry);
        }
        segments
    }

    fn keep(&self, chat: &str, model: &str, segments: &[Segment]) {
        let mut entries = self.lock();
        entries.retain(|e| !(e.chat == chat && e.model == model));
        if segments.is_empty() {
            return;
        }
        entries.push(Entry {
            chat: chat.to_string(),
            model: model.to_string(),
            segments: segments.to_vec(),
        });
        while entries.len() > MAX_CHATS
            || entries.iter().map(Entry::bytes).sum::<usize>() > MAX_BYTES
        {
            entries.remove(0);
        }
    }
}

/// What one turn knows about the saved history it started from.
pub(super) struct ChatMemo {
    cache: Arc<CompactionCache>,
    chat: String,
    /// How many saved messages the turn started with.
    saved: usize,
    /// Of `[..=i]` for each saved message, taken while they are all still there.
    fingerprints: Vec<String>,
    /// The summaries now at the front of the session, oldest first.
    segments: Vec<Segment>,
    looked: bool,
}

impl ChatMemo {
    fn covered(&self) -> usize {
        self.segments.last().map_or(0, |s| s.upto)
    }
}

/// A fingerprint of each leading run of `messages`, or none if one cannot be read.
fn fingerprints(messages: &[ChatMessage]) -> Option<Vec<String>> {
    let mut before = String::new();
    messages
        .iter()
        .map(|m| {
            let bytes = serde_json::to_vec(&(&before, m)).ok()?;
            before = hq_core::approval_key::reader_sha256(&mut bytes.as_slice()).ok()?;
            Some(before.clone())
        })
        .collect()
}

impl AgentSession {
    /// Says the messages now in this session are `chat`'s saved history, oldest first, so what a
    /// compaction writes about them also serves that chat's next message. Call it once, after
    /// loading the history and before the prompt.
    pub fn keep_compactions_for(&mut self, chat: impl Into<String>) {
        self.keep_compactions_in(CompactionCache::global(), chat);
    }

    pub(crate) fn keep_compactions_in(
        &mut self,
        cache: Arc<CompactionCache>,
        chat: impl Into<String>,
    ) {
        self.chat_memo = (!self.messages.is_empty()).then(|| ChatMemo {
            cache,
            chat: chat.into(),
            saved: self.messages.len(),
            fingerprints: Vec::new(),
            segments: Vec::new(),
            looked: false,
        });
    }

    /// Takes the fingerprints and puts back what an earlier turn wrote about the start of this
    /// history, once per turn and only when something has to make room. No model call. True when
    /// it changed the messages.
    pub(super) fn reuse_compactions(&mut self) -> bool {
        let Some(memo) = self.chat_memo.as_mut().filter(|m| !m.looked) else {
            return false;
        };
        memo.looked = true;
        let Some(saved) = self
            .messages
            .get(..memo.saved)
            .filter(|saved| summaries_end(saved) == 0)
        else {
            self.chat_memo = None;
            return false;
        };
        let Some(prints) = fingerprints(saved) else {
            warn!("compaction: could not fingerprint the history, not keeping its summary");
            self.chat_memo = None;
            return false;
        };
        memo.fingerprints = prints;
        let mut segments = memo
            .cache
            .matching(&memo.chat, &self.config.model, &memo.fingerprints);
        // The newest messages stay as they are said, as after any compaction. One either way,
        // since a turn has a note beside its question or not.
        segments.retain(|s| s.upto + KEEP_RECENT <= self.messages.len() + 1);
        let covered = segments.last().map_or(0, |s| s.upto);
        if covered == 0 {
            return false;
        }
        memo.segments = segments.clone();

        let old_len = self.messages.len();
        self.messages.drain(..covered);
        self.message_tokens.drain(..covered);
        self.compaction_generation += 1;
        if let Some(handle) = self.preemptive_handle.take() {
            handle.abort();
        }
        for (i, segment) in segments.into_iter().enumerate() {
            // The full text is of messages this turn has in view, so reading it back is as clean
            // as the turn already is.
            if let (Some(taint), Some(spill)) = (&self.taint, &segment.spill) {
                taint.note_spill(spill);
            }
            self.insert_message(i, summary_message(segment.message));
        }
        self.emit(SessionEvent::Compaction {
            old_messages: old_len,
            new_messages: self.messages.len(),
        });
        tracing::info!(covered, "compacted with the summaries kept for this chat");
        true
    }

    /// Records that the `count` messages after the first `start` are now the summary at `start`.
    /// Kept only while every summarized message is a saved one: anything said during this turn
    /// will not be there in the same shape next time.
    pub(super) fn keep_compaction(&mut self, start: usize, count: usize, spill: Option<String>) {
        let Some(memo) = self.chat_memo.as_mut() else {
            return;
        };
        let upto = memo.covered() + count;
        let fingerprint = upto
            .checked_sub(1)
            .and_then(|last| memo.fingerprints.get(last));
        match (fingerprint, self.messages.get(start)) {
            (Some(fingerprint), Some(summary)) if start == memo.segments.len() => {
                memo.segments.push(Segment {
                    upto,
                    fingerprint: fingerprint.clone(),
                    message: summary.content.clone(),
                    spill,
                    made: Instant::now(),
                });
                let stack: usize = memo
                    .segments
                    .iter()
                    .map(|s| estimate_token_count(&s.message))
                    .sum();
                let limit = (self.config.context_window as f64 * self.config.compaction_threshold)
                    as usize
                    / STACK_SHARE;
                let keep = if memo.segments.len() > 1 && stack > limit {
                    &[][..]
                } else {
                    &memo.segments[..]
                };
                memo.cache.keep(&memo.chat, &self.config.model, keep);
            }
            _ => self.chat_memo = None,
        }
    }

    /// Stops keeping summaries for this turn: its messages no longer line up with the saved ones.
    pub(super) fn forget_compaction_place(&mut self) {
        self.chat_memo = None;
    }
}

#[cfg(test)]
#[path = "compaction_memo_tests.rs"]
mod tests;
