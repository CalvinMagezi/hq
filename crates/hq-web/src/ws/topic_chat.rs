//! A turn in a topic's own chat (`docs/TOPICS_CONTRACT.md` section 11): what the model is told
//! about the topic, and the topic its frames name so an app can light that topic's dot.

use hq_db::Database;
use serde_json::{Value, json};

/// The topic brief for a turn in a topic chat; `None` in any other chat, or when it cannot be read.
pub(super) fn brief(
    db: &Database,
    thread_id: &str,
) -> Option<hq_agent::fold::topic_card::TopicCard> {
    db.with_conn(|c| {
        let Some(topic) = hq_db::topics::chat::topic_of(c, thread_id)? else {
            return Ok(None);
        };
        Ok(
            hq_db::topics::card::for_topic_chat(c, thread_id)?.map(|text| {
                hq_agent::fold::topic_card::TopicCard {
                    text,
                    topic_id: topic.id,
                }
            }),
        )
    })
    .inspect_err(|e| tracing::warn!(thread_id, "no topic brief: {e:#}"))
    .ok()
    .flatten()
}

/// The topic whose own chat `thread_id` is, sent on `turn_start` and `turn_end` so a client
/// files the frame under it.
pub(super) fn of(db: &Database, thread_id: Option<&str>) -> Value {
    let topic = thread_id.and_then(|t| {
        db.with_conn(|c| hq_db::topics::chat::topic_of(c, t))
            .ok()
            .flatten()
    });
    topic.map_or(Value::Null, |t| json!(t.as_ref()))
}
