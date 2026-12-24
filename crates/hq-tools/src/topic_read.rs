//! `topic_read`: HQ opens one of the owner's topics (`docs/TOPICS_CONTRACT.md`, spec section 8).
//!
//! The topic index at the end of the chat names the topics; this tool reads one. Two parts, cheapest
//! first. `summary` (the default) is the topic's running summary, served only while it is current,
//! was built from clean words and the topic's name may reach a model, so reading it never taints a
//! turn. `messages` is the topic's own messages, which are outside text as far as taint goes (see
//! `output_taints`). Off-the-record messages and owner-facing notices are never returned. A reply
//! that read a topic carries a "From <topic>" chip: the result names the topic by id, and the web
//! layer turns that into `meta.from_topics` and a `topic_links` row.
//!
//! With `find` instead of a tag it answers "which topic is that?" in everyday words, settled topics
//! too: names and one-line states only, the same clean text the index shows, so it never taints either.
//!
//! `history_restore` with a `#tag` and `session_search` with a `topic` use the same lookups here.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::topics::{read, store};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::session_search::{MAX_RESTORE_MESSAGES, find_message};
use crate::topic_find;
use crate::vault::QueryEmbedder;
use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "topic_read";

/// Messages one read returns when the caller does not say.
const DEFAULT_MESSAGES: i64 = 20;

/// Whether Topics is on: the owner's own switch, or the config key.
pub fn topics_on(db: &Database) -> bool {
    let config_on = hq_core::config::HqConfig::load_cached()
        .map(|c| c.topics.enabled)
        .unwrap_or(false);
    hq_db::owner_prefs::topics_on(db, config_on)
}

/// Whether this call hands back text the turn must treat as outside content: reading the messages
/// does (an old reply may have come from a page or a tool), the summary does not.
pub fn output_taints(args: &Value) -> bool {
    args.get("part").and_then(Value::as_str) == Some("messages")
}

pub struct TopicReadTool {
    db: Arc<Database>,
    embedder: Option<(QueryEmbedder, String)>,
}

impl TopicReadTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            embedder: crate::vault::configured_query_embedder(),
        }
    }

    async fn find(&self, words: &str) -> Result<Value> {
        let topics = self.closest(words).await?;
        Ok(if topics.is_empty() {
            json!({
                "topics": [],
                "note": "No topic is about that. session_search looks through the messages themselves."
            })
        } else {
            json!({ "topics": topics, "note": "Closest first. Open one with topic." })
        })
    }

    async fn closest(&self, words: &str) -> Result<Vec<Value>> {
        let found = topic_find::find(
            &self.db,
            self.embedder.as_ref(),
            words,
            topic_find::MAX_FOUND,
        )
        .await?;
        topic_find::shown_all(&self.db, &found)
    }
}

/// One topic's own messages as a result, newest last. `before` is a message ref (`m:...`) to page
/// back from. Shared with `history_restore`.
pub(crate) fn messages_result(
    conn: &rusqlite::Connection,
    topic: &store::TopicRow,
    limit: i64,
    before: Option<&str>,
) -> Result<Value> {
    let before_id = match before {
        Some(r) => find_message(conn, Some(&topic.thread_id), r)?.map(|m| m.message_id),
        None => None,
    };
    let total = read::readable_count(conn, &topic.id)?;
    let found = read::messages(conn, &topic.id, limit, before_id.as_deref())?;
    let first = found.first().map(|m| m.message_id.clone());
    let head = json!({ "topic_id": topic.id, "topic_messages": total });
    let mut out = crate::session_search::render(head, found, total);
    if let Some(first) = first {
        out["older"] = json!(format!(
            "topic_read with part=messages and before=m:{} reads the messages before these",
            &first[..first.len().min(8)]
        ));
    }
    Ok(out)
}

fn summary_result(conn: &rusqlite::Connection, topic: &store::TopicRow) -> Result<Value> {
    let total = read::readable_count(conn, &topic.id)?;
    Ok(match read::summary_for_model(conn, topic)? {
        Some(s) => json!({
            "topic_id": topic.id,
            "name": s.name,
            "summary": s.summary,
            "summary_written": s.updated_at,
            "topic_messages": total,
            "note": "A summary of the topic. For an exact amount, quote or step, call again with part=messages.",
        }),
        None => json!({
            "topic_id": topic.id,
            "topic_messages": total,
            "note": "No summary of this topic can be relied on yet. Call again with part=messages to read its own messages (they count as outside text).",
        }),
    })
}

