//! A request for the owner's yes, laid out to be read: an email as an email, anything else as every
//! value of the call in full. Built from the call itself, never from words a model wrote about it.
//!
//! Nothing is left out: a value this code does not know the meaning of is listed under `also`
//! (for an email) or `rows`, whole.

use hq_tool_api::connected;
use serde::Serialize;
use serde_json::{Map, Value};

mod mail;
mod skills;
mod workflows;

pub use mail::{Kind, Mail};

/// A label and a value, both plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub label: String,
    pub value: String,
}

/// A file HQ says goes with the request (`Attachment: <name> | <vault path> | <bytes>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct File {
    pub name: String,
    /// Where it is in the vault, when it is a vault file: the app can then open it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct View {
    /// What happens, to follow "<who> wants to".
    pub does: String,
    /// The connection asking; absent for HQ itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail: Option<Mail>,
    /// Every value of the call, for one that is not an email.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
    /// Files HQ itself says go with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    /// HQ's own facts about the call, from what it has stored.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The asking agent's own reason, which HQ has not checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl View {
    /// Adds what HQ stored beside the call: files get their own lines, the rest is a note.
    /// `Fingerprint:` lines bind the yes to a file's bytes and are not for reading.
    pub fn with_stored(mut self, stored: &str) -> Self {
        for line in stored.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if line.starts_with("Fingerprint:") {
                continue;
            }
            match file_line(line) {
                Some(file) => self.files.push(file),
                None => self.notes.push(shown(line)),
            }
        }
        self
    }

    /// Who asks and their reason, when the call came from outside HQ.
    pub fn from(mut self, who: Option<&str>, why: Option<&str>) -> Self {
        let some = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(shown);
        self.who = some(who);
        self.why = some(why);
        self
    }
}

fn file_line(line: &str) -> Option<File> {
    let rest = line.strip_prefix("Attachment:")?;
    let mut parts = rest.rsplitn(3, '|').map(str::trim);
    let (bytes, path, name) = (parts.next()?, parts.next()?, parts.next()?);
    Some(File {
        name: shown(name),
        path: (!path.is_empty() && path != "-").then(|| path.to_string()),
        bytes: bytes.parse().ok(),
    })
}

/// Text as the owner reads it: characters that show as nothing are written out. A mail's line
/// ends are only line ends.
pub(crate) fn shown(s: &str) -> String {
    hq_core::text::show_hidden(&s.replace("\r\n", "\n"))
}

/// `file_path` as "File path".
pub(crate) fn words(key: &str) -> String {
    let spaced = key.replace(['_', '-'], " ");
    let mut chars = spaced.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A value as text, whole: nothing is cut.
pub(crate) fn whole(value: &Value) -> String {
    match value {
        Value::String(s) => shown(s),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items.iter().map(whole).collect::<Vec<_>>().join("\n"),
        Value::Object(map) => map
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| format!("{}: {}", words(k).to_lowercase(), whole(v)))
            .collect::<Vec<_>>()
            .join("; "),
        Value::Null => String::new(),
    }
}

fn rows(map: &Map<String, Value>) -> Vec<Row> {
    map.iter()
        .filter(|(k, v)| !k.starts_with("_hq_") && !v.is_null())
        .map(|(k, v)| Row {
            label: words(k),
            value: whole(v),
        })
        .collect()
}

/// What the call does, in the words of its card title.
fn does(tool: &str, args: &Value) -> String {
    crate::approval_note::title_for(tool, args)
        .and_then(|t| t.strip_prefix("HQ wants to ").map(str::to_string))
        .unwrap_or_else(|| format!("use {tool}"))
}

/// An email is laid out to be read, so its card may hold a long one.
const MAIL_CARD_CHARS: usize = 20_000;

/// How many characters of arguments and stored text an approval request may carry
/// (`approval_note::card_limit`), with room for a long email.
pub fn card_limit(tool: &str, args: &Value) -> usize {
    let limit = crate::approval_note::card_limit(tool);
    if mail_of(tool, args).is_some() {
        limit.max(MAIL_CARD_CHARS)
    } else if crate::skill_batch::is_batch(tool, args) {
        limit.max(crate::skill_batch::CARD_CHARS)
    } else {
        limit
    }
}

/// What the asking connection wants to do, to follow its name in the card's title: "send an email
/// in Zoho". `None` for a call with no plainer words than the tool's name.
pub fn headline(tool: &str, args: &Value) -> Option<String> {
    if let Some(view) = laid_out(tool, args) {
        return Some(view.does);
    }
    connected::server_of(tool)?;
    crate::approval_note::title_for(tool, args)?
        .strip_prefix("HQ wants to ")
        .map(str::to_string)
}

/// The layout of a call that is an email, or `None` for any other.
pub fn mail_of(tool: &str, args: &Value) -> Option<View> {
    let (mail, does) = mail::of(tool, args)?;
    Some(View {
        does,
        mail: Some(mail),
        ..View::default()
    })
}

/// The layout of a call that has one of its own: an email, or a list of skill changes.
pub fn laid_out(tool: &str, args: &Value) -> Option<View> {
    if tool == hq_core::publish_check::PUBLISH_WORKFLOWS_CALL {
        return Some(workflows::view(args));
    }
    mail_of(tool, args).or_else(|| {
        crate::skill_batch::is_batch(tool, args)
            .then(|| skills::view(args))
            .flatten()
    })
}

/// The layout of any call. One with a layout of its own gets it; anything else is listed value by
/// value.
pub fn of(tool: &str, args: &Value) -> View {
    if let Some(view) = laid_out(tool, args) {
        return view;
    }
    let facts = connected::shown(tool, args).map(|c| c.facts);
    let listed = facts.as_ref().unwrap_or(args);
    View {
        does: does(tool, args),
        rows: listed.as_object().map(rows).unwrap_or_default(),
        ..View::default()
    }
}

#[cfg(test)]
mod tests;
