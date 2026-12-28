//! The owner's own Telegram or Discord chat reads and writes the one main thread
//! (`docs/plans/one-assistant.md`): what they said on the web is in view on Telegram, and the
//! other way round. Taint follows the view the same way it does on the web: a reply written
//! after an untrusted read is stamped, and a later turn with it in view starts tainted.

use std::sync::{Arc, Mutex};

use hq_agent::governance::TaintSink;
use hq_core::config::HqConfig;
use hq_db::Database;

use crate::thread_sync::{ChatPlace, ThreadSync};

/// What a turn's tracker held and what the turn read itself, set by its sinks and stamped on its
/// reply (`hq_agent::fold::stamp_reply`).
#[derive(Default)]
pub(crate) struct TurnMarks {
    /// The source that first tainted the turn, which may only be an earlier reply's mark.
    marked: Option<String>,
    /// The worst source the turn took in itself.
    read: Option<String>,
}

pub(crate) type TurnTaint = Arc<Mutex<TurnMarks>>;

/// What a main-thread turn reads: the blocks and recent messages, and the taint they carry.
pub(crate) type MainHistory = hq_agent::fold::History;

/// The main thread's view for a relay turn, without the turn's own question (`asked`), which
/// goes to the model as the prompt. A view that cannot be read gives no history and a tainted
/// turn: missing context is recoverable, a lost taint is not. The messages are built by the
/// function the web chat uses (`hq_agent::fold::history_from`), so both read one wording.
pub(crate) fn history(db: &Database, config: &HqConfig, asked: Option<&str>) -> MainHistory {
    let main = match db.with_conn(hq_db::chat::main_thread) {
        Ok(main) => main,
        Err(e) => {
            tracing::warn!("main chat: could not load its history: {e:#}");
            return hq_agent::fold::unreadable_history();
        }
    };
    let view = hq_agent::fold::load_view(db, &main.thread_id, &config.context_fold).map(|mut v| {
        if let Some(asked) = asked {
            v.tail.retain(|m| m.message.message_id != asked);
        }
        v
    });
    hq_agent::fold::history_from(db, &main.thread_id, view)
}

/// A sink that keeps the first source that tainted the turn, unless it gives way to a later one
/// (`hq_agent::governance::source_gives_way`).
pub(crate) fn taint_sink(cell: &TurnTaint) -> TaintSink {
    let cell = cell.clone();
    Arc::new(move |source: &str| {
        let mut slot = cell.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .marked
            .as_deref()
            .is_none_or(|old| hq_agent::governance::source_gives_way(old, source))
        {
            slot.marked = Some(source.to_string());
        }
    })
}

/// A sink for what the turn read itself (`SessionBuilder::on_read`).
pub(crate) fn read_sink(cell: &TurnTaint) -> TaintSink {
    let cell = cell.clone();
    Arc::new(move |source: &str| {
        let mut marks = cell.lock().unwrap_or_else(|e| e.into_inner());
        hq_agent::governance::keep_worst_source(&mut marks.read, source);
    })
}

