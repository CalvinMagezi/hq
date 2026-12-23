//! `topic_manage`: HQ tidies the owner's topics when asked (`docs/TOPICS_CONTRACT.md`, spec R6).
//!
//! Five actions, none of which moves or deletes a message:
//!
//! * `fold`: put messages (by `m:...` ref) into a topic as one card, an existing tag or a new name;
//! * `suggest`: post the one-tap offer "fold these into a topic?" (`meta.fold_offer`), nothing
//!   changes until the owner taps;
//! * `unfold`: take a topic's cards apart so its messages show again;
//! * `settle`: put a quiet topic back into the chat under its `#tag` (refused while something of it
//!   waits on the owner, a helper is running, a task is in progress, or the owner kept it open);
//! * `bring_back`: a settled topic returns as a card.
//!
//! Every change is a topic event with actor `hq`, so the owner's Undo works exactly as for their
//! own folds. A topic HQ makes carries an HQ-made name, which a model sees as one short
//! plain line (`hq_db::topics::trust`). `fold`, `suggest` and `settle` file messages, hide a topic or put
//! words on the owner's screen, so governance refuses them once the chat has read outside text
//! (`governance::tainted_calls::topic_refusal`); a helper or an outside caller never gets here.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::topics::actions::{self, Actor, Ctx};
use hq_db::topics::wire::Target;
use hq_db::topics::{loose, settle, store};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::session_search::find_message;
use crate::topic_read::topics_on;
use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "topic_manage";

/// Most messages one fold or offer names.
pub const MAX_MESSAGES: usize = 60;

/// Whether this call files messages, hides a topic or puts words on the owner's screen, which a
/// chat that read outside text may not do. Unfolding and bringing back only show more.
pub fn needs_clean_chat(args: &Value) -> bool {
    matches!(
        args.get("action").and_then(Value::as_str),
        Some("fold" | "suggest" | "settle")
    )
}

/// A helper or an outside caller (the connector, an ask from another program) is not the owner's
/// chat.
fn from_outside(args: &Value) -> bool {
    ["_hq_caller_session", "_hq_connector"].iter().any(|k| {
        args.get(*k)
            .is_some_and(|v| v.as_str().is_none_or(|s| !s.is_empty()))
    })
}

pub struct TopicManageTool {
    db: Arc<Database>,
}

impl TopicManageTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

fn outcome(o: &actions::Outcome, what: &str) -> Value {
    let topic = o.topics.first();
    json!({
        "done": what,
        "topic": topic.map(|t| t.tag.clone()),
        "undo": "the owner can undo this from the card or the topic's page",
        "event": o.event_id,
    })
}

/// Remembers the move against the turn that made it, so that reply's Undo can take it back.
/// The session comes from the runtime's own argument, never from anything the model wrote.
fn note_for_undo(conn: &rusqlite::Connection, args: &Value, o: &actions::Outcome) {
    if let (Some(event), false) = (o.event_id, o.replay) {
        let _ = hq_db::turn_actions::record_for_call(
            conn,
            args,
            hq_db::turn_actions::KIND_TOPIC,
            &event.to_string(),
        );
    }
}

fn refused(e: &actions::ActionError) -> Value {
    let why = match e.code() {
        "unknown_topic" => "no topic has that tag: use one from the topic list",
        "bad_messages" => {
            "some of those messages cannot be put in a topic (not in the main chat, off the record, or a message that was removed)"
        }
        "bad_name" => "a topic name needs 1 to 80 characters",
        "not_settled" => "that topic is not settled",
        "not_open" => "that topic is already settled",
        "not_folded" => "nothing of that topic is folded",
        other => other,
    };
    json!({ "error": why })
}

