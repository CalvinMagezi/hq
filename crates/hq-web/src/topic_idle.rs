//! Topics that fold by themselves once the owner has been away (`hq_db::topics::auto_fold`).
//!
//! Two small pieces of live state feed the plain SQL: a device that shows the chat marks it seen
//! (every presence frame), and a tick every few minutes folds what has been quiet long enough. The
//! tick does nothing while a device is showing the chat or a reply is streaming, so the list never
//! changes under someone reading it. Off unless Topics is on.

use std::sync::Arc;
use std::time::Duration;

use hq_db::topics::{auto_fold, seen, store};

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

/// One pass: fold what has been quiet, tell every device if anything changed. Returns how many
/// topics folded.
pub(crate) async fn tick(state: &Arc<WsState>) -> usize {
    if !crate::topics_api::enabled(state) {
        return 0;
    }
    let now = std::time::Instant::now();
    if state.reply_notices.is_looking(now) {
        return 0;
    }
    let after_minutes = state
        .hq_config
        .as_ref()
        .map(|c| c.topics.fold_after_minutes)
        .unwrap_or(60);
    let after = chrono::Duration::minutes(i64::from(after_minutes.max(1)));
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
    let thread = main.thread_id.clone();
    let done = state
        .db_blocking(move |c| {
            let done = auto_fold::run(c, &thread, chrono::Utc::now(), after)?;
            let rev = store::rev(c)?;
            Ok((done, rev))
        })
        .await;
    match done {
        Ok((done, rev)) if !done.is_empty() => {
            let ids: Vec<String> = done
                .iter()
                .flat_map(|o| o.topics.iter().map(|t| t.id.clone()))
                .collect();
            let n = done.len();
            crate::topics_api::broadcast_sync(state, &main.thread_id, rev, ids);
            tracing::info!(topics = n, "topics: quiet stretches folded");
            n
        }
        Ok(_) => 0,
        Err(e) => {
            tracing::warn!("topics: the quiet-topic pass failed: {e:#}");
            0
        }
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
}
