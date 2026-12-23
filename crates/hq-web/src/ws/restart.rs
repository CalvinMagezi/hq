//! HQ stopping (an update, a restart) while replies are running. A reply lives only in memory
//! until it ends, so each one is saved as far as it got, and says why it is short.

use super::{save_reply, steer};
use crate::WsState;
use std::sync::Arc;

/// Ends every running reply and keeps it in its chat. Call once, when HQ is told to stop.
pub async fn save_running_replies(state: &Arc<WsState>) {
    let running: Vec<_> = state.active_chat_turns.write().await.drain().collect();
    for (thread_id, slot) in running {
        slot.abort.abort();
        slot.record
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cut_by_restart();
        save_reply(&state.db, &thread_id, &slot.record, None, true);
        // What the owner added that the reply never took stays in the chat, after it.
        steer::keep_unapplied(&slot.record);
        tracing::info!(thread_id, "saved a running reply before stopping");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ws::record::{SharedRecord, TurnRecord};
    use crate::ws::{ChatTurnSlot, RESTART_NOTE};
    use hq_core::types::SessionEvent;
    use std::sync::Mutex;

    async fn running(state: &Arc<WsState>, record: TurnRecord) -> String {
        let thread = state
            .db
            .with_conn(|c| hq_db::chat::create_thread(c, "t", "user", "user"))
            .unwrap()
            .thread_id;
        let record: SharedRecord = Arc::new(Mutex::new(record));
        let task = tokio::spawn(std::future::pending::<()>());
        state.active_chat_turns.write().await.insert(
            thread.clone(),
            ChatTurnSlot {
                abort: task.abort_handle(),
                record,
                ask_id: None,
            },
        );
        thread
    }

    fn saved(state: &WsState, thread: &str) -> Vec<String> {
        state
            .db
            .with_conn(|c| hq_db::chat::get_messages(c, thread, 10))
            .unwrap()
            .into_iter()
            .map(|m| m.content)
            .collect()
    }

    #[tokio::test]
    async fn a_running_reply_is_saved_with_a_line_saying_why_it_is_short() {
        let vault = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(vault.path().to_path_buf(), None));
        let mut written = TurnRecord::default();
        written.observe(&SessionEvent::TextDelta("Half an answer".into()));
        let half = running(&state, written).await;
        // Nothing written yet: the question still gets a line, so it does not look ignored.
        let none = running(&state, TurnRecord::default()).await;
        // HQ's own turn with nothing written leaves no line behind.
        let own = running(&state, TurnRecord::with_driver(serde_json::json!({}))).await;

        save_running_replies(&state).await;

        assert_eq!(
            saved(&state, &half),
            [format!("Half an answer\n\n{RESTART_NOTE}")]
        );
        assert_eq!(saved(&state, &none), [RESTART_NOTE.to_string()]);
        assert!(saved(&state, &own).is_empty());
        assert!(state.active_chat_turns.read().await.is_empty());
    }
}