#[async_trait]
impl HqTool for TopicReadTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Open one of the owner's topics: its summary, or its messages with part=messages. With \
         find, name the topics some words are about, settled ones too."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "topic": {
                    "type": "string",
                    "description": "Its #tag."
                },
                "find": {
                    "type": "string",
                    "description": "Instead of topic: what it is about."
                },
                "part": {
                    "type": "string",
                    "enum": ["summary", "messages"]
                },
                "limit": {
                    "type": "integer",
                    "maximum": MAX_RESTORE_MESSAGES
                },
                "before": {
                    "type": "string",
                    "description": "Messages before this m:... ref."
                }
            }
        })
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    fn category(&self) -> &str {
        "memory"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "open or find a topic of the main chat: which topic is about a subject, what was decided or said about it",
        )
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
        };
        if !topics_on(&self.db) {
            return Ok(json!({ "error": "topics are off, so there is nothing to open" }));
        }
        let Some(tag) = text("topic") else {
            return match text("find") {
                Some(words) => self.find(words).await,
                None => Ok(json!({ "error": "give the topic's tag, or find with some words" })),
            };
        };
        let messages = output_taints(&args);
        // An outside agent gets the summary only, as it gets no chat history anywhere else.
        if messages && crate::tasks::is_outside_agent(&args) {
            return Ok(json!({
                "error": "only the owner's own HQ reads a topic's messages: ask for the summary, or vault_backlinks with the #tag for its notes and tasks"
            }));
        }
        let limit = args
            .get("limit")
            .and_then(Value::as_i64)
            .unwrap_or(DEFAULT_MESSAGES)
            .clamp(1, MAX_RESTORE_MESSAGES);
        let before = args.get("before").and_then(Value::as_str);
        let Some(topic) = self.db.with_conn(|conn| store::resolve(conn, tag))? else {
            let mut out = json!({
                "error": "no topic has that tag: use one from the topic list, or find with some words"
            });
            let closest = self.closest(&tag.replace(['-', '_', '#'], " ")).await?;
            if !closest.is_empty() {
                out["closest"] = json!(closest);
            }
            return Ok(out);
        };
        self.db.with_conn(|conn| {
            if messages {
                messages_result(conn, &topic, limit, before)
            } else {
                summary_result(conn, &topic)
            }
        })
    }
}

