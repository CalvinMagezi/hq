//! Records inbound/outbound relay messages into the shared `chat_threads` /
//! `chat_messages` tables (the same store the Web UI's native chat uses) and
//! broadcasts a live event so connected Web UI clients can follow along.
//!
//! The owner's own chat (their Telegram DM, their Discord DM) appends to the one main thread,
//! each message marked with the platform it came through (`docs/plans/one-assistant.md`). Every
//! other chat (a guest, a family channel, a group) keeps its own platform thread, so nobody
//! else's words land in the owner's main chat.

use anyhow::Result;
use hq_db::Database;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// Where one relay chat's messages are kept.
#[derive(Clone, Debug)]
pub struct ChatPlace {
    /// `telegram` or `discord`; also what the main thread records as `recorded_via`.
    pub platform: &'static str,
    /// The chat or channel id on that platform.
    pub external_id: String,
    /// The platform thread's title, for a chat that is not the owner's own.
    pub title: String,
    /// The owner's own chat: append to the main thread.
    pub main: bool,
}

impl ChatPlace {
    fn key(&self) -> String {
        format!("{}:{}", self.platform, self.external_id)
    }

    /// The thread this chat's messages go to, made on first use.
    pub fn thread(&self, conn: &hq_db::Connection) -> Result<String> {
        Ok(if self.main {
            hq_db::chat::main_thread(conn)?.thread_id
        } else {
            hq_db::chat::find_or_create_platform_thread(
                conn,
                self.platform,
                &self.external_id,
                &self.title,
            )?
            .thread_id
        })
    }

    /// The thread this chat's messages go to, if it exists yet. Never makes one.
    pub fn existing_thread(&self, conn: &hq_db::Connection) -> Result<Option<String>> {
        if self.main {
            Ok(hq_db::chat::find_main_thread(conn)?.map(|t| t.thread_id))
        } else {
            hq_db::chat::find_platform_thread(conn, self.platform, &self.external_id)
        }
    }
}

/// Upserts platform threads/messages into `vault.db` and (optionally)
/// broadcasts a `relay_message` event over the same WebSocket channel the
/// Web UI's native chat uses.
#[derive(Clone)]
pub struct ThreadSync {
    db: Arc<Database>,
    events: Option<broadcast::Sender<String>>,
    /// The last user message recorded per chat, so a turn can leave its own question out of the
    /// history it reads back (the question goes to the model as the prompt).
    last_user: Arc<Mutex<HashMap<String, String>>>,
}

impl ThreadSync {
    pub fn new(db: Arc<Database>, events: Option<broadcast::Sender<String>>) -> Self {
        Self {
            db,
            events,
            last_user: Arc::default(),
        }
    }

    /// Record one message where `place` keeps its chat. `role` is `"user"` or `"assistant"`.
    /// `meta` is stored beside it (a reply's taint stamp). Returns the saved message's id.
    ///
    /// Best-effort: DB errors are logged and swallowed so a recording failure
    /// never breaks the actual Telegram/Discord turn.
    pub fn record(
        &self,
        place: &ChatPlace,
        role: &str,
        content: &str,
        meta: Option<&serde_json::Value>,
    ) -> Option<String> {
        match self.try_record(place, role, content, meta) {
            Ok(id) => Some(id),
            Err(e) => {
                tracing::warn!(error = %e, platform = place.platform, external_id = %place.external_id, "thread_sync: record failed (non-fatal)");
                None
            }
        }
    }

