//! Topics that fold by themselves once the owner has been away (`hq_db::topics::auto_fold`).
//!
//! Two small pieces of live state feed the plain SQL: a device that shows the chat marks it seen
//! (every presence frame), and a tick every few minutes folds what has been quiet long enough. The
//! tick does nothing while a device is showing the chat or a reply is streaming, so the list never
//! changes under someone reading it. Off unless Topics is on.

use std::sync::Arc;
use std::time::Duration;

use hq_agent::fold::{LlmSummarizer, Summarizer, topic_classify, topic_summary};
use hq_db::topics::{auto_fold, seen, settle, store};

use crate::WsState;

/// How often to look for quiet topics. An hour of idleness is the rule; five minutes of slack is
/// invisible next to it.
const TICK: Duration = Duration::from_secs(5 * 60);

/// A device says it is showing the chat: remember the owner has seen everything so far.
pub(crate) async fn note_presence(state: &Arc<WsState>, looking: bool) {
    if !looking || !crate::topics_api::enabled(state) {
        return;
    }
    let at = chrono::Utc::now();
    let marked = state
        .db_blocking(move |c| {
            let Some(main) = hq_db::chat::find_main_thread(c)? else {
                return Ok(());
            };
            seen::mark(c, &main.thread_id, at)
        })
        .await;
    if let Err(e) = marked {
        tracing::debug!("topics: could not mark the chat seen: {e:#}");
    }
}

/// One pass: write summaries for topics that went quiet, fold what has been quiet long enough,
/// settle what has been quiet for days, and tell every device if anything changed. Returns how many
/// folds and settles happened.
pub(crate) async fn tick(state: &Arc<WsState>) -> usize {
    tick_with(state, None).await
}

/// [`tick`] with the summary writer given (a test passes a fixed one; `None` builds the real model
/// client, and only when a topic is actually due).
pub(crate) async fn tick_with(state: &Arc<WsState>, summarizer: Option<&dyn Summarizer>) -> usize {
    if !crate::topics_api::enabled(state) {
        return 0;
    }
    let now = std::time::Instant::now();
    if state.reply_notices.is_looking(now) {
        return 0;
    }
    let Ok(Some(main)) = state.db.with_conn(hq_db::chat::find_main_thread) else {
        return 0;
    };
    if state
        .active_chat_turns
        .read()
        .await
        .contains_key(&main.thread_id)
    {
        return 0;
    }
    summarize(state, &main.thread_id, summarizer).await;
    classify(state, &main.thread_id, summarizer).await;
    let after_minutes = state
        .hq_config
        .as_ref()
        .map(|c| c.topics.fold_after_minutes)
        .unwrap_or(60);
    let after = chrono::Duration::minutes(i64::from(after_minutes.max(1)));
    let settle_days = state
        .hq_config
        .as_ref()
        .map(|c| c.topics.settle_after_days)
        .unwrap_or(7);
    let settle_after = chrono::Duration::days(i64::from(settle_days.max(1)));
    let thread = main.thread_id.clone();
    let done = state
        .db_blocking(move |c| {
            let now = chrono::Utc::now();
            // Settle first: a topic that has been quiet for days needs no card on its way out.
            let settled = settle::run(c, &thread, now, settle_after)?;
            let folded = auto_fold::run(c, &thread, now, after)?;
            let rev = store::rev(c)?;
            Ok((folded, settled, rev))
        })
        .await;
    match done {
        Ok((folded, settled, rev)) if !folded.is_empty() || !settled.is_empty() => {
            let ids: Vec<String> = folded
                .iter()
                .chain(settled.iter())
                .flat_map(|o| o.topics.iter().map(|t| t.id.clone()))
                .collect();
            crate::topics_api::broadcast_sync(state, &main.thread_id, rev, ids);
            tracing::info!(
                folded = folded.len(),
                settled = settled.len(),
                "topics: quiet topics folded or settled"
            );
            folded.len() + settled.len()
        }
        Ok(_) => 0,
        Err(e) => {
            tracing::warn!("topics: the quiet-topic pass failed: {e:#}");
            0
        }
    }
}

