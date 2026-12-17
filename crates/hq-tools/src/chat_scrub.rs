//! `chat_scrub_secret`: cut a secret the owner pasted into chat out of everything HQ stored.
//!
//! The call names a message and a way to find the secret inside it. It never takes the secret, so
//! the value does not enter a tool call, a log or the next turn. The work is
//! `hq_db::secret_scrub`; this file only parses arguments and words the answer.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::secret_scrub::{ScrubError, Selector, scrub_secret};
use serde_json::{Value, json};
use std::sync::Arc;

use hq_tool_api::registry::HqTool;

pub struct ChatScrubSecretTool {
    db: Arc<Database>,
}

impl ChatScrubSecretTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

/// Reads `mode`, `line_index`, `prefix` and `suffix` into a selector, or says what is wrong.
pub fn parse_selector(args: &Value) -> Result<Selector, String> {
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let has_anchor = ["line_index", "prefix", "suffix"]
        .iter()
        .any(|k| args.get(*k).is_some_and(|v| !v.is_null()));
    let span = || Selector::Span {
        line_index: args
            .get("line_index")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        prefix: text("prefix"),
        suffix: text("suffix"),
    };
    match args.get("mode").and_then(Value::as_str) {
        None | Some("auto") if !has_anchor => Ok(Selector::Auto),
        None | Some("selector") => Ok(span()),
        Some("auto") => Err("mode auto takes no line_index, prefix or suffix".into()),
        Some("full_message") => Ok(Selector::FullMessage),
        Some(other) => Err(format!(
            "unknown mode {other:?}: use auto, full_message or selector"
        )),
    }
}

/// The answer for a finished scrub or a refusal. Never contains message text.
pub fn answer(result: Result<hq_db::secret_scrub::ScrubReport, ScrubError>) -> Value {
    match result {
        Ok(report) => json!({
            "scrubbed": {
                "messages": report.messages,
                "search_rows": report.search_rows,
                "fold_summaries": report.folds,
                "memories": report.memories,
                "tool_logs": report.tool_logs,
            },
            "rotate_the_key": report.reminder,
        }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

#[async_trait]
impl HqTool for ChatScrubSecretTool {
    fn name(&self) -> &str {
        "chat_scrub_secret"
    }

    fn description(&self) -> &str {
        "Remove a secret the owner pasted into a chat message from HQ's stored copies: the message, \
         the chat search index, fold summaries, saved memories and recorded tool calls. Give the \
         message id and how to find the secret; never put the secret itself in the arguments. \
         Tell the owner to rotate the key: the model provider already saw it."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "message_id": {
                    "type": "string",
                    "description": "The message that holds the secret (a message id or an m:... ref)."
                },
                "mode": {
                    "type": "string",
                    "enum": ["auto", "full_message", "selector"],
                    "description": "auto cuts every credential-shaped piece (default). full_message replaces the whole message. selector cuts the span named by line_index, prefix and suffix."
                },
                "line_index": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "selector: the line (from 0) that holds the secret."
                },
                "prefix": {
                    "type": "string",
                    "description": "selector: the words just before the secret, for example `API_KEY=`. Never the secret."
                },
                "suffix": {
                    "type": "string",
                    "description": "selector: the words just after the secret. Never the secret."
                }
            },
            "required": ["message_id"]
        })
    }

    fn category(&self) -> &str {
        "memory"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("scrub remove redact pasted secret api key token from chat history")
    }

    fn is_destructive(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(message_id) = args.get("message_id").and_then(Value::as_str) else {
            return Ok(json!({ "error": "missing required field: message_id" }));
        };
        let selector = match parse_selector(&args) {
            Ok(s) => s,
            Err(e) => return Ok(json!({ "error": e })),
        };
        let result = self
            .db
            .with_conn(|conn| Ok(scrub_secret(conn, message_id, &selector)))?;
        Ok(answer(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_key() -> String {
        format!("{}{}", "sk-", "synthetic0123456789abcdefABCDEF")
    }

    fn db_with_secret() -> (Arc<Database>, String) {
        let db = Arc::new(Database::open_memory().unwrap());
        let key = synthetic_key();
        let id = db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?;
                Ok(
                    hq_db::chat::add_message(c, &t.thread_id, "user", &format!("key {key} ok"))?
                        .message_id,
                )
            })
            .unwrap();
        (db, id)
    }

    #[tokio::test]
    async fn scrubs_by_message_id_and_never_echoes_the_secret() {
        let (db, id) = db_with_secret();
        let out = ChatScrubSecretTool::new(db.clone())
            .execute(json!({ "message_id": id }))
            .await
            .unwrap();
        assert_eq!(out["scrubbed"]["messages"], 1);
        assert!(out["rotate_the_key"].as_str().unwrap().contains("Rotate"));
        assert!(!out.to_string().contains(&synthetic_key()));
        db.with_conn(|c| {
            let text: String = c.query_row(
                "SELECT content FROM chat_messages WHERE message_id = ?1",
                [&id],
                |r| r.get(0),
            )?;
            assert!(!text.contains(&synthetic_key()));
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn the_schema_has_no_field_for_the_secret_and_a_secret_anchor_is_refused() {
        let tool = ChatScrubSecretTool::new(db_with_secret().0);
        let props = tool.parameters()["properties"].clone();
        let mut names: Vec<&str> = props
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["line_index", "message_id", "mode", "prefix", "suffix"]
        );
        let (db, id) = db_with_secret();
        let out = ChatScrubSecretTool::new(db)
            .execute(json!({ "message_id": id, "mode": "selector", "prefix": synthetic_key() }))
            .await
            .unwrap();
        assert!(out["error"].as_str().unwrap().contains("not the secret"));
    }

    #[test]
    fn modes_parse() {
        assert_eq!(parse_selector(&json!({})), Ok(Selector::Auto));
        assert_eq!(
            parse_selector(&json!({"mode": "full_message"})),
            Ok(Selector::FullMessage)
        );
        assert!(parse_selector(&json!({"mode": "auto", "prefix": "x"})).is_err());
        assert!(parse_selector(&json!({"mode": "bogus"})).is_err());
        assert!(matches!(
            parse_selector(&json!({"line_index": 2})),
            Ok(Selector::Span {
                line_index: Some(2),
                ..
            })
        ));
    }
}