    /// The id of the last user message recorded for this chat.
    pub fn last_user_message(&self, place: &ChatPlace) -> Option<String> {
        self.last_user
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&place.key())
            .cloned()
    }

    fn try_record(
        &self,
        place: &ChatPlace,
        role: &str,
        content: &str,
        meta: Option<&serde_json::Value>,
    ) -> Result<String> {
        let (thread_id, message) = self.db.with_conn(|conn| {
            let thread_id = place.thread(conn)?;
            let message = hq_db::chat::add_message_via(
                conn,
                &thread_id,
                role,
                content,
                meta,
                Some(place.platform),
            )?;
            Ok((thread_id, message))
        })?;
        if role == "user" {
            self.last_user
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(place.key(), message.message_id.clone());
        }

        if let Some(events) = &self.events {
            let payload = hq_core::frames::RelayMessage {
                thread_id: Some(thread_id.to_string()),
                message_id: message.message_id.clone(),
                platform: place.platform.into(),
                recorded_via: Some(place.platform.into()),
                external_id: Some(place.external_id.clone()),
                role: role.to_string(),
                content: content.to_string(),
                created_at: message.created_at.clone(),
            };
            // A send error just means there are no subscribers right now — not fatal.
            let _ = events.send(payload.wire());
        }
        Ok(message.message_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::chat;

    fn open_test_db() -> Arc<Database> {
        Arc::new(Database::open_memory().expect("open in-memory db"))
    }

    fn place(platform: &'static str, id: &str, title: &str) -> ChatPlace {
        ChatPlace {
            platform,
            external_id: id.into(),
            title: title.into(),
            main: false,
        }
    }

    #[test]
    fn the_owners_chats_append_to_the_main_thread_and_a_guest_keeps_their_own() {
        let db = open_test_db();
        let sync = ThreadSync::new(db.clone(), None);
        let owner_tg = ChatPlace {
            main: true,
            ..place("telegram", "1", "Telegram: owner")
        };
        let owner_dc = ChatPlace {
            main: true,
            ..place("discord", "2", "Discord: DM")
        };
        let guest = place("telegram", "3", "Telegram: guest");

        let asked = sync
            .record(&owner_tg, "user", "from telegram", None)
            .unwrap();
        sync.record(&owner_dc, "user", "from discord", None);
        sync.record(&guest, "user", "a guest's words", None);

        assert_eq!(
            sync.last_user_message(&owner_tg).as_deref(),
            Some(asked.as_str())
        );
        let main = db.with_conn(chat::main_thread).unwrap().thread_id;
        let page = db
            .with_conn(|c| chat::get_messages_page(c, &main, 10, None))
            .unwrap();
        let got: Vec<_> = page
            .iter()
            .map(|m| (m.message.content.as_str(), m.recorded_via.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("from telegram", Some("telegram")),
                ("from discord", Some("discord"))
            ]
        );
        let guest_thread = db
            .with_conn(|c| chat::find_platform_thread(c, "telegram", "3"))
            .unwrap()
            .expect("the guest keeps a thread of their own");
        assert_ne!(guest_thread, main);
    }

    #[test]
    fn record_creates_thread_and_message() {
        let db = open_test_db();
        let sync = ThreadSync::new(db.clone(), None);

        sync.record(
            &place("telegram", "chat-1", "Telegram: Alice"),
            "user",
            "hello",
            None,
        );

        let threads = db
            .with_conn(|conn| chat::list_threads(conn, 10, 0, Some("telegram")))
            .unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].external_id.as_deref(), Some("chat-1"));

        let messages = db
            .with_conn(|conn| chat::get_messages(conn, &threads[0].thread_id, 10))
            .unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].content, "hello");
        assert_eq!(messages[0].role, "user");
    }

    #[test]
    fn record_reuses_same_thread_across_calls() {
        let db = open_test_db();
        let sync = ThreadSync::new(db.clone(), None);

        let general = place("discord", "chan-1", "Discord: #general");
        sync.record(&general, "user", "hi", None);
        sync.record(&general, "assistant", "hello back", None);

        let threads = db
            .with_conn(|conn| chat::list_threads(conn, 10, 0, Some("discord")))
            .unwrap();
        assert_eq!(
            threads.len(),
            1,
            "second record() must reuse the same thread"
        );

        let messages = db
            .with_conn(|conn| chat::get_messages(conn, &threads[0].thread_id, 10))
            .unwrap();
        assert_eq!(messages.len(), 2);
    }

    #[test]
    fn record_broadcasts_event_when_sender_present() {
        let db = open_test_db();
        let (tx, mut rx) = broadcast::channel(8);
        let sync = ThreadSync::new(db, Some(tx));

        sync.record(
            &place("telegram", "1234", "Telegram: @someone"),
            "user",
            "ping",
            None,
        );

        let received = rx.try_recv().expect("expected a broadcast event");
        let value: serde_json::Value = serde_json::from_str(&received).unwrap();
        assert_eq!(value["type"], "relay_message");
        assert_eq!(value["platform"], "telegram");
        assert_eq!(value["content"], "ping");
    }

    #[test]
    fn record_is_non_fatal_without_events_sender() {
        let db = open_test_db();
        let sync = ThreadSync::new(db, None);
        // Should not panic even though there's nobody to broadcast to.
        sync.record(
            &place("telegram", "chat-2", "Telegram: Bob"),
            "user",
            "no listeners",
            None,
        );
    }
}
