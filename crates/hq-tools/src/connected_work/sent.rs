//! What was already done through the owner's connected tools, so that one agent sees what another
//! did and nothing is sent twice unnoticed. Every call that acts is written down with who made it,
//! whom it reached and which files went; `sent_log` reads it back.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::connected_sends::{self as store, Send, SentFile};
use hq_tool_api::connected;
use hq_tool_api::registry::HqTool;
use serde_json::{Map, Value, json};

use crate::lockbox::door;
use crate::lockbox::door::levels::{self, Level};

pub const TOOL: &str = "sent_log";

/// How far back a card looks for the same send, and how many rows it looks through.
const ALREADY_DAYS: i64 = 7;
const ALREADY_ROWS: usize = 500;
const ALREADY_SHOWN: usize = 3;
/// What reaches somebody, so that doing it twice is worth saying.
const REACHES: &[&str] = &[
    "send", "reply", "forward", "share", "publish", "post", "invite",
];
const PEOPLE_KEYS: &[&str] = &[
    "to",
    "cc",
    "bcc",
    "recipient",
    "recipients",
    "channel",
    "channel_id",
];
const MAX_PEOPLE: usize = 20;
const MAX_WORDS_CHARS: usize = 200;

/// Who made a call.
pub struct By {
    pub who: String,
    pub actor: Option<String>,
    /// The Lockbox item the server signs in with, when it has one.
    pub item: Option<String>,
}

/// The name the owner knows this caller by. HQ's own chat is "HQ".
pub fn caller(db: Option<&Database>, actor: Option<&str>) -> String {
    let Some(actor) = actor else {
        return "HQ".into();
    };
    db.and_then(|db| door::caller(db, Some(actor)).ok())
        .map_or_else(|| actor.to_string(), |who| who.to_string())
}

fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_WORDS_CHARS)
        .collect();
    hq_core::text::show_hidden(flat.trim())
}

/// Whom a call names, lowercase, in order, each once.
fn people(facts: &Value) -> Vec<String> {
    fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) => out.push(s),
            Value::Array(all) => all.iter().for_each(|v| strings(v, out)),
            Value::Object(map) => map.values().for_each(|v| strings(v, out)),
            _ => {}
        }
    }
    let mut said = Vec::new();
    if let Some(map) = facts.as_object() {
        for key in PEOPLE_KEYS {
            if let Some(v) = map.get(*key) {
                strings(v, &mut said);
            }
        }
    }
    let mut out: Vec<String> = said
        .iter()
        .flat_map(|s| s.split([',', ';']))
        .filter_map(|part| {
            let address = part
                .split([' ', '<', '>', '"', '\''])
                .find(|w| w.contains('@'));
            let name = one_line(address.unwrap_or(part)).to_lowercase();
            (!name.is_empty()).then_some(name)
        })
        .collect();
    out.sort();
    out.dedup();
    out.truncate(MAX_PEOPLE);
    out
}

