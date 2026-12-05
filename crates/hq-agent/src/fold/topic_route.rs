//! Working out which topic an owner's message is about, on the device and with no model
//! (`docs/plans/topic-context-switching.md`). The scoring is [`hq_db::topics::route`]; this is
//! the part that needs the clock, the on-device embedding model and a time limit.
//!
//! It must never slow or fail a chat. The whole call has a budget of [`BUDGET`]; past it the
//! embedding is skipped and the words and the carry-over decide alone, and any failure is silence.
//!
//! In `shadow` mode the answer is only written to the route log, to be checked later against what
//! the owner does (`scripts/measure/route-shadow.py`). Nothing is shown to a model.
//!
//! Never routed, logged or remembered: a message off the record, a question from an MCP client,
//! anything outside the main chat, or a turn nobody typed. The caller decides the last one.

use std::sync::Once;
use std::time::{Duration, Instant};

use hq_core::config::TopicRoute;
use hq_db::Database;
use hq_db::topics::route::{self, Input, Logged, Route};

/// The whole routing call, embedding included. Past it the message goes by its words alone.
pub const BUDGET: Duration = Duration::from_millis(60);
/// Most topic signatures embedded in one call, so a first run over many topics spreads over messages.
const MAX_SIG_EMBEDS: usize = 6;
/// Most characters of the message given to the embedding model.
const MESSAGE_CHARS: usize = 1_000;

static WARM: Once = Once::new();

/// Routes one saved owner message. `explicit` is the topic it was sent from inside, or filed under
/// by answering a filed message. Returns the route, or `None` when nothing was done.
pub async fn route_message(
    db: &Database,
    mode: TopicRoute,
    thread_id: &str,
    message_id: &str,
    text: &str,
    explicit: Option<&str>,
) -> Option<Route> {
    if mode == TopicRoute::Off || !super::topic_index::enabled(db) {
        return None;
    }
    route_message_on(db, mode, thread_id, message_id, text, explicit).await
}