/// The message refs a call names, as ids in the main chat.
fn resolve_messages(
    conn: &rusqlite::Connection,
    args: &Value,
) -> Result<std::result::Result<Vec<String>, Value>> {
    let refs: Vec<&str> = args
        .get("messages")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if refs.is_empty() {
        return Ok(Err(
            json!({ "error": "name the messages as m:... refs (from session_search or topic_read)" }),
        ));
    }
    if refs.len() > MAX_MESSAGES {
        return Ok(Err(
            json!({ "error": format!("at most {MAX_MESSAGES} messages at a time") }),
        ));
    }
    let main = hq_db::chat::main_thread(conn)?.thread_id;
    let mut ids: Vec<String> = Vec::new();
    let mut unknown = Vec::new();
    for r in refs {
        match find_message(conn, Some(&main), r)? {
            Some(m) if !ids.contains(&m.message_id) => ids.push(m.message_id),
            Some(_) => {}
            None => unknown.push(r.to_string()),
        }
    }
    if !unknown.is_empty() {
        return Ok(Err(
            json!({ "error": "no such message in the main chat", "refs": unknown }),
        ));
    }
    // The chat's own order, so a card and an offer read oldest first.
    ids.sort_by_key(|id| {
        conn.query_row(
            "SELECT created_at || printf('%012d', rowid) FROM chat_messages WHERE message_id = ?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_default()
    });
    Ok(Ok(ids))
}

fn hq_ctx() -> Ctx<'static> {
    Ctx {
        actor: Actor::Hq,
        op: None,
    }
}

impl TopicManageTool {
    /// Why this call cannot do anything, or `None`. Reads only.
    fn problem(&self, args: &Value) -> Result<Option<Value>> {
        if from_outside(args) {
            return Ok(Some(json!({
                "error": "only the owner's own chat tidies their topics; a helper or an outside caller may not"
            })));
        }
        if !topics_on(&self.db) {
            return Ok(Some(
                json!({ "error": "topics are off, so there is nothing to tidy" }),
            ));
        }
        let given = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        self.db.with_conn(|conn| {
            let unknown_topic = |tag: &str| -> Result<Option<Value>> {
                Ok(match store::resolve(conn, tag)? {
                    Some(_) => None,
                    None => Some(refused(&actions::ActionError::UnknownTopic)),
                })
            };
            Ok(match given("action").unwrap_or_default() {
                action @ ("fold" | "suggest") => match resolve_messages(conn, args)? {
                    Err(problem) => Some(problem),
                    Ok(_) if action == "suggest" => given("name")
                        .is_none()
                        .then(|| json!({ "error": "suggest needs a short name for the topic" })),
                    Ok(_) => match (given("topic"), given("name")) {
                        (Some(tag), _) => unknown_topic(tag)?,
                        (None, Some(_)) => None,
                        (None, None) => Some(
                            json!({ "error": "give a topic tag, or a name for a new topic" }),
                        ),
                    },
                },
                "unfold" | "settle" | "bring_back" => match given("topic") {
                    Some(tag) => unknown_topic(tag)?,
                    None => Some(json!({ "error": "name the topic by its tag" })),
                },
                _ => Some(
                    json!({ "error": "action must be fold, suggest, unfold, settle or bring_back" }),
                ),
            })
        })
    }
}