fn text_of(facts: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|k| facts.get(*k))
        .find_map(|v| match v {
            Value::String(s) => Some(one_line(s)).filter(|s| !s.is_empty()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

/// A subject without the marks a reply or a forward adds.
fn bare(subject: &str) -> String {
    let mut rest = subject.trim().to_lowercase();
    while let Some(cut) = ["re:", "fwd:", "fw:"]
        .iter()
        .find_map(|mark| rest.strip_prefix(mark))
    {
        rest = cut.trim().to_string();
    }
    rest
}

/// What a call is, in the words the record keeps.
struct Deed {
    action: String,
    people: Vec<String>,
    subject: Option<String>,
    message_id: Option<String>,
}

fn deed(tool: &str, args: &Value) -> Option<Deed> {
    let said = connected::shown(tool, args)?;
    Some(Deed {
        action: said.sentence,
        people: people(&said.facts),
        subject: text_of(&said.facts, &["subject"]),
        message_id: text_of(&said.facts, &["message_id", "messageid", "thread_ts"]),
    })
}

fn verb(action: &str) -> &str {
    action.split(' ').next().unwrap_or_default()
}

fn same(deed: &Deed, past: &Send) -> bool {
    if verb(&past.action) != verb(&deed.action) {
        return false;
    }
    if deed.message_id.is_some() && deed.message_id == past.message_id {
        return true;
    }
    let subject = |s: &Option<String>| s.as_deref().map(bare).filter(|s| !s.is_empty());
    !deed.people.is_empty()
        && deed.people == past.people
        && subject(&deed.subject).is_some()
        && subject(&deed.subject) == subject(&past.subject)
}

fn told(past: &Send) -> String {
    let mut text = format!(
        "Already done: {} did \u{201c}{}\u{201d}",
        one_line(&past.who),
        past.action
    );
    if !past.people.is_empty() {
        text.push_str(&format!(" to {}", past.people.join(", ")));
    }
    if let Some(subject) = &past.subject {
        text.push_str(&format!(", subject \u{201c}{subject}\u{201d}"));
    }
    text.push_str(&format!(", on {}.", past.at));
    text
}

/// A line for each time this same send went out lately.
pub fn already(db: &Database, tool: &str, args: &Value) -> Result<Vec<String>> {
    let (Some(server), Some(deed)) = (connected::server_of(tool), deed(tool, args)) else {
        return Ok(Vec::new());
    };
    if !REACHES.contains(&verb(&deed.action)) {
        return Ok(Vec::new());
    }
    let past = db.with_conn(|c| store::recent(c, ALREADY_DAYS, ALREADY_ROWS))?;
    Ok(past
        .iter()
        .filter(|p| p.ok && p.server == server && same(&deed, p))
        .take(ALREADY_SHOWN)
        .map(told)
        .collect())
}

/// Writes down a call that acts. A record that cannot be written never fails the call.
pub fn record(
    db: &Database,
    tool: &str,
    args: &Value,
    by: By,
    files: Vec<SentFile>,
    error: Option<&anyhow::Error>,
) {
    let (Some(server), Some(deed)) = (connected::server_of(tool), deed(tool, args)) else {
        return;
    };
    let row = Send {
        at: store::stamp(chrono::Utc::now()),
        server: server.to_string(),
        item: by.item,
        actor: by.actor,
        who: by.who,
        action: deed.action,
        people: deed.people,
        subject: deed.subject,
        message_id: deed.message_id,
        files,
        ok: error.is_none(),
        error: error.map(|e| one_line(&e.to_string())),
    };
    if let Err(e) = db.with_conn(|c| store::record_send(c, &row)) {
        tracing::warn!(error = %e, "connected: a send was not written down");
    }
}

/// `sent_log`: the record, for any agent about to send something.
pub struct SentLogTool {
    pub db: Arc<Database>,
}

impl SentLogTool {
    /// The rows this caller may hear of: one from a server it was shut out of is left out.
    fn rows(&self, args: &Value) -> Result<Vec<Send>> {
        let days = args["days"].as_i64().unwrap_or(14).clamp(1, 180);
        let mut rows = self.db.with_conn(|c| store::recent(c, days, 500))?;
        if let Some(actor) = args.get(hq_db::actors::ACTOR_ARG).and_then(Value::as_str) {
            let given: Vec<String> = levels::of_caller(&self.db, actor)
                .into_iter()
                .filter(|(_, level)| *level == Level::Given)
                .map(|(item, _)| item.name)
                .collect();
            rows.retain(|r| r.item.as_ref().is_none_or(|i| given.contains(i)));
        }
        let has = |key: &str| {
            args[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase)
        };
        if let Some(to) = has("to") {
            rows.retain(|r| r.people.iter().any(|p| p.contains(&to)));
        }
        if let Some(about) = has("about") {
            rows.retain(|r| {
                r.subject
                    .as_ref()
                    .is_some_and(|s| s.to_lowercase().contains(&about))
            });
        }
        if let Some(id) = has("message_id") {
            rows.retain(|r| {
                r.message_id
                    .as_ref()
                    .is_some_and(|m| m.to_lowercase() == id)
            });
        }
        rows.truncate(50);
        Ok(rows)
    }
}

#[async_trait]
impl HqTool for SentLogTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "What was already sent, shared or deleted through the owner's connected tools, by any \
         agent or by HQ: who, to whom, the subject, which files and when. Read it before sending \
         or replying, so the same thing does not go twice."
    }

    fn parameters(&self) -> Value {
        let mut properties = Map::new();
        for (name, kind, about) in [
            ("days", "integer", "How far back, 14 when left out"),
            ("to", "string", "Part of a recipient's address or name"),
            ("about", "string", "Part of the subject"),
            (
                "message_id",
                "string",
                "The message that was answered or forwarded",
            ),
        ] {
            properties.insert(name.into(), json!({ "type": kind, "description": about }));
        }
        json!({ "type": "object", "properties": properties, "required": [] })
    }

    // Not the remote category: it reads HQ's own record, so no connection is asked to use it.
    fn category(&self) -> &str {
        "agent-comm"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let rows = self.rows(&args)?;
        Ok(json!({ "sent": rows }))
    }
}
