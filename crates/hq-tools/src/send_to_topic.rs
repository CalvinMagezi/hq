//! `send_to_topic`: from the main chat, hand a piece of work to a topic's own chat, where it runs
//! beside the main chat and reports back in one line.
//!
//! Two ways. When the owner asked for it, the work goes there now. When HQ only thinks it belongs
//! there, `offer` puts a card under the reply with the exact words, and nothing happens until the
//! owner taps it. Either way the reply carries a card that opens the topic's chat
//! (`hq_db::topics::cards`). `new_topic` names a topic that does not exist yet; a name that only
//! repeats one that does goes to that one, so HQ cannot make a second copy of a subject.
//!
//! The tool is listed only on a turn the owner typed in the main chat, so a topic chat cannot pass
//! work on, and neither can a helper, a routine or another program. Governance refuses it once the
//! chat has read outside text (`governance::tainted_calls::topic_refusal`): the prompt becomes the
//! topic chat's instruction. Starting the reply needs hq-web's chat machinery, which this crate
//! cannot depend on, so it goes through [`TopicSender`], which hq-web installs at startup.

use anyhow::Result;
use async_trait::async_trait;
use chrono::Utc;
use hq_db::Database;
use hq_db::topics::cards::{self, Kind, TopicCard};
use hq_db::topics::store::{self, TopicRow};
use hq_db::topics::wire::TopicRef;
use hq_db::topics::{find, trust};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

pub const TOOL: &str = "send_to_topic";

/// Longest prompt handed over.
pub const MAX_PROMPT_CHARS: usize = 4_000;

/// The topic chat a prompt went to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub topic: TopicRef,
    /// It was added to a reply already running there, instead of starting one.
    pub steered: bool,
}

/// Why a prompt could not be handed over, in words for the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

/// Where a prompt goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To<'a> {
    /// A topic's id.
    Topic(&'a str),
    /// A topic to make first, by the name it gets.
    New(&'a str),
}

/// Implemented by hq-web, which owns the chat turns.
#[async_trait]
pub trait TopicSender: Send + Sync {
    async fn send(&self, to: To<'_>, prompt: &str) -> std::result::Result<Sent, Refused>;
}

pub type SenderCell = Arc<OnceLock<Arc<dyn TopicSender>>>;

static SHARED_SENDER: OnceLock<SenderCell> = OnceLock::new();

/// The cell the registry's tools read, and `install_sender` fills.
pub fn shared_sender_cell() -> SenderCell {
    SHARED_SENDER
        .get_or_init(|| Arc::new(OnceLock::new()))
        .clone()
}

/// Called by the web server once. False when a sender was already installed.
pub fn install_sender(sender: Arc<dyn TopicSender>) -> bool {
    shared_sender_cell().set(sender).is_ok()
}

pub struct SendToTopicTool {
    db: Arc<Database>,
    main_thread: String,
    sender: SenderCell,
}

impl SendToTopicTool {
    /// `main_thread` is the chat this tool was built for; the caller only builds it for the main
    /// chat.
    pub fn new(db: Arc<Database>, main_thread: String, sender: SenderCell) -> Self {
        Self {
            db,
            main_thread,
            sender,
        }
    }
}

fn error(why: impl Into<String>) -> Value {
    json!({ "error": why.into() })
}

#[async_trait]
impl HqTool for SendToTopicTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Hand work to a topic's own chat, where it runs beside this one. Your reply gets a card that \
         opens it. Send at once only when the owner asks (\"pass this to #website\"); otherwise set \
         offer, and the card waits for their tap. The topic chat does not see this conversation, so \
         the prompt must say everything it needs."
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Answer here by default. When what the owner raises will take several more steps and \
             belongs to a topic in the list, or to a subject with none yet, answer briefly and \
             offer to carry on there: offer: true with topic, or new_topic (a name of two to four \
             words). One offer in a reply at most, none for a quick question, none again after a no.",
        )
    }

    fn search_hint(&self) -> Option<&str> {
        Some("pass work to a topic's chat, start a new topic, move this conversation to a topic")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "topic": {
                    "type": "string",
                    "description": "The topic's tag."
                },
                "new_topic": {
                    "type": "string",
                    "description": "Instead of topic: a name for a subject that has none yet."
                },
                "prompt": {
                    "type": "string",
                    "description": "What to do there, complete, as the owner would type it."
                },
                "offer": {
                    "type": "boolean",
                    "description": "Only offer it, on a card."
                }
            },
            "required": ["prompt"]
        })
    }

    fn category(&self) -> &str {
        "memory"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
        };
        let (topic, new_topic, prompt) = (text("topic"), text("new_topic"), text("prompt"));
        if prompt.is_empty() || topic.is_empty() == new_topic.is_empty() {
            return Ok(error(
                "send_to_topic needs a prompt, and either a topic or a new_topic",
            ));
        }
        if prompt.chars().count() > MAX_PROMPT_CHARS {
            return Ok(error(format!(
                "the prompt is longer than {MAX_PROMPT_CHARS} characters"
            )));
        }
        let off = self
            .db
            .with_conn(|c| hq_db::topics::dispatch::last_asked_off_record(c, &self.main_thread))?;
        if off {
            return Ok(error(
                "the owner's message is off the record, so nothing of it may be carried into a topic chat",
            ));
        }
        let known = self.db.with_conn(|c| self.target(c, topic, new_topic))?;
        let (known, name) = match known {
            Ok(found) => found,
            Err(refusal) => return Ok(refusal),
        };
        if args.get("offer").and_then(Value::as_bool) == Some(true) {
            return self.offer(known, name);
        }
        let Some(sender) = self.sender.get() else {
            return Ok(error("topic chats need the running HQ web server"));
        };
        let to = match &known {
            Some(t) => To::Topic(&t.id),
            None => To::New(&name),
        };
        Ok(match sender.send(to, prompt).await {
            Ok(sent) => json!({
                "sent_to": format!("#{}", sent.topic.tag),
                "new_topic": known.is_none(),
                "added_to_running_reply": sent.steered,
                "next": "Your reply carries a card that opens it, and HQ posts one line here when it ends. Do not wait for it or repeat the work.",
                CARD_KEY: { "kind": Kind::Sent, "name": sent.topic.name.clone(), "topic": sent.topic },
            }),
            Err(Refused(why)) => error(why),
        })
    }
}

