//! Which of the owner's topics some words are about, for `topic_read` (`find`), `session_search`
//! (`topics`) and `send_to_topic` (a tag that names none). The ranking is `hq_db::topics::find`; this
//! module adds the meaning of the words, made on the device, and decides what of a topic a model may
//! be shown: a name `topics::trust` allows, and the summary line only when no outside text shaped it.

use std::sync::Arc;

use anyhow::Result;
use hq_db::Database;
use hq_db::topics::find::{self, Found, Meaning};
use hq_db::topics::store::TopicRow;
use hq_db::topics::wire::TopicState;
use hq_db::topics::{route, summary, trust};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::vault::QueryEmbedder;

/// Most topics given their meaning in one search, so a first run over many spreads over a few.
const MAX_EMBEDS: usize = 12;
/// Most topics one search names.
pub const MAX_FOUND: usize = 5;

/// The topics `text` is about, best first. Without an embedder, or when it fails, words decide.
pub async fn find(
    db: &Arc<Database>,
    embedder: Option<&(QueryEmbedder, String)>,
    text: &str,
    limit: usize,
) -> Result<Vec<Found>> {
    let meaning = match embedder {
        Some((embed, model)) => match embed(text.to_string()).await {
            Ok(vector) => {
                give_topics_meaning(db, embed, model).await;
                Some((vector, model.as_str()))
            }
            Err(e) => {
                tracing::debug!("topic search: no meaning for the words: {e:#}");
                None
            }
        },
        None => None,
    };
    let meaning = meaning
        .as_ref()
        .map(|(vector, model)| Meaning { vector, model });
    db.with_conn(|c| find::find(c, text, meaning, limit))
}

/// Embeds the topics that changed since they were last embedded. A failure leaves them to be found
/// by their words.
async fn give_topics_meaning(db: &Arc<Database>, embed: &QueryEmbedder, model: &str) {
    let sigs = db.with_conn(|c| match hq_db::chat::find_main_thread(c)? {
        Some(main) => route::signatures(c, &main.thread_id, model),
        None => Ok(Vec::new()),
    });
    let missing = sigs
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.vector.is_none())
        .take(MAX_EMBEDS);
    for sig in missing {
        let saved = match embed(sig.text.clone()).await {
            Ok(v) => db.with_conn(|c| route::save_vector(c, &sig.topic_id, model, &sig.hash, &v)),
            Err(e) => Err(e),
        };
        if let Err(e) = saved {
            tracing::debug!(topic = sig.topic_id, "topic search: no meaning kept: {e:#}");
            return;
        }
    }
}

/// One topic as a model may see it, or `None` when its name came from outside.
pub fn shown(conn: &Connection, topic: &TopicRow) -> Result<Option<Value>> {
    let Some(name) = trust::model_name(conn, topic)? else {
        return Ok(None);
    };
    let mut v = json!({
        "topic": format!("#{}", topic.tag),
        "name": name,
        "last_activity": topic.last_activity_at,
    });
    if topic.state == TopicState::Settled {
        v["settled"] = json!(true);
    }
    if let Some(s) = summary::valid(conn, &topic.id)?.filter(|s| !s.tainted)
        && !s.line.trim().is_empty()
    {
        v["where_it_stands"] = json!(s.line);
    }
    Ok(Some(v))
}

/// What was found, as a model may see it.
pub fn shown_all(db: &Database, found: &[Found]) -> Result<Vec<Value>> {
    db.with_conn(|c| {
        let mut out = Vec::new();
        for f in found {
            if let Some(mut v) = shown(c, &f.topic)? {
                if f.said > 0 {
                    v["matching_messages"] = json!(f.said);
                }
                out.push(v);
            }
        }
        Ok(out)
    })
}