/// After a failed classifier call, how long before the next try (a provider that is down would
/// otherwise be called every pass).
const CLASSIFY_BACKOFF: Duration = Duration::from_secs(60 * 60);

static CLASSIFY_RETRY_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// Sorts loose chat into topics when the owner has switched `topics.classify` on. A failure waits
/// an hour; the batch is read again then, since nothing was marked as read.
async fn classify(state: &Arc<WsState>, thread_id: &str, summarizer: Option<&dyn Summarizer>) {
    let config = hq_core::config::HqConfig::load()
        .ok()
        .or_else(|| state.hq_config.as_deref().cloned());
    if !config.as_ref().is_some_and(|c| c.topics.classify) {
        return;
    }
    {
        let retry = CLASSIFY_RETRY_AT.lock().unwrap_or_else(|e| e.into_inner());
        if retry.is_some_and(|at| std::time::Instant::now() < at) {
            return;
        }
    }
    let built;
    let writer: &dyn Summarizer = match summarizer {
        Some(s) => s,
        None => {
            let fold = config.map(|c| c.context_fold).unwrap_or_default();
            built = LlmSummarizer::from_config(&fold);
            &built
        }
    };
    match topic_classify::classify(&state.db, thread_id, writer).await {
        Ok(out) if out.filed > 0 || out.offered.is_some() => {
            tracing::info!(
                filed = out.filed,
                offered = out.offered.is_some(),
                "topics: loose chat sorted"
            );
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!("topics: the classifier failed, trying again in an hour: {e:#}");
            *CLASSIFY_RETRY_AT.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(std::time::Instant::now() + CLASSIFY_BACKOFF);
        }
    }
}

/// Writes the summaries that are due (`topics.summaries`, on by default). A failure is logged and
/// the next pass tries again.
async fn summarize(state: &Arc<WsState>, thread_id: &str, summarizer: Option<&dyn Summarizer>) {
    let config = hq_core::config::HqConfig::load()
        .ok()
        .or_else(|| state.hq_config.as_deref().cloned());
    if config.as_ref().is_some_and(|c| !c.topics.summaries) {
        return;
    }
    let due = match topic_summary::due(&state.db, thread_id, chrono::Utc::now()) {
        Ok(d) if !d.is_empty() => d,
        Ok(_) => return,
        Err(e) => {
            tracing::debug!("topics: could not look for summaries to write: {e:#}");
            return;
        }
    };
    let built;
    let writer: &dyn Summarizer = match summarizer {
        Some(s) => s,
        None => {
            let fold = config.map(|c| c.context_fold).unwrap_or_default();
            built = LlmSummarizer::from_config(&fold);
            &built
        }
    };
    let written = topic_summary::write(&state.db, due, writer).await;
    if !written.is_empty() {
        tracing::info!(topics = written.len(), "topics: summaries written");
    }
}