/// Where a result carries its card, without the prompt: the caller has it in the arguments.
const CARD_KEY: &str = "topic_card";

impl SendToTopicTool {
    /// The topic meant, and its name, or the name of one to make. The inner error is the answer the
    /// model gets.
    fn target(
        &self,
        conn: &rusqlite::Connection,
        topic: &str,
        new_topic: &str,
    ) -> Result<std::result::Result<(Option<TopicRow>, String), Value>> {
        if !topic.is_empty() {
            if let Some(t) = store::resolve(conn, topic)? {
                let name = t.name.clone();
                return Ok(Ok((Some(t), name)));
            }
            let words = topic.replace(['-', '_', '#'], " ");
            let mut close = Vec::new();
            for f in find::find(conn, &words, None, 3)? {
                if trust::model_name(conn, &f.topic)?.is_some() {
                    close.push(format!("#{}", f.topic.tag));
                }
            }
            let mut out = error(
                "no topic has that tag: use one from the topic list, or new_topic to start one",
            );
            if !close.is_empty() {
                out["closest"] = json!(close);
            }
            return Ok(Err(out));
        }
        let Some(name) = store::clean_name(new_topic.trim_start_matches('#')) else {
            return Ok(Err(error(
                "a topic's name is a few words, at most 80 characters",
            )));
        };
        Ok(Ok(match find::same_name(conn, &name)? {
            Some(t) => {
                let name = t.name.clone();
                (Some(t), name)
            }
            None => (None, name),
        }))
    }

    fn offer(&self, topic: Option<TopicRow>, name: String) -> Result<Value> {
        let lately = self
            .db
            .with_conn(|c| cards::offered_lately(c, &self.main_thread, &name, Utc::now()))?;
        if lately {
            return Ok(error(
                "already offered lately, and the owner did not take it up: carry on here and do not offer it again",
            ));
        }
        Ok(json!({
            "offered": name,
            "next": "A card under your reply shows the prompt with Send and Not now. Say in one short line that they can carry on there. Do not ask again in words.",
            CARD_KEY: { "kind": Kind::Offer, "name": name, "topic": topic.map(|t| t.as_ref()) },
        }))
    }
}

