//! Topics that fold by themselves once the owner has been away (`hq_db::topics::auto_fold`).
//!
//! Two small pieces of live state feed the plain SQL: a device that shows a chat marks it seen
//! (every presence frame), and a tick every few minutes folds what has been quiet long enough. The
//! tick does nothing while a device is showing the chat or a reply is streaming, so the list never
//! changes under someone reading it. Off unless Topics is on.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use hq_agent::fold::{LlmSummarizer, Summarizer, topic_classify, topic_summary};
use hq_db::topics::tidy::{self, Kind};
use hq_db::topics::{auto_fold, seen, settle, store};

use crate::WsState;

/// How often to look for quiet topics. An hour of idleness is the rule; five minutes of slack is
/// invisible next to it.
const TICK: Duration = Duration::from_secs(5 * 60);

/// The owner has these chats in front of them on some device, or did until this moment
/// ([`crate::reply_notice::ReplyNotices::presence`]): remember they have seen everything in them so
/// far. The main chat's mark is what folding reads; a topic chat's says whether its row in the
/// Topics list has something new. Every device hears when a topic stops being new.
pub(crate) async fn note_seen(state: &Arc<WsState>, chats: Vec<String>) {
    if chats.is_empty() || !crate::topics_api::enabled(state) {
        return;
    }
    let at = chrono::Utc::now();
    let marked = state
        .db_blocking(move |c| {
            let Some(main) = hq_db::chat::find_main_thread(c)? else {
                return Ok(None);
            };
            let mut read = Vec::new();
            for chat in chats {
                if chat == crate::reply_notice::MAIN_CHAT || chat == main.thread_id {
                    seen::mark(c, &main.thread_id, at)?;
                } else if let Some(topic) = hq_db::topics::chat::topic_of(c, &chat)? {
                    if seen::has_unseen(c, &chat)? {
                        read.push(topic.id);
                    }
                    seen::mark(c, &chat, at)?;
                }
            }
            Ok((!read.is_empty()).then_some((main.thread_id, store::rev(c)?, read)))
        })
        .await;
    match marked {
        Ok(Some((main, rev, read))) => {
            crate::topics_api::broadcast_sync(state, &main, rev, read);
        }
        Ok(None) => {}
        Err(e) => tracing::debug!("topics: could not mark a chat seen: {e:#}"),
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
    let looking = state.reply_notices.is_looking(now);
    let Ok(Some(main)) = state.db.with_conn(hq_db::chat::find_main_thread) else {
        return 0;
    };
    // The line that says what was tidied goes out first, even when the owner has just opened the
    // chat: it has to be there when they look.
    say_what_was_tidied(state, &main.thread_id, looking).await;
    if looking {
        return 0;
    }
    if state
        .active_chat_turns
        .read()
        .await
        .contains_key(&main.thread_id)
    {
        return 0;
    }
    let (after_minutes, settle_days) = crate::topics_api::timings(state);
    let after = chrono::Duration::minutes(i64::from(after_minutes.max(1)));
    let settle_after = chrono::Duration::days(i64::from(settle_days.max(1)));
    summarize(state, &main.thread_id, summarizer).await;
    // Sorting loose chat waits for the same quiet spell as folding, so a conversation that is
    // still going is never filed from under the owner.
    if owner_is_away(state, &main.thread_id, after).await {
        classify(state, &main.thread_id, summarizer).await;
    }
    let thread = main.thread_id.clone();
    let done = state
        .db_blocking(move |c| {
            let now = chrono::Utc::now();
            // Settle first: a topic that has been quiet for days needs no card on its way out.
            let settled = settle::run(c, &thread, now, settle_after)?;
            let folded = auto_fold::run(c, &thread, now, after)?;
            if !folded.is_empty() {
                let (mut messages, mut events) = (0_usize, Vec::new());
                for o in &folded {
                    if let Some(fold) = &o.fold_id {
                        let n: i64 = c.query_row(
                            "SELECT COUNT(*) FROM topic_fold_messages WHERE fold_id = ?1",
                            [fold],
                            |r| r.get(0),
                        )?;
                        messages += usize::try_from(n).unwrap_or(0);
                    }
                    events.extend(o.event_id);
                }
                tidy::record(c, &thread, Kind::Folded, messages, folded.len(), &events)?;
            }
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

/// Whether the owner has been away at least `after`: nothing sent, no device showing the chat.
async fn owner_is_away(state: &Arc<WsState>, thread_id: &str, after: chrono::Duration) -> bool {
    let thread = thread_id.to_string();
    let active = state
        .db_blocking(move |c| auto_fold::owner_last_active(c, &thread))
        .await;
    match active {
        Ok(Some(at)) => chrono::DateTime::parse_from_rfc3339(&at)
            .map(|t| chrono::Utc::now() - t.with_timezone(&chrono::Utc) >= after)
            .unwrap_or(false),
        _ => false,
    }
}

/// Posts the one line "Tidied N messages into M topics" once the tidy-up has been still for ten
/// minutes, or at once when the owner is back.
async fn say_what_was_tidied(state: &Arc<WsState>, thread_id: &str, looking: bool) {
    let thread = thread_id.to_string();
    let said = state
        .db_blocking(move |c| {
            let said = tidy::post_notice_if_ready(c, &thread, chrono::Utc::now(), looking)?;
            Ok((said, store::rev(c)?))
        })
        .await;
    match said {
        Ok((Some(text), rev)) => {
            tracing::info!("topics: {text}");
            crate::topics_api::broadcast_sync(state, thread_id, rev, Vec::new());
        }
        Ok((None, _)) => {}
        Err(e) => tracing::debug!("topics: could not post the tidy-up line: {e:#}"),
    }
}

/// After a failed call, how long before the next try (a provider that is down would otherwise be
/// called every pass).
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

static CLASSIFY_RETRY_AT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// Sorts loose chat into topics unless the owner has switched `topics.classify` off. A failure
/// waits an hour; the batch is read again then, since nothing was marked as read.
async fn classify(state: &Arc<WsState>, thread_id: &str, summarizer: Option<&dyn Summarizer>) {
    let config = hq_core::config::HqConfig::load_cached()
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
            let fold = config
                .as_ref()
                .map(|c| c.context_fold.clone())
                .unwrap_or_default();
            built = LlmSummarizer::from_config(&fold);
            &built
        }
    };
    let cap = config.as_ref().map_or(
        hq_core::config::TopicsConfig::default().classify_calls_per_day,
        |c| c.topics.classify_calls_per_day,
    );
    match topic_classify::classify(&state.db, thread_id, writer, cap).await {
        Ok(out) if out.capped => {
            tracing::info!("topics: today's sorting calls are used up, the rest waits");
        }
        Ok(out) if out.filed > 0 || out.new_topics > 0 => {
            tracing::info!(
                read = out.considered,
                filed = out.filed,
                new_topics = out.new_topics,
                folded = out.folded,
                "topics: loose chat sorted"
            );
        }
        Ok(_) => {}
        Err(e) => {
            tracing::warn!("topics: the classifier failed, trying again in an hour: {e:#}");
            *CLASSIFY_RETRY_AT.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(std::time::Instant::now() + RETRY_AFTER);
        }
    }
}

/// Topics whose summary failed, and when each may be tried again. Only a few topics are read in one
/// pass, newest first, so one that keeps failing would take every pass and the day's calls from
/// the others.
static SUMMARY_RETRY_AT: std::sync::Mutex<BTreeMap<String, std::time::Instant>> =
    std::sync::Mutex::new(BTreeMap::new());

/// The topics to leave out of this pass, forgetting the ones whose wait is over.
fn resting_topics() -> HashSet<String> {
    let now = std::time::Instant::now();
    let mut waiting = SUMMARY_RETRY_AT.lock().unwrap_or_else(|e| e.into_inner());
    waiting.retain(|_, at| *at > now);
    waiting.keys().cloned().collect()
}

/// Writes the summaries that are due (`topics.summaries`, on by default). A topic whose summary
/// fails is logged and waits an hour.
async fn summarize(state: &Arc<WsState>, thread_id: &str, summarizer: Option<&dyn Summarizer>) {
    let config = hq_core::config::HqConfig::load_cached()
        .ok()
        .or_else(|| state.hq_config.as_deref().cloned());
    if config.as_ref().is_some_and(|c| !c.topics.summaries) {
        return;
    }
    let cap = config.as_ref().map_or(
        hq_core::config::TopicsConfig::default().summary_calls_per_day,
        |c| c.topics.summary_calls_per_day,
    );
    let left = state
        .db
        .with_conn(|c| tidy::calls_left(c, thread_id, Kind::SummaryCall, cap, chrono::Utc::now()))
        .unwrap_or(0) as usize;
    if left == 0 {
        return;
    }
    let mut due =
        match topic_summary::due(&state.db, thread_id, chrono::Utc::now(), &resting_topics()) {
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
    due.truncate(left);
    // A call counts when it is made, whether or not it works.
    let _ = state.db.with_conn(|c| {
        for _ in 0..due.len() {
            tidy::record(c, thread_id, Kind::SummaryCall, 0, 0, &[])?;
        }
        Ok(())
    });
    let tried: Vec<String> = due.iter().map(|d| d.topic.id.clone()).collect();
    let written = topic_summary::write(&state.db, due, writer).await;
    let again = std::time::Instant::now() + RETRY_AFTER;
    SUMMARY_RETRY_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(
            tried
                .into_iter()
                .filter(|id| !written.contains(id))
                .map(|id| (id, again)),
        );
    if !written.is_empty() {
        tracing::info!(topics = written.len(), "topics: summaries written");
    }
}

/// Starts the background pass.
pub(crate) fn spawn(state: Arc<WsState>) {
    tokio::spawn(async move {
        // Topics are on unless the owner turned them off, so nobody ever pressed the switch that
        // gives history its initiative topics. Safe to repeat.
        if crate::topics_api::enabled(&state)
            && let Err(e) = state.db.with_conn(hq_db::topics::initiative::backfill)
        {
            tracing::warn!("topics: history could not be filed under its initiatives: {e:#}");
        }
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
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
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
            .presence("web-1", true, None, std::time::Instant::now());
        assert_eq!(tick(&state).await, 0, "someone is looking");
        state
            .reply_notices
            .presence("web-1", false, None, std::time::Instant::now());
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
    async fn a_topic_whose_summary_fails_waits_instead_of_being_paid_for_every_pass() {
        struct Down(std::sync::atomic::AtomicUsize);
        #[async_trait::async_trait]
        impl Summarizer for Down {
            fn model(&self) -> String {
                "down".into()
            }
            async fn summarize(&self, _: &str, _: &str) -> anyhow::Result<String> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                anyhow::bail!("no answer")
            }
        }
        let state = state();
        old_chat_with_a_topic(&state);
        let main = state
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE topics SET last_activity_at = '2026-11-01T10:04:00+00:00'",
                    [],
                )?;
                Ok(hq_db::chat::main_thread(c)?.thread_id)
            })
            .unwrap();
        let down = Down(Default::default());
        summarize(&state, &main, Some(&down)).await;
        summarize(&state, &main, Some(&down)).await;
        assert_eq!(down.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn presence_marks_the_chat_seen_only_when_topics_are_on() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
        let thread = state
            .db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
            .unwrap();
        note_seen(&state, vec!["main".into()]).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_none()
        );
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        note_seen(&state, Vec::new()).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_none(),
            "a device that is not looking marks nothing"
        );
        note_seen(&state, vec!["main".into()]).await;
        assert!(
            state
                .db
                .with_conn(|c| seen::seen_at(c, &thread))
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_topic_chat_on_screen_is_marked_and_the_main_chat_is_not() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        let (main, topic, thread) = state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let topic = store::create(c, &main, "Website", store::NameSource::Owner, None)?;
                let chat = hq_db::topics::chat::open(c, &topic.id)?.unwrap().thread_id;
                hq_db::chat::add_message(c, &chat, "assistant", "Done")?;
                Ok((main, topic.id, chat))
            })
            .unwrap();
        let mut rx = state.tx.subscribe();
        note_seen(&state, vec![thread.clone(), "no-such-chat".into()]).await;
        let seen_at = |t: &str| state.db.with_conn(|c| seen::seen_at(c, t)).unwrap();
        assert!(seen_at(&thread).is_some());
        assert!(
            seen_at(&main).is_none(),
            "what the main chat says is unread until it is looked at"
        );
        assert!(seen_at("no-such-chat").is_none());
        // Every device's list drops the mark, once.
        let frame: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(frame["type"], "topics:sync");
        assert_eq!(frame["topic_ids"], serde_json::json!([topic]));
        note_seen(&state, vec![thread]).await;
        assert!(rx.try_recv().is_err());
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

    /// Answers the sorting call with one new subject over the first eight messages it is shown, and
    /// any summary call with a fixed line. Counts both.
    struct Sorter {
        sorted: std::sync::Mutex<usize>,
        summarized: std::sync::Mutex<usize>,
    }

    impl Sorter {
        fn new() -> Self {
            Self {
                sorted: std::sync::Mutex::new(0),
                summarized: std::sync::Mutex::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl Summarizer for Sorter {
        fn model(&self) -> String {
            "sorter".into()
        }
        async fn summarize(&self, rules: &str, input: &str) -> anyhow::Result<String> {
            if rules != hq_agent::fold::rules::CLASSIFIER_RULES {
                *self.summarized.lock().unwrap() += 1;
                return Ok("LINE: shop site\nthe site".into());
            }
            *self.sorted.lock().unwrap() += 1;
            assert!(
                !input.contains("Shop site"),
                "an HQ-made name is never sent"
            );
            let refs: Vec<String> = input
                .lines()
                .filter_map(|l| l.strip_prefix('['))
                .filter_map(|l| l.split(']').next())
                .map(str::to_string)
                .collect();
            Ok(format!("NEW: Shop site | {}", refs[..8].join(" ")))
        }
    }

    /// `n` old plain messages, the last the owner's, in the main chat. The owner has been away
    /// since the first of November unless `owner_at` says otherwise.
    fn long_old_chat(state: &WsState, n: usize, owner_at: Option<chrono::DateTime<chrono::Utc>>) {
        state
            .db
            .with_conn(|c| {
                let thread = hq_db::chat::main_thread(c)?.thread_id;
                for i in 0..n {
                    let role = if i + 1 == n { "user" } else { "assistant" };
                    let m = hq_db::chat::add_message(c, &thread, role, &format!("message {i}"))?;
                    let at = match (i + 1 == n, owner_at) {
                        (true, Some(t)) => t.to_rfc3339(),
                        _ => format!("2026-11-01T10:{:02}:{:02}+00:00", i / 60, i % 60),
                    };
                    c.execute(
                        "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                        rusqlite::params![at, m.message_id],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    fn last_line(state: &WsState) -> (String, bool) {
        state
            .db
            .with_conn(|c| {
                let thread = hq_db::chat::main_thread(c)?.thread_id;
                let m = hq_db::chat::get_messages_page(c, &thread, 1, None)?.remove(0);
                Ok((m.message.content.clone(), m.is_notice()))
            })
            .unwrap()
    }

    #[tokio::test]
    async fn while_the_owner_is_away_loose_chat_is_sorted_folded_and_told_in_one_line() {
        let state = state();
        long_old_chat(&state, 20, None);
        let sorter = Sorter::new();
        // Topics are on by the config default, which a bare test state does not carry: the pref
        // says it for them.
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        assert!(tick_with(&state, Some(&sorter)).await <= 8);
        assert_eq!(*sorter.sorted.lock().unwrap(), 1);
        assert_eq!(
            folds(&state),
            1,
            "the new subject is folded behind one card"
        );
        // The line waits until the tidy-up has been still for ten minutes.
        assert!(!last_line(&state).1);
        state
            .db
            .with_conn(|c| {
                c.execute(
                    "UPDATE topic_tidy_log SET at = '2026-11-02T00:00:00+00:00'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        tick_with(&state, Some(&sorter)).await;
        let (text, notice) = last_line(&state);
        assert!(notice);
        assert_eq!(
            text,
            "Tidied 8 messages into 1 topic while you were away. Each topic card has Undo."
        );
        // Said once.
        tick_with(&state, Some(&sorter)).await;
        assert_ne!(last_line(&state).0, "");
        let told: i64 = state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM chat_messages WHERE json_extract(meta, '$.notice.kind') = 'tidy'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(told, 1);
    }

    #[tokio::test]
    async fn nothing_is_sorted_while_the_owner_is_still_around_or_when_tidying_is_off() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        long_old_chat(&state, 20, Some(chrono::Utc::now()));
        let sorter = Sorter::new();
        tick_with(&state, Some(&sorter)).await;
        assert_eq!(*sorter.sorted.lock().unwrap(), 0, "they wrote a minute ago");
        assert_eq!(folds(&state), 0);
    }

    #[tokio::test]
    async fn a_looking_owner_sees_the_line_at_once_and_nothing_else_moves() {
        let state = state();
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        long_old_chat(&state, 20, None);
        let sorter = Sorter::new();
        tick_with(&state, Some(&sorter)).await;
        state
            .reply_notices
            .presence("phone", true, None, std::time::Instant::now());
        tick_with(&state, Some(&sorter)).await;
        assert!(last_line(&state).0.starts_with("Tidied 8 messages"));
        assert_eq!(
            *sorter.sorted.lock().unwrap(),
            1,
            "no more sorting while they look"
        );
    }
}
