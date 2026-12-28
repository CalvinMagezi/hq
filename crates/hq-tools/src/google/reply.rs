//! Gmail's messages as text. Gmail sends every part as base64, which costs a model several times
//! what the words would and tells it nothing.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

fn decode(data: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(data.trim_end_matches('='))
        .or_else(|_| URL_SAFE.decode(data))
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn is_kind(part: &Value, kind: &str) -> bool {
    part.get("mimeType")
        .and_then(Value::as_str)
        .is_some_and(|m| m.starts_with(kind))
}

/// Puts the words where the base64 was, everywhere in an answer. A web copy of a part that is also
/// there as plain text is dropped, and so is the raw data of anything that is not text.
pub fn open_mail(v: &mut Value) {
    match v {
        Value::Array(all) => all.iter_mut().for_each(open_mail),
        Value::Object(map) => {
            if let Some(raw) = map.get("raw").and_then(Value::as_str).and_then(decode) {
                map.insert("raw".into(), json!(raw));
            }
            if let Some(Value::Array(parts)) = map.get_mut("parts")
                && parts.iter().any(|p| is_kind(p, "text/plain"))
            {
                parts.retain(|p| !is_kind(p, "text/html"));
            }
            let is_text = map
                .get("mimeType")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("text/"));
            if let Some(Value::Object(body)) = map.get_mut("body")
                && let Some(data) = body.remove("data")
                && is_text
                && let Some(text) = data.as_str().and_then(decode)
            {
                body.insert("text".into(), json!(text));
            }
            map.values_mut().for_each(open_mail);
        }
        _ => {}
    }
}

/// The file in a `gmail.users.messages.attachments.get` answer.
pub fn attachment(answer: &[u8]) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_slice(answer).ok()?;
    let data = v.get("data")?.as_str()?;
    URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).ok()
}

fn raw_of(body: &Value) -> Option<&str> {
    body.get("raw")
        .or_else(|| body.pointer("/message/raw"))?
        .as_str()
}

/// The message a call carries, as text. `raw` may be the message itself, or already in Gmail's
/// letters and digits.
fn message_text(raw: &str) -> Option<String> {
    let encoded = raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_=".contains(&b));
    if encoded {
        decode(raw)
    } else {
        Some(raw.to_string())
    }
}

/// The message a call sends or drafts, as text, with plain line ends.
pub(super) fn outgoing_message(body: &Value) -> Option<String> {
    Some(message_text(raw_of(body)?)?.replace("\r\n", "\n"))
}

/// The message a call sends or drafts, as the owner should read it on a card: who gets it first,
/// so that no long header can push a name out of sight.
pub fn outgoing_mail(body: &Value) -> Option<String> {
    let (to, text) = addressed(body)?;
    Some(format!("Goes to\n{}\n\n{text}", to.join("\n")))
}

/// The message a call carries: its lines that say who gets it, and the whole of it as text.
pub(super) fn addressed(body: &Value) -> Option<(Vec<String>, String)> {
    let text = message_text(raw_of(body)?)?.replace("\r\n", "\n");
    let head = text.split("\n\n").next().unwrap_or_default();
    let mut to: Vec<String> = Vec::new();
    let mut in_address = false;
    for line in head.lines() {
        if line.starts_with([' ', '\t']) {
            if in_address && let Some(last) = to.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
            continue;
        }
        let name = line
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        in_address = matches!(name.as_str(), "to" | "cc" | "bcc");
        if in_address {
            to.push(line.trim().to_string());
        }
    }
    Some((to, text))
}

/// Puts a message written as plain text into the form Gmail takes. A model writes the message; it
/// is not asked to count in base64.
pub fn seal_mail(body: &mut Value) {
    let Some(raw) = raw_of(body).map(str::to_string) else {
        return;
    };
    let Some(text) = message_text(&raw).filter(|t| *t == raw) else {
        return;
    };
    let sealed = json!(URL_SAFE_NO_PAD.encode(whole_message(&text)));
    if body.get("raw").is_some() {
        body["raw"] = sealed;
    } else {
        body["message"]["raw"] = sealed;
    }
}

/// The lines a mail needs and a person leaves out: line ends, a subject in plain ASCII, and that
/// the text is UTF-8.
fn whole_message(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let (head, words) = text.split_once("\n\n").unwrap_or((text.as_str(), ""));
    let mut lines: Vec<String> = head
        .lines()
        .map(|l| match l.split_once(':') {
            Some((name, v)) if name.eq_ignore_ascii_case("subject") && !v.is_ascii() => {
                format!("Subject: {}", ascii_words(v.trim()))
            }
            _ => l.to_string(),
        })
        .collect();
    let lower = head.to_ascii_lowercase();
    if !lower.contains("content-type:") {
        lines.push("MIME-Version: 1.0".into());
        lines.push("Content-Type: text/plain; charset=UTF-8".into());
        lines.push("Content-Transfer-Encoding: 8bit".into());
    }
    format!("{}\n\n{words}", lines.join("\n")).replace('\n', "\r\n")
}

/// A header value outside ASCII, in pieces of at most 75 characters (RFC 2047).
fn ascii_words(value: &str) -> String {
    const PIECE: usize = 45;
    let mut pieces = vec![String::new()];
    for c in value.chars() {
        if pieces
            .last()
            .is_some_and(|p| p.len() + c.len_utf8() > PIECE)
        {
            pieces.push(String::new());
        }
        if let Some(p) = pieces.last_mut() {
            p.push(c);
        }
    }
    let all: Vec<String> = pieces
        .iter()
        .map(|p| format!("=?UTF-8?B?{}?=", STANDARD.encode(p)))
        .collect();
    all.join("\n ")
}

/// Names HQ has seen for ids, so a card can say which file "1AbC..." is. Only from Google's own
/// answers, never from the model.
static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
const MAX_NAMES: usize = 5_000;

pub fn remember_names(v: &Value) {
    let mut all = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    remember(v, all.get_or_insert_default());
}

fn remember(v: &Value, names: &mut HashMap<String, String>) {
    match v {
        Value::Array(all) => all.iter().for_each(|v| remember(v, names)),
        Value::Object(map) => {
            let text = |k: &str| map.get(k).and_then(Value::as_str);
            let name = ["name", "summary", "title"].iter().find_map(|k| text(k));
            if let (Some(id), Some(name)) = (text("id"), name) {
                if names.len() >= MAX_NAMES {
                    names.clear();
                }
                names.insert(id.to_string(), name.chars().take(100).collect());
            }
            map.values().for_each(|v| remember(v, names));
        }
        _ => {}
    }
}

pub fn name_of(id: &str) -> Option<String> {
    let all = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    all.as_ref()?.get(id).cloned()
}