/// The card a finished call puts under the reply (`meta.topic_cards`): the topic from the result,
/// the words from the arguments of the same call.
pub fn card_in_result(tool: &str, args: &Value, result: &str) -> Option<TopicCard> {
    if tool != TOOL {
        return None;
    }
    let mut card = serde_json::from_str::<Value>(result)
        .ok()?
        .get(CARD_KEY)?
        .clone();
    card["prompt"] = json!(args.get("prompt")?.as_str()?.trim());
    serde_json::from_value(card).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake(Mutex<Vec<(String, String)>>);

    fn topic(c: &rusqlite::Connection, main: &str, name: &str) -> TopicRow {
        let t = store::create(c, main, name, store::NameSource::Owner, None).unwrap();
        let m = hq_db::chat::add_message(c, main, "user", "the contact form is broken").unwrap();
        hq_db::topics::filing::file(
            c,
            &m.message_id,
            &t.id,
            hq_db::topics::filing::Source::Composer,
        )
        .unwrap();
        t
    }

    #[async_trait]
    impl TopicSender for Fake {
        async fn send(&self, to: To<'_>, prompt: &str) -> std::result::Result<Sent, Refused> {
            let (kind, name) = match to {
                To::Topic(_) => ("topic", "Website"),
                To::New(name) => ("new", name),
            };
            self.0.lock().unwrap().push((kind.into(), prompt.into()));
            Ok(Sent {
                topic: TopicRef {
                    id: "t1".into(),
                    tag: name.to_lowercase(),
                    name: name.into(),
                },
                steered: false,
            })
        }
    }

    fn tool() -> (SendToTopicTool, Arc<Fake>, Arc<Database>, String) {
        let db = Arc::new(Database::open_memory().unwrap());
        let main = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                topic(c, &main, "Website");
                Ok(main)
            })
            .unwrap();
        let fake = Arc::new(Fake::default());
        let cell: SenderCell = Arc::new(OnceLock::new());
        let _ = cell.set(fake.clone());
        (
            SendToTopicTool::new(db.clone(), main.clone(), cell),
            fake,
            db,
            main,
        )
    }

    #[tokio::test]
    async fn a_prompt_is_handed_over_once() {
        let (tool, fake, _, _) = tool();
        let out = tool
            .execute(json!({"topic": "#website", "prompt": " fix the form "}))
            .await
            .unwrap();
        assert_eq!(out["sent_to"], "#website");
        assert_eq!(
            *fake.0.lock().unwrap(),
            [("topic".to_string(), "fix the form".to_string())]
        );
    }

    #[tokio::test]
    async fn a_new_topic_is_made_only_when_none_is_about_that() {
        let (tool, fake, _, _) = tool();
        for (name, made) in [("Laptop", true), ("the website", false)] {
            let args = json!({"new_topic": name, "prompt": "go"});
            let out = tool.execute(args.clone()).await.unwrap();
            assert_eq!(out["new_topic"], made, "{name}");
            let card = card_in_result(TOOL, &args, &out.to_string()).unwrap();
            assert_eq!((card.kind, card.prompt.as_str()), (Kind::Sent, "go"));
            assert!(card.topic.is_some());
        }
        let kinds: Vec<String> = fake.0.lock().unwrap().iter().map(|s| s.0.clone()).collect();
        assert_eq!(kinds, ["new", "topic"]);
    }

    /// The tool rides in every turn the owner types in the main chat, on the phone too.
    #[test]
    fn what_it_adds_to_a_request_stays_small() {
        let (tool, ..) = tool();
        let schema =
            tool.name().len() + tool.description().len() + tool.parameters().to_string().len();
        assert!(schema <= 1_000, "{schema}");
        assert!(tool.behavioral_prompt().unwrap().len() <= 450);
    }

    #[tokio::test]
    async fn an_offer_sends_nothing_and_is_not_repeated_after_it_waits() {
        let (tool, fake, db, main) = tool();
        let args = json!({"new_topic": "Laptop", "prompt": " Compare three ", "offer": true});
        let out = tool.execute(args.clone()).await.unwrap();
        assert!(fake.0.lock().unwrap().is_empty());
        let card = card_in_result(TOOL, &args, &out.to_string()).unwrap();
        assert_eq!(card.kind, Kind::Offer);
        assert_eq!(card.topic, None);
        assert_eq!(
            (card.name.as_str(), card.prompt.as_str()),
            ("Laptop", "Compare three")
        );
        db.with_conn(|c| {
            let meta = json!({ cards::META_KEY: [card] });
            hq_db::chat::add_message_with_meta(c, &main, "assistant", "Three.", Some(&meta))
        })
        .unwrap();
        let again = tool.execute(args).await.unwrap();
        assert!(again["error"].as_str().unwrap().contains("already offered"));
    }

    #[tokio::test]
    async fn a_wrong_tag_names_the_close_ones() {
        let (tool, fake, _, _) = tool();
        let out = tool
            .execute(json!({"topic": "#website-form", "prompt": "go"}))
            .await
            .unwrap();
        assert_eq!(out["closest"], json!(["#website"]));
        let both = json!({"topic": "website", "new_topic": "Laptop", "prompt": "go"});
        assert!(tool.execute(both).await.unwrap()["error"].is_string());
        assert!(fake.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_empty_long_or_off_record_prompt_goes_nowhere() {
        let (tool, fake, db, main) = tool();
        for args in [
            json!({"topic": "website", "prompt": ""}),
            json!({"topic": "website", "prompt": "x".repeat(MAX_PROMPT_CHARS + 1)}),
        ] {
            assert!(tool.execute(args).await.unwrap()["error"].is_string());
        }
        db.with_conn(|c| {
            let off = hq_db::chat::Marks {
                off_record: true,
                ..Default::default()
            };
            hq_db::chat::add_message_marked(c, &main, "user", "quietly", None, None, &off)
        })
        .unwrap();
        let out = tool
            .execute(json!({"topic": "website", "prompt": "quietly"}))
            .await
            .unwrap();
        assert!(out["error"].as_str().unwrap().contains("off the record"));
        assert!(fake.0.lock().unwrap().is_empty());
    }
}
