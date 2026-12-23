//! `send_to_topic`: from the main chat, hand a piece of work to a topic's own chat, where it runs
//! beside the main chat and reports back in one line.
//!
//! The tool is listed only on a turn the owner typed in the main chat, so a topic chat cannot pass
//! work on, and neither can a helper, a routine or another program. Governance refuses it once the
//! chat has read outside text (`governance::tainted_calls::topic_refusal`): the prompt becomes the
//! topic chat's instruction. Starting the reply needs hq-web's chat machinery, which this crate
//! cannot depend on, so it goes through [`TopicSender`], which hq-web installs at startup.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

pub const TOOL: &str = "send_to_topic";

/// Longest prompt handed over.
pub const MAX_PROMPT_CHARS: usize = 4_000;

/// The topic chat a prompt went to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub tag: String,
    /// It was added to a reply already running there, instead of starting one.
    pub steered: bool,
}

/// Why a prompt could not be handed over, in words for the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

/// Implemented by hq-web, which owns the chat turns.
#[async_trait]
pub trait TopicSender: Send + Sync {
    async fn send(&self, topic: &str, prompt: &str) -> std::result::Result<Sent, Refused>;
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
        "Hand work to a topic's own chat when the owner asks (\"pass this to #website\"). It runs \
         there beside this chat and one line comes back here when it ends. The topic chat does not \
         see this conversation, so the prompt must say everything it needs."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "topic": {
                    "type": "string",
                    "description": "The topic's tag from the list (the # is optional)."
                },
                "prompt": {
                    "type": "string",
                    "description": "What to do there, complete and in the owner's terms. At most 4000 characters."
                }
            },
            "required": ["topic", "prompt"]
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
        let (topic, prompt) = (text("topic"), text("prompt"));
        if topic.is_empty() || prompt.is_empty() {
            return Ok(error("send_to_topic needs a topic and a prompt"));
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
        let Some(sender) = self.sender.get() else {
            return Ok(error("topic chats need the running HQ web server"));
        };
        Ok(match sender.send(topic, prompt).await {
            Ok(sent) => json!({
                "sent_to": format!("#{}", sent.tag),
                "added_to_running_reply": sent.steered,
                "next": "HQ posts one line here when it ends. Do not wait for it or repeat the work.",
            }),
            Err(Refused(why)) => error(why),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake(Mutex<Vec<(String, String)>>);

    #[async_trait]
    impl TopicSender for Fake {
        async fn send(&self, topic: &str, prompt: &str) -> std::result::Result<Sent, Refused> {
            self.0.lock().unwrap().push((topic.into(), prompt.into()));
            Ok(Sent {
                tag: "website".into(),
                steered: false,
            })
        }
    }

    fn tool() -> (SendToTopicTool, Arc<Fake>, Arc<Database>, String) {
        let db = Arc::new(Database::open_memory().unwrap());
        let main = db
            .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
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
            [("#website".to_string(), "fix the form".to_string())]
        );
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