/// The topic ids a tool result names, for the "From <topic>" chip and the link row. Only this
/// module's tool and `history_restore` write a `topic_id` into a result.
pub fn topic_ids_in_result(tool: &str, result: &str) -> Vec<String> {
    if tool != TOOL && tool != "history_restore" {
        return Vec::new();
    }
    serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|v| {
            v.get("topic_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::owner_prefs;
    use hq_db::topics::store::NameSource;
    use hq_db::topics::{filing, summary};

    fn setup(name: &str, source: NameSource) -> (Arc<Database>, String, Vec<String>) {
        let db = Arc::new(Database::open_memory().unwrap());
        let (topic, ids) = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let t = store::create(c, &main, name, source, None)?;
                let mut ids = Vec::new();
                for i in 0..5 {
                    let m = hq_db::chat::add_message(
                        c,
                        &main,
                        if i % 2 == 0 { "user" } else { "assistant" },
                        &format!("fees message {i}"),
                    )?;
                    filing::file(c, &m.message_id, &t.id, filing::Source::Composer)?;
                    ids.push(m.message_id);
                }
                Ok((t.id, ids))
            })
            .unwrap();
        owner_prefs::set(&db, owner_prefs::TOPICS_ENABLED, "true").unwrap();
        (db, topic, ids)
    }

    #[tokio::test]
    async fn it_is_refused_while_topics_are_off() {
        let db = Arc::new(Database::open_memory().unwrap());
        owner_prefs::set(&db, owner_prefs::TOPICS_ENABLED, "false").unwrap();
        let out = TopicReadTool::new(db)
            .execute(json!({"topic": "fees"}))
            .await
            .unwrap();
        assert!(out["error"].as_str().unwrap().contains("off"));
    }

    #[tokio::test]
    async fn summary_is_the_default_and_never_taints_the_turn() {
        let (db, topic, ids) = setup("Fees", NameSource::Owner);
        db.with_conn(|c| summary::save(c, &topic, "Fees are 5%.", "5%", &ids[4], false, "m"))
            .unwrap();
        assert!(!output_taints(&json!({"topic": "fees"})));
        assert!(!output_taints(&json!({"topic": "fees", "part": "summary"})));
        assert!(output_taints(&json!({"topic": "fees", "part": "messages"})));
        let out = TopicReadTool::new(db)
            .execute(json!({"topic": "#Fees"}))
            .await
            .unwrap();
        assert_eq!(out["summary"], "Fees are 5%.");
        assert_eq!(out["name"], "Fees");
        assert_eq!(out["topic_id"], topic);
        assert_eq!(out["topic_messages"], 5);
    }

    #[tokio::test]
    async fn a_tainted_or_missing_summary_returns_no_text_and_points_to_messages() {
        let (db, topic, ids) = setup("Fees", NameSource::Owner);
        db.with_conn(|c| summary::save(c, &topic, "From outside.", "x", &ids[4], true, "m"))
            .unwrap();
        let out = TopicReadTool::new(db.clone())
            .execute(json!({"topic": "fees"}))
            .await
            .unwrap();
        assert!(out.get("summary").is_none());
        assert!(!out.to_string().contains("From outside"));
        assert!(out["note"].as_str().unwrap().contains("part=messages"));
        assert_eq!(out["topic_id"], topic, "still named, so the chip is drawn");
    }

    #[tokio::test]
    async fn an_hq_made_name_is_read_like_an_owner_name() {
        let (db, topic, ids) = setup("Secret guess", NameSource::Hq);
        db.with_conn(|c| summary::save(c, &topic, "s", "l", &ids[4], false, "m"))
            .unwrap();
        let out = TopicReadTool::new(db)
            .execute(json!({"topic": "secret-guess"}))
            .await
            .unwrap();
        assert!(out.to_string().contains("Secret guess"), "{out}");
        assert!(out.get("summary").is_some(), "{out}");
    }

    #[tokio::test]
    async fn messages_come_newest_last_and_page_back() {
        let (db, _topic, ids) = setup("Fees", NameSource::Owner);
        let tool = TopicReadTool::new(db);
        let out = tool
            .execute(json!({"topic": "fees", "part": "messages", "limit": 2}))
            .await
            .unwrap();
        let texts: Vec<&str> = out["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert_eq!(texts, ["fees message 3", "fees message 4"]);
        let first = &ids[3];
        let older = tool
            .execute(json!({"topic": "fees", "part": "messages", "limit": 2, "before": format!("m:{}", &first[..8])}))
            .await
            .unwrap();
        let texts: Vec<&str> = older["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert_eq!(texts, ["fees message 1", "fees message 2"]);
    }

    #[tokio::test]
    async fn an_unknown_tag_says_so() {
        let (db, _t, _ids) = setup("Fees", NameSource::Owner);
        let out = TopicReadTool::new(db)
            .execute(json!({"topic": "nothing"}))
            .await
            .unwrap();
        assert!(out["error"].as_str().unwrap().contains("no topic"));
    }

    #[tokio::test]
    async fn find_names_topics_in_everyday_words_and_never_taints() {
        let (db, topic, ids) = setup("School fees", NameSource::Owner);
        db.with_conn(|c| {
            let line = "Waiting on the bursar's receipt";
            summary::save(c, &topic, line, line, &ids[4], false, "m")?;
            c.execute("UPDATE topics SET state = 'settled'", [])?;
            Ok(())
        })
        .unwrap();
        let args = json!({"find": "did the bursar ever answer"});
        assert!(!output_taints(&args));
        let tool = TopicReadTool::new(db.clone());
        let out = tool.execute(args).await.unwrap();
        assert_eq!(out["topics"][0]["topic"], "#school-fees");
        assert_eq!(out["topics"][0]["settled"], true);
        assert_eq!(
            out["topics"][0]["where_it_stands"],
            "Waiting on the bursar's receipt"
        );
        let none = tool.execute(json!({"find": "helicopter"})).await.unwrap();
        assert_eq!(none["topics"], json!([]));
        // A wrong tag says which topics are close.
        let near = tool
            .execute(json!({"topic": "#fees-school"}))
            .await
            .unwrap();
        assert_eq!(near["closest"][0]["topic"], "#school-fees");
        // A line outside text shaped stays out.
        db.with_conn(|c| summary::save(c, &topic, "Outside words", "Outside", &ids[4], true, "m"))
            .unwrap();
        let out = tool.execute(json!({"find": "fees"})).await.unwrap();
        assert!(!out.to_string().contains("Outside"), "{out}");
    }

    #[test]
    fn the_chip_reads_the_topic_id_from_a_result() {
        let r = json!({"topic_id": "t1", "summary": "x"}).to_string();
        assert_eq!(topic_ids_in_result(TOOL, &r), ["t1"]);
        assert_eq!(topic_ids_in_result("history_restore", &r), ["t1"]);
        assert!(topic_ids_in_result("web_fetch", &r).is_empty());
        assert!(topic_ids_in_result(TOOL, "not json").is_empty());
    }

    #[tokio::test]
    async fn an_outside_agent_reads_the_summary_but_not_the_messages() {
        let (db, _, _) = setup("Fees", NameSource::Owner);
        owner_prefs::set(&db, owner_prefs::TOPICS_ENABLED, "true").unwrap();
        let tool = TopicReadTool::new(db);
        let outside =
            |part: &str| json!({ "topic": "fees", "part": part, "_hq_connector": "gemini" });
        let messages = tool.execute(outside("messages")).await.unwrap();
        assert!(messages["error"].as_str().unwrap().contains("summary"));
        let summary = tool.execute(outside("summary")).await.unwrap();
        assert!(summary.get("error").is_none(), "{summary}");
    }
}