#[async_trait]
impl HqTool for TopicManageTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Tidy the owner's topics when they ask: fold messages into a topic, suggest a fold for them \
         to tap, unfold, settle a quiet topic, or bring a settled one back."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["fold", "suggest", "unfold", "settle", "bring_back"]
                },
                "topic": {
                    "type": "string",
                    "description": "The topic's tag from the list (the # is optional). fold: omit to make a new topic with name."
                },
                "name": {
                    "type": "string",
                    "description": "fold or suggest: a short plain name for a new topic."
                },
                "messages": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "fold or suggest: message refs (m:...) in the main chat, at most 60."
                }
            },
            "required": ["action"]
        })
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    fn category(&self) -> &str {
        "memory"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("fold, unfold, settle or bring back a topic of the main chat, or suggest a fold")
    }

    fn is_read_only(&self) -> bool {
        false
    }

    /// Before any card: a fold with no messages, or of a topic that does not exist, is not put to
    /// the owner. A store that cannot be read says nothing here; the call itself will.
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        let problem = self.problem(args).ok().flatten();
        hq_core::types::ValidationResult::unless(
            problem.map(|p| p["error"].as_str().unwrap_or_default().to_string()),
        )
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(problem) = self.problem(&args)? {
            return Ok(problem);
        }
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let action = text("action").unwrap_or_default();
        self.db.with_conn(|conn| {
            let main = hq_db::chat::main_thread(conn)?.thread_id;
            match action {
                "fold" => {
                    let ids = match resolve_messages(conn, &args)? {
                        Ok(ids) => ids,
                        Err(e) => return Ok(e),
                    };
                    let into = match (text("topic"), text("name")) {
                        (Some(tag), _) => match store::resolve(conn, tag)? {
                            Some(t) => Target::Topic { id: t.id },
                            None => return Ok(refused(&actions::ActionError::UnknownTopic)),
                        },
                        (None, Some(name)) => Target::New { name: name.into() },
                        (None, None) => {
                            return Ok(json!({ "error": "give a topic tag, or a name for a new topic" }));
                        }
                    };
                    Ok(match actions::fold(conn, &ids, &into, hq_ctx()) {
                        Ok(o) => {
                            note_for_undo(conn, &args, &o);
                            outcome(&o, &format!("folded {} messages", ids.len()))
                        }
                        Err(e) => refused(&e),
                    })
                }
                "suggest" => {
                    let ids = match resolve_messages(conn, &args)? {
                        Ok(ids) => ids,
                        Err(e) => return Ok(e),
                    };
                    let Some(name) = text("name") else {
                        return Ok(json!({ "error": "suggest needs a short name for the topic" }));
                    };
                    Ok(if loose::post_offer(conn, &main, name, &ids)? {
                        json!({ "done": "offered", "note": "the owner sees one line with Fold and Not now; nothing changes until they tap" })
                    } else {
                        json!({ "error": "no offer posted: the name is not usable, or one was already offered today or for this name" })
                    })
                }
                "unfold" | "settle" | "bring_back" => {
                    let Some(tag) = text("topic") else {
                        return Ok(json!({ "error": "name the topic by its tag" }));
                    };
                    let Some(topic) = store::resolve(conn, tag)? else {
                        return Ok(refused(&actions::ActionError::UnknownTopic));
                    };
                    if action == "settle"
                        && let Some(hold) = settle::hold(conn, &topic)?
                    {
                        let why = match hold {
                            settle::Hold::KeptOpen => "the owner kept it open",
                            settle::Hold::NeedsOwner => "something of it waits on the owner",
                            settle::Hold::HelperRunning => "a helper of it is running",
                            settle::Hold::TaskInProgress => "one of its tasks is in progress",
                        };
                        return Ok(json!({ "error": format!("not settled: {why}") }));
                    }
                    let done = match action {
                        "unfold" => actions::unfold(conn, &topic.id, hq_ctx()),
                        "settle" => actions::settle(conn, &topic.id, hq_ctx()),
                        _ => actions::bring_back(conn, &topic.id, hq_ctx()),
                    };
                    Ok(match done {
                        Ok(o) => {
                            note_for_undo(conn, &args, &o);
                            outcome(&o, action)
                        }
                        Err(e) => refused(&e),
                    })
                }
                _ => Ok(json!({ "error": "action must be fold, suggest, unfold, settle or bring_back" })),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::topics::filing;
    use hq_db::topics::store::NameSource;

    fn chat(n: usize) -> (Arc<Database>, Vec<String>) {
        let db = Arc::new(Database::open_memory().unwrap());
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        let ids = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                (0..n)
                    .map(|i| {
                        let m = hq_db::chat::add_message(c, &main, "user", &format!("line {i}"))?;
                        c.execute(
                            "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
                            rusqlite::params![
                                format!("2026-12-01T10:{i:02}:00+00:00"),
                                m.message_id
                            ],
                        )?;
                        Ok(m.message_id)
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .unwrap();
        (db, ids)
    }

    fn refs(ids: &[String], which: &[usize]) -> Vec<String> {
        which
            .iter()
            .map(|i| format!("m:{}", &ids[*i][..8]))
            .collect()
    }

    #[tokio::test]
    async fn a_move_in_a_chat_turn_is_remembered_for_that_replys_undo_and_one_outside_is_not() {
        let (db, ids) = chat(4);
        let tool = TopicManageTool::new(db.clone());
        let out = tool
            .execute(json!({
                "action": "fold", "name": "Laptop", "messages": refs(&ids, &[0, 1]),
                hq_db::turn_actions::SESSION_ARG: "s-turn",
            }))
            .await
            .unwrap();
        let event = out["event"].as_i64().unwrap().to_string();
        db.with_conn(|c| {
            let m = hq_db::chat::main_thread(c)?.thread_id;
            let msg = hq_db::chat::add_message(c, &m, "user", "tidy")?;
            hq_db::turn_sessions::record(c, "s-turn", &msg.message_id)?;
            let acts = hq_db::turn_actions::for_message(c, &msg.message_id)?;
            assert_eq!(acts.len(), 1);
            assert_eq!(
                (acts[0].kind.as_str(), acts[0].reference.as_str()),
                ("topic", event.as_str())
            );
            Ok(())
        })
        .unwrap();
        // With no session argument there is no turn to remember it against.
        let n: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM turn_actions", [], |r| r.get(0))?))
            .unwrap();
        tool.execute(json!({"action": "fold", "name": "Other", "messages": refs(&ids, &[2, 3])}))
            .await
            .unwrap();
        let after: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM turn_actions", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!((n, after), (1, 1));
    }

    #[tokio::test]
    async fn a_call_that_cannot_work_is_refused_before_anyone_is_asked() {
        use hq_core::types::ValidationResult;
        let (db, ids) = chat(3);
        let tool = TopicManageTool::new(db.clone());
        for (args, why) in [
            (json!({"action": "fold", "name": "Shop"}), "m:"),
            (
                json!({"action": "fold", "messages": refs(&ids, &[0])}),
                "give a topic tag",
            ),
            (json!({"action": "settle"}), "name the topic"),
            (json!({"action": "unfold", "topic": "no-such"}), "topic"),
        ] {
            match tool.validate(&args).await {
                ValidationResult::Err { message, .. } => {
                    assert!(message.contains(why), "{args}: {message}");
                }
                ok => panic!("{args} passed: {ok:?}"),
            }
        }
        let good = json!({"action": "fold", "name": "Shop", "messages": refs(&ids, &[0])});
        assert_eq!(tool.validate(&good).await, ValidationResult::ok());
        db.with_conn(|c| {
            assert!(
                store::list(c, None, None, 10)?.is_empty(),
                "checking folds nothing"
            );
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn it_folds_into_a_new_topic_named_by_hq_and_the_owner_can_undo_it() {
        let (db, ids) = chat(6);
        let tool = TopicManageTool::new(db.clone());
        let out = tool
            .execute(
                json!({"action": "fold", "name": "Shop site", "messages": refs(&ids, &[1, 2, 3])}),
            )
            .await
            .unwrap();
        assert_eq!(out["done"], "folded 3 messages", "{out}");
        let topic = out["topic"].as_str().unwrap().to_string();
        db.with_conn(|c| {
            let t = store::resolve(c, &topic)?.unwrap();
            assert_eq!(t.name_source, NameSource::Hq, "a topic HQ makes carries an HQ-made name");
            let (actor, by): (String, String) = c.query_row(
                "SELECT (SELECT actor FROM topic_events ORDER BY id DESC LIMIT 1), folded_by FROM topic_folds",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((actor.as_str(), by.as_str()), ("hq", "hq"));
            let source: String = c.query_row(
                "SELECT DISTINCT source FROM topic_messages",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(source, "classifier");
            // The owner's Undo takes it back whole.
            let event = out["event"].as_i64().unwrap();
            actions::undo(c, event, Ctx::owner(None)).map_err(|e| anyhow::anyhow!("{e:?}"))?;
            assert!(store::list(c, None, None, 10)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn it_folds_into_an_existing_topic_and_unfolds_it_again() {
        let (db, ids) = chat(6);
        let tag = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let t = store::create(c, &main, "Fees", NameSource::Owner, None)?;
                filing::file(c, &ids[0], &t.id, filing::Source::Composer)?;
                Ok(t.tag)
            })
            .unwrap();
        let tool = TopicManageTool::new(db.clone());
        let out = tool
            .execute(json!({"action": "fold", "topic": tag, "messages": refs(&ids, &[0, 1])}))
            .await
            .unwrap();
        assert_eq!(out["topic"], "fees", "{out}");
        let again = tool
            .execute(json!({"action": "unfold", "topic": "fees"}))
            .await
            .unwrap();
        assert_eq!(again["done"], "unfold", "{again}");
        let none = tool
            .execute(json!({"action": "unfold", "topic": "fees"}))
            .await
            .unwrap();
        assert!(
            none["error"]
                .as_str()
                .unwrap()
                .contains("nothing of that topic is folded")
        );
    }

    #[tokio::test]
    async fn settle_waits_for_nothing_to_hold_the_topic_and_bring_back_reverses_it() {
        let (db, ids) = chat(4);
        let tag = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let t = store::create(c, &main, "Fees", NameSource::Owner, None)?;
                filing::file(c, &ids[0], &t.id, filing::Source::Composer)?;
                c.execute("UPDATE topics SET kept_open = 1 WHERE id = ?1", [&t.id])?;
                Ok(t.tag)
            })
            .unwrap();
        let tool = TopicManageTool::new(db.clone());
        let held = tool
            .execute(json!({"action": "settle", "topic": tag}))
            .await
            .unwrap();
        assert!(
            held["error"].as_str().unwrap().contains("kept it open"),
            "{held}"
        );
        db.with_conn(|c| Ok(c.execute("UPDATE topics SET kept_open = 0", [])?))
            .unwrap();
        let done = tool
            .execute(json!({"action": "settle", "topic": tag}))
            .await
            .unwrap();
        assert_eq!(done["done"], "settle", "{done}");
        let back = tool
            .execute(json!({"action": "bring_back", "topic": tag}))
            .await
            .unwrap();
        assert_eq!(back["done"], "bring_back", "{back}");
        let again = tool
            .execute(json!({"action": "bring_back", "topic": tag}))
            .await
            .unwrap();
        assert!(again["error"].as_str().unwrap().contains("not settled"));
    }

    #[tokio::test]
    async fn a_suggestion_is_an_offer_the_owner_must_tap_and_comes_once_a_day() {
        let (db, ids) = chat(8);
        let tool = TopicManageTool::new(db.clone());
        let args = json!({"action": "suggest", "name": "Shop site", "messages": refs(&ids, &[2, 3, 4, 5])});
        let out = tool.execute(args.clone()).await.unwrap();
        assert_eq!(out["done"], "offered", "{out}");
        let (kind, folds): (String, i64) = db
            .with_conn(|c| {
                let kind = c.query_row(
                    "SELECT json_extract(meta, '$.notice.kind') FROM chat_messages ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?;
                let folds = c.query_row("SELECT COUNT(*) FROM topic_folds", [], |r| r.get(0))?;
                Ok((kind, folds))
            })
            .unwrap();
        assert_eq!((kind.as_str(), folds), ("fold_offer", 0));
        let twice = tool.execute(args).await.unwrap();
        assert!(twice["error"].as_str().unwrap().contains("already offered"));
    }

    #[tokio::test]
    async fn bad_input_changes_nothing() {
        let (db, ids) = chat(4);
        let tool = TopicManageTool::new(db.clone());
        for (args, expect) in [
            (json!({"action": "fold", "name": "X"}), "name the messages"),
            (
                json!({"action": "fold", "messages": refs(&ids, &[0])}),
                "give a topic tag",
            ),
            (
                json!({"action": "fold", "name": "X", "messages": ["m:deadbeef"]}),
                "no such message",
            ),
            (
                json!({"action": "fold", "topic": "nope", "messages": refs(&ids, &[0])}),
                "no topic has that tag",
            ),
            (
                json!({"action": "settle", "topic": "nope"}),
                "no topic has that tag",
            ),
            (json!({"action": "dance"}), "action must be"),
        ] {
            let out = tool.execute(args.clone()).await.unwrap();
            assert!(
                out["error"].as_str().unwrap_or_default().contains(expect),
                "{args}: {out}"
            );
        }
        let n: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM topic_events", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn a_helper_an_outside_caller_and_topics_off_are_refused() {
        let (db, ids) = chat(4);
        let tool = TopicManageTool::new(db.clone());
        let base = json!({"action": "fold", "name": "X", "messages": refs(&ids, &[0, 1])});
        for key in ["_hq_caller_session", "_hq_connector"] {
            let mut args = base.clone();
            args[key] = json!("someone");
            let out = tool.execute(args).await.unwrap();
            assert!(
                out["error"]
                    .as_str()
                    .unwrap()
                    .contains("only the owner's own chat"),
                "{key}"
            );
        }
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
        let off = tool.execute(base).await.unwrap();
        assert!(off["error"].as_str().unwrap().contains("off"));
    }

    #[test]
    fn only_what_hides_or_files_needs_a_chat_that_has_read_nothing_outside() {
        for a in ["fold", "suggest", "settle"] {
            assert!(needs_clean_chat(&json!({"action": a})), "{a}");
        }
        for a in ["unfold", "bring_back"] {
            assert!(!needs_clean_chat(&json!({"action": a})));
        }
    }
}
