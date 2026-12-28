//! `send_to_devices`: text for the owner to copy on another of their devices
//! (`docs/SEND_TO_DEVICES.md`).
//!
//! One way only. HQ, a helper or an outside agent can put text there and can never read what is
//! waiting, and nothing reaches a clipboard until the owner presses Copy on the Send page. The text is
//! sealed in the Lockbox's folder (`hq_lockbox::Sent`); the Inbox line that announces it never holds
//! any of it, so a push carries none.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::{Database, actors};
use hq_lockbox::{Lockbox, SENT_SECRET_SECS, Sent, Who};
use serde_json::{Value, json};

use crate::lockbox::door::{self, Door};
use hq_tool_api::registry::{HqTool, ToolPolicy};
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "send_to_devices";
/// Inbox source of the line that says text is waiting.
pub const SOURCE: &str = "sent_to_devices";
/// The web page where the owner copies it.
pub const PAGE: &str = "/send";

fn key_of(id: &str) -> String {
    format!("sent:{id}")
}

/// Keeps `text` for the owner and leaves one line in the Inbox saying it is there.
pub fn send(db: &Database, lockbox: &Lockbox, who: &Who, text: &str, secret: bool) -> Result<Sent> {
    let sent = lockbox.send_text(who, text, secret)?;
    let until = DateTime::from_timestamp(sent.until, 0).unwrap_or_else(Utc::now);
    let how_long = if secret {
        "in 10 minutes"
    } else {
        "in 24 hours"
    };
    let mut item = ValueItem::new(
        SOURCE,
        ValueKind::Fyi,
        format!("Text to copy from {}", sent.from),
        format!("Open Send to copy it. It is removed {how_long}."),
    )
    .with_link(PAGE)
    .with_dedup_key(key_of(&sent.id));
    item.expires_at = Some(until);
    // The text is there either way; a lost line is worth a warning, not a failed send.
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(error = %e, "send_to_devices: the Inbox line was not written");
    }
    Ok(sent)
}

fn retire_line(db: &Database, id: &str) -> Result<()> {
    let item = hq_db::value_items::find_active_by_dedup(db, ValueKind::Fyi, &key_of(id))?;
    if let Some(item) = item {
        hq_db::value_items::retire(db, &item.id)?;
    }
    Ok(())
}

/// Removes one and its Inbox line. False when it had gone already.
pub fn remove(db: &Database, lockbox: &Lockbox, id: &str) -> Result<bool> {
    let found = lockbox.remove_sent(id)?;
    retire_line(db, id)?;
    Ok(found)
}

/// Removes everything waiting, with its Inbox lines. Returns how many there were.
pub fn clear(db: &Database, lockbox: &Lockbox) -> Result<usize> {
    let gone = lockbox.clear_sent()?;
    hq_db::value_items::expire_superseded(db, SOURCE, "")?;
    Ok(gone.len())
}

/// Who is sending, from what the runtime proved, never from what the call says.
fn sender(door: &Door, args: &Value) -> Result<Who> {
    let Door::Mcp(db) = door else {
        return Ok(Who::Hq);
    };
    match args.get(actors::ACTOR_ARG).and_then(Value::as_str) {
        Some(actor) => door::caller(db, Some(actor)),
        None => Ok(Who::Agent("a program on this computer".into())),
    }
}

pub struct SendToDevicesTool {
    db: Arc<Database>,
    door: Door,
}

impl SendToDevicesTool {
    pub fn new(db: Arc<Database>, door: Door) -> Self {
        Self { db, door }
    }

    fn run(db: &Database, lockbox: &Lockbox, who: &Who, args: &Value) -> Result<Value> {
        let text = arg_str(args, "text");
        if text.is_empty() {
            bail!("`text` is the text to send");
        }
        let secret = args.get("secret").and_then(Value::as_bool).unwrap_or(false);
        let sent = send(db, lockbox, who, &text, secret)?;
        Ok(json!({
            "sent": true,
            "removed_in_minutes": if secret { SENT_SECRET_SECS / 60 } else { (sent.until - sent.at) / 60 },
            "note": "The owner sees it on the Send page of HQ on any of their devices and presses Copy. You cannot read it back.",
        }))
    }
}

#[async_trait]
impl HqTool for SendToDevicesTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Put text on the owner's Send page so they can copy it on their phone or another computer: \
         a command, a link, a code, a paragraph. They press Copy there; nothing lands on a clipboard \
         by itself, and nothing can be read back. Use it when the owner wants to paste something on \
         another device. For a password or key set `secret`: it is covered, and gone in 10 minutes. \
         Otherwise it lasts 24 hours."
    }

    fn category(&self) -> &str {
        "notifications"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("copy to phone, clipboard, paste elsewhere")
    }

    fn is_destructive(&self) -> bool {
        false
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "Exactly what they should paste, at most 16 KB. No explanation around it."
                },
                "secret": {
                    "type": "boolean",
                    "description": "True for a password, key or one-time code."
                }
            },
            "required": ["text"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let who = sender(&self.door, &args)?;
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let lockbox = hq_lockbox::installed()?;
            Self::run(&db, &lockbox, &who, &args)
        })
        .await?
    }
}

#[cfg(test)]
mod tests;