/// Records a relay turn's reply where its chat keeps messages. In the main thread the reply is
/// stamped with its turn's taint (`null` for a clean turn), so a web or phone turn that has it in
/// view knows whether HQ read something untrusted while writing it.
pub(crate) fn record_reply(sync: &ThreadSync, place: &ChatPlace, taint: &TurnTaint, text: &str) {
    let meta = place.main.then(|| {
        let marks = taint.lock().unwrap_or_else(|e| e.into_inner());
        let mut meta = serde_json::Map::new();
        hq_agent::fold::stamp_reply(&mut meta, marks.read.as_deref(), marks.marked.as_deref());
        serde_json::Value::Object(meta)
    });
    sync.record(place, "assistant", text, meta.as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> ChatPlace {
        ChatPlace {
            platform: "telegram",
            external_id: "1".into(),
            title: "Telegram".into(),
            main: true,
        }
    }

    #[test]
    fn a_relay_builds_the_same_history_the_web_does_from_the_golden_chat() {
        let db = Arc::new(Database::open_memory().unwrap());
        let (_, expected) = seed_golden(&db);
        let h = history(&db, &HqConfig::default(), None);
        assert_eq!(role_and_text(&h.messages), expected);
        assert_eq!(
            h.taint.as_deref(),
            Some(hq_agent::fold::UNTRUSTED_QUESTION_SOURCE)
        );
    }

    /// Seeds the golden chat (`hq_agent::fold`'s `history_golden.json`) into the main thread and
    /// returns what every surface must build from it.
    fn seed_golden(db: &Database) -> (String, Vec<(String, String)>) {
        let golden: serde_json::Value =
            serde_json::from_str(include_str!("../../hq-agent/src/fold/history_golden.json"))
                .unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let mut ids: Vec<String> = Vec::new();
        for m in golden["messages"].as_array().unwrap() {
            let reply_to = m["reply_to"].as_u64().map(|i| ids[i as usize].clone());
            let saved = db
                .with_conn(|c| {
                    hq_db::chat::add_message_marked(
                        c,
                        &main,
                        m["role"].as_str().unwrap(),
                        m["content"].as_str().unwrap(),
                        m.get("meta"),
                        Some("web"),
                        &hq_db::chat::Marks {
                            reply_to: reply_to.clone(),
                            off_record: false,
                            starred_at: None,
                        },
                    )
                })
                .unwrap();
            ids.push(saved.message_id);
        }
        let expected = golden["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["role"].as_str().unwrap().to_string(),
                    m["content"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        (main, expected)
    }

    fn role_and_text(messages: &[hq_core::types::ChatMessage]) -> Vec<(String, String)> {
        messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    hq_core::types::MessageRole::User => "user",
                    _ => "assistant",
                };
                (role.to_string(), m.content.clone())
            })
            .collect()
    }

    #[test]
    fn a_telegram_turn_sees_the_web_chat_but_not_its_own_question() {
        let db = Arc::new(Database::open_memory().unwrap());
        let config = HqConfig::default();
        db.with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            hq_db::chat::add_message_via(
                c,
                &main,
                "user",
                "Fees are 300k <hq-attachments>[{\"name\":\"fees.pdf\",\"path\":\"_media/web/d/1-0-fees.pdf\",\"mime\":\"application/pdf\"}]</hq-attachments>",
                None,
                Some("web"),
            )?;
            hq_db::chat::add_message_via(
                c,
                &main,
                "assistant",
                "Noted.",
                Some(&serde_json::json!({"taint": null})),
                Some("web"),
            )
        })
        .unwrap();
        let sync = ThreadSync::new(db.clone(), None);
        let asked = sync.record(&owner(), "user", "What are the fees?", None);

        let h = history(&db, &config, asked.as_deref());
        let seen: Vec<&str> = h.messages.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(
            seen,
            [
                "Fees are 300k\n\n[Attached earlier: fees.pdf (_media/web/d/1-0-fees.pdf)]",
                "Noted."
            ]
        );
        assert_eq!(h.taint, None, "a clean web reply leaves the turn clean");
    }

    #[test]
    fn a_tainted_relay_reply_taints_the_next_turn_and_a_clean_one_does_not() {
        let db = Arc::new(Database::open_memory().unwrap());
        let config = HqConfig::default();
        let sync = ThreadSync::new(db.clone(), None);
        let place = owner();

        let clean: TurnTaint = Arc::default();
        sync.record(&place, "user", "hi", None);
        record_reply(&sync, &place, &clean, "hello");
        assert_eq!(history(&db, &config, None).taint, None);

        let tainted: TurnTaint = Arc::default();
        let sink = taint_sink(&tainted);
        sink("web_fetch");
        sink("calendar");
        read_sink(&tainted)("web_fetch");
        sync.record(&place, "user", "read that page", None);
        record_reply(&sync, &place, &tainted, "it says ...");
        assert_eq!(
            history(&db, &config, None).taint.as_deref(),
            Some("web_fetch"),
            "the first source is kept"
        );
    }

    #[test]
    fn a_relay_reply_that_read_nothing_does_not_carry_the_mark_on() {
        let db = Arc::new(Database::open_memory().unwrap());
        let config = HqConfig::default();
        let sync = ThreadSync::new(db.clone(), None);
        let place = owner();

        let inherited: TurnTaint = Arc::default();
        taint_sink(&inherited)("web_fetch");
        sync.record(&place, "user", "thanks", None);
        record_reply(&sync, &place, &inherited, "you're welcome");
        assert_eq!(history(&db, &config, None).taint, None);
    }

    #[test]
    fn a_guest_reply_is_not_stamped() {
        let db = Arc::new(Database::open_memory().unwrap());
        let sync = ThreadSync::new(db.clone(), None);
        let guest = ChatPlace {
            main: false,
            ..owner()
        };
        record_reply(&sync, &guest, &Arc::default(), "hello");
        let t = db
            .with_conn(|c| hq_db::chat::find_platform_thread(c, "telegram", "1"))
            .unwrap()
            .unwrap();
        let page = db
            .with_conn(|c| hq_db::chat::get_messages_page(c, &t, 10, None))
            .unwrap();
        assert!(page[0].meta.is_none());
    }
}