/// [`route_message`] once Topics and the mode are known to be on.
pub(crate) async fn route_message_on(
    db: &Database,
    mode: TopicRoute,
    thread_id: &str,
    message_id: &str,
    text: &str,
    explicit: Option<&str>,
) -> Option<Route> {
    let started = Instant::now();
    let model = hq_memory::LOCAL_EMBEDDING_MODEL;
    let (database, thread, message) = (db.clone(), thread_id.to_string(), message_id.to_string());
    let prepared = tokio::task::spawn_blocking(move || {
        database.with_conn(|conn| {
            if !hq_db::chat::is_main_thread(conn, &thread)? {
                return Ok(None);
            }
            let Some(stored) = hq_db::chat::get_stored(conn, &thread, &message)? else {
                return Ok(None);
            };
            if stored.message.role != "user"
                || stored.marks.off_record
                || super::is_untrusted(&stored)
            {
                return Ok(None);
            }
            Ok(Some((
                route::signatures(conn, &thread, model)?,
                route::focus(conn, &thread)?,
            )))
        })
    })
    .await
    .ok()?
    .inspect_err(|e| tracing::debug!("topic route: could not read the topics: {e:#}"))
    .ok()??;
    let (mut sigs, focus) = prepared;
    if sigs.is_empty() {
        return None;
    }

    // The meaning of the message and of the topics that have none yet, while the budget lasts.
    let mut vector = None;
    let mut made: Vec<(String, String, Vec<f32>)> = Vec::new();
    if hq_memory::local_embed::is_ready() {
        WARM.call_once(|| {
            tokio::spawn(async {
                let _ = hq_memory::generate_embedding_local("warm").await;
            });
        });
        let left = |started: Instant| BUDGET.saturating_sub(started.elapsed());
        let message_text: String = text.chars().take(MESSAGE_CHARS).collect();
        vector = tokio::time::timeout(
            left(started),
            hq_memory::generate_embedding_local(&message_text),
        )
        .await
        .ok()
        .and_then(Result::ok);
        if vector.is_some() {
            for sig in sigs
                .iter_mut()
                .filter(|s| s.vector.is_none())
                .take(MAX_SIG_EMBEDS)
            {
                let Ok(Ok(v)) = tokio::time::timeout(
                    left(started),
                    hq_memory::generate_embedding_local(&sig.text),
                )
                .await
                else {
                    break;
                };
                made.push((sig.topic_id.clone(), sig.hash.clone(), v.clone()));
                sig.vector = Some(v);
            }
        }
    }

    let now = chrono::Utc::now();
    let result = route::route(
        &sigs,
        focus.as_ref(),
        &Input {
            text,
            vector: vector.as_deref(),
            explicit,
            now,
        },
    );
    let latency_ms = started.elapsed().as_millis() as u64;
    let (database, thread, message, logged) = (
        db.clone(),
        thread_id.to_string(),
        message_id.to_string(),
        result.clone(),
    );
    let embedded = vector.is_some();
    let mode_name = mode.as_str();
    let wrote = tokio::task::spawn_blocking(move || {
        database.with_conn(|conn| {
            for (topic, hash, v) in &made {
                route::save_vector(conn, topic, model, hash, v)?;
            }
            route::log(
                conn,
                &Logged {
                    thread_id: &thread,
                    message_id: &message,
                    mode: mode_name,
                    route: &logged,
                    embedded,
                    latency_ms,
                },
            )
        })
    })
    .await;
    match wrote {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::debug!("topic route: not written down: {e:#}"),
        Err(e) => tracing::debug!("topic route: write task failed: {e}"),
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::topics::actions::{self, Ctx};
    use hq_db::topics::store::{self, NameSource};
    use hq_db::topics::wire::Target;

    /// A main chat with a topic about the shop website holding one message, and a new owner message.
    fn chat() -> (Database, String, String, String) {
        let db = Database::open_memory().unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let (topic, new) = db
            .with_conn(|c| {
                let m = hq_db::chat::add_message(
                    c,
                    &main,
                    "user",
                    "The shop website launch needs a hosting decision",
                )?;
                let t = store::create(c, &main, "Shop website", NameSource::Owner, None)?;
                actions::fold(
                    c,
                    &[m.message_id],
                    &Target::Topic { id: t.id.clone() },
                    Ctx::owner(None),
                )
                .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                let n = hq_db::chat::add_message(
                    c,
                    &main,
                    "user",
                    "When does the shop website launch?",
                )?;
                Ok((t.id, n.message_id))
            })
            .unwrap();
        (db, main, topic, new)
    }

    fn rows(db: &Database) -> i64 {
        db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM topic_route_log", [], |r| r.get(0))?))
            .unwrap()
    }

    #[tokio::test]
    async fn a_message_about_a_topic_is_routed_and_written_down_without_the_model() {
        let (db, main, topic, msg) = chat();
        let r = route_message_on(
            &db,
            TopicRoute::Shadow,
            &main,
            &msg,
            "When does the shop website launch?",
            None,
        )
        .await
        .expect("routed");
        assert_eq!(
            r.primary.as_ref().map(|p| p.0.as_str()),
            Some(topic.as_str()),
            "{r:?}"
        );
        assert_eq!(rows(&db), 1);
        let (mode, band, ms): (String, String, i64) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT mode, band, latency_ms FROM topic_route_log",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!(mode, "shadow");
        assert_ne!(band, "none");
        assert!(ms < 1_000, "{ms}");
    }

    #[tokio::test]
    async fn the_topic_sent_from_inside_is_kept_as_a_label() {
        let (db, main, topic, msg) = chat();
        let r = route_message_on(
            &db,
            TopicRoute::Shadow,
            &main,
            &msg,
            "unrelated words entirely",
            Some(&topic),
        )
        .await
        .unwrap();
        assert_eq!(r.band, route::Band::Certain);
        let explicit: Option<String> = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT explicit_topic FROM topic_route_log", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(explicit.as_deref(), Some(topic.as_str()));
    }

    #[tokio::test]
    async fn off_the_record_mcp_and_other_chats_are_never_routed_or_logged() {
        let (db, main, _, _) = chat();
        let off = db
            .with_conn(|c| {
                hq_db::chat::add_message_marked(
                    c,
                    &main,
                    "user",
                    "the shop website launch, but private",
                    None,
                    None,
                    &hq_db::chat::Marks {
                        reply_to: None,
                        off_record: true,
                        starred_at: None,
                    },
                )
            })
            .unwrap();
        let mcp = db
            .with_conn(|c| {
                hq_db::chat::add_message_marked(
                    c,
                    &main,
                    "user",
                    "the shop website launch, asked from outside",
                    Some(&serde_json::json!({"source": {"kind": "mcp", "caller": "x"}})),
                    None,
                    &Default::default(),
                )
            })
            .unwrap();
        let other = db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "Side", "user", "user")?;
                let m =
                    hq_db::chat::add_message(c, &t.thread_id, "user", "the shop website launch")?;
                Ok((t.thread_id, m.message_id))
            })
            .unwrap();
        let text = "the shop website launch";
        assert!(
            route_message_on(&db, TopicRoute::Shadow, &main, &off.message_id, text, None)
                .await
                .is_none()
        );
        assert!(
            route_message_on(&db, TopicRoute::Shadow, &main, &mcp.message_id, text, None)
                .await
                .is_none()
        );
        assert!(
            route_message_on(&db, TopicRoute::Shadow, &other.0, &other.1, text, None)
                .await
                .is_none()
        );
        assert_eq!(rows(&db), 0);
    }

    #[tokio::test]
    async fn off_does_nothing_and_so_does_a_chat_with_no_topics() {
        let (db, main, _, msg) = chat();
        assert!(
            route_message(&db, TopicRoute::Off, &main, &msg, "x", None)
                .await
                .is_none()
        );
        assert_eq!(rows(&db), 0);
        let empty = Database::open_memory().unwrap();
        let main = empty.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let m = empty
            .with_conn(|c| hq_db::chat::add_message(c, &main, "user", "hello there"))
            .unwrap();
        assert!(
            route_message_on(
                &empty,
                TopicRoute::Shadow,
                &main,
                &m.message_id,
                "hello there",
                None
            )
            .await
            .is_none()
        );
    }
}