/// Starts the background pass.
pub(crate) fn spawn(state: Arc<WsState>) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(TICK);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            tick(&state).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::topics::actions::{self, Ctx};
    use hq_db::topics::wire::Target;

    fn state() -> Arc<WsState> {
        let vault = std::env::temp_dir().join(format!("hq-topic-idle-{}", uuid::Uuid::new_v4()));
        Arc::new(WsState::new(vault, None))
    }

    /// A main chat from long ago with four messages in a topic that is not folded, and then the
    /// owner's own message after it.
    fn old_chat_with_a_topic(state: &WsState) {
        state
            .db
            .with_conn(|c| {
                let thread = hq_db::chat::main_thread(c)?.thread_id;
                let ids: Vec<String> = (0..5)
                    .map(|i| {
                        let role = if i == 4 { "user" } else { "assistant" };
                        let m = hq_db::chat::add_message(c, &thread, role, &format!("m{i}"))?;
                        c.execute(
                            "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                            rusqlite::params![
                                format!("2026-11-01T10:{i:02}:00+00:00"),
                                m.message_id
                            ],
                        )?;
                        Ok(m.message_id)
                    })
                    .collect::<anyhow::Result<_>>()?;
                let into = Target::New {
                    name: "Site".into(),
                };
                actions::fold(c, &ids[..1], &into, Ctx::owner(None))
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                // Undo would be the owner's call; here the first fold is simply dropped so the
                // topic has four loose-in-topic messages.
                c.execute("DELETE FROM topic_folds", [])?;
                let topic: String =
                    c.query_row("SELECT id FROM topics LIMIT 1", [], |r| r.get(0))?;
                for id in &ids[1..] {
                    hq_db::topics::filing::file(
                        c,
                        id,
                        &topic,
                        hq_db::topics::filing::Source::Composer,
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    fn folds(state: &WsState) -> i64 {
        state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM topic_folds WHERE undone_at IS NULL",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }

    #[tokio::test]
    async fn nothing_folds_while_topics_are_off() {
        let state = state();
        old_chat_with_a_topic(&state);
        assert_eq!(tick(&state).await, 0);
        assert_eq!(folds(&state), 0);
    }

    #[tokio::test]
    async fn a_quiet_topic_folds_when_topics_are_on_and_a_looking_device_stops_it() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        old_chat_with_a_topic(&state);
        state
            .reply_notices
            .presence("web-1", true, std::time::Instant::now());
        assert_eq!(tick(&state).await, 0, "someone is looking");
        state
            .reply_notices
            .presence("web-1", false, std::time::Instant::now());
        assert_eq!(tick(&state).await, 1);
        assert_eq!(folds(&state), 1);
        assert_eq!(tick(&state).await, 0, "already folded");
    }

    struct Fixed;

    #[async_trait::async_trait]
    impl Summarizer for Fixed {
        fn model(&self) -> String {
            "fixed".into()
        }
        async fn summarize(&self, _: &str, _: &str) -> anyhow::Result<String> {
            Ok("LINE: waiting on the quote\nThe quote is due Friday.".into())
        }
    }

    #[tokio::test]
    async fn a_quiet_topic_is_summarized_before_it_is_folded_and_its_card_shows_the_line() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        old_chat_with_a_topic(&state);
        // The topic's own activity clock is "now" in this fixture; age it so it counts as quiet.
        state
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE topics SET last_activity_at = ?1",
                    [(chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339()],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(tick_with(&state, Some(&Fixed)).await, 1);
        let line = state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let view = hq_db::topics::view::page(
                    c,
                    &main,
                    &hq_db::topics::view::Mode::Topics,
                    &hq_db::topics::view::Dir::Newest,
                    50,
                )?;
                Ok(view.items.into_iter().find_map(|i| match i {
                    hq_db::topics::wire::Item::Card { line, .. } => line,
                    _ => None,
                }))
            })
            .unwrap();
        assert_eq!(line.as_deref(), Some("waiting on the quote"));
    }

    #[tokio::test]
    async fn presence_marks_the_chat_seen_only_when_topics_are_on() {
        let state = state();
        let thread = state
            .db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
            .unwrap();
        note_presence(&state, true).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_none()
        );
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        note_presence(&state, false).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_none(),
            "a device that is not looking marks nothing"
        );
        note_presence(&state, true).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_topic_quiet_for_a_week_settles_and_tells_every_device() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        old_chat_with_a_topic(&state);
        state
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE topics SET last_activity_at = ?1",
                    [(chrono::Utc::now() - chrono::Duration::days(8)).to_rfc3339()],
                )?;
                Ok(())
            })
            .unwrap();
        let mut rx = state.tx.subscribe();
        assert_eq!(tick(&state).await, 1);
        let settled: i64 = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM topics WHERE state = 'settled'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(settled, 1);
        assert_eq!(
            folds(&state),
            0,
            "a topic that settles is not folded on its way out"
        );
        let frame: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(frame["type"], "topics:sync");
        assert_eq!(tick(&state).await, 0, "nothing left to do");
    }
}
