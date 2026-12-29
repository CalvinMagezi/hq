//! An email call laid out as an email: a connected mail tool's (`<server>_call`) or Gmail's
//! through `google`.

use std::sync::LazyLock;

use base64::Engine as _;
use hq_tool_api::{connected, seen_mail};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{Row, shown, whole, words};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Send,
    Reply,
    Forward,
    Draft,
}

/// The mail a reply or a forward is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Original {
    pub id: String,
    /// Absent when HQ has not seen that mail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mail {
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The whole message as text.
    pub body: String,
    /// The message was formatted (HTML) and `body` is its words.
    pub formatted: bool,
    /// Files the call names. The service holds them; HQ may not have seen what is in them.
    pub attachments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
    /// The earlier message goes out under these words.
    pub quotes_original: bool,
    pub adds_signature: bool,
    /// Set when it goes later, not at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_at: Option<String>,
    /// Every other thing the call says.
    pub also: Vec<Row>,
}

impl Mail {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            from: None,
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
            subject: None,
            body: String::new(),
            formatted: false,
            attachments: Vec::new(),
            original: None,
            quotes_original: false,
            adds_signature: false,
            send_at: None,
            also: Vec::new(),
        }
    }

    fn also(&mut self, label: &str, value: String) {
        self.also.push(Row {
            label: label.to_string(),
            value,
        });
    }
}

pub(super) fn of(tool: &str, args: &Value) -> Option<(Mail, String)> {
    if tool == crate::google::TOOL {
        return gmail(args);
    }
    connected_mail(tool, args)
}

/// The words of a tool's name, lower case: `ZohoMail_reply_to_mail` is zoho, mail, reply, to, mail.
fn name_words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut lower = false;
    for c in name.chars().take(200) {
        if !c.is_alphanumeric() || (c.is_uppercase() && lower) {
            out.push(String::new());
        }
        lower = c.is_lowercase() || c.is_numeric();
        if c.is_alphanumeric()
            && let Some(last) = out.last_mut()
        {
            last.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// What a mail tool's name says it does: its first deed. `update_reply_to_address` updates.
fn kind_of(words: &[String]) -> Option<Kind> {
    const DEEDS: &[&str] = &[
        "send", "reply", "forward", "draft", "save", "create", "add", "update", "delete", "remove",
        "set", "get", "list", "search", "move", "mark",
    ];
    let first = words.iter().find(|w| DEEDS.contains(&w.as_str()))?;
    let drafts = words.iter().any(|w| w == "draft" || w == "drafts");
    match first.as_str() {
        "draft" => Some(Kind::Draft),
        "save" | "create" | "update" if drafts => Some(Kind::Draft),
        "send" if drafts => Some(Kind::Send),
        "send" if words.iter().any(|w| w == "reply") => Some(Kind::Reply),
        "send" => Some(Kind::Send),
        "reply" => Some(Kind::Reply),
        "forward" => Some(Kind::Forward),
        _ => None,
    }
}

/// The name of the tool that runs: the one a "run a tool" call names, or the call's own.
fn inner_name(args: &Value) -> Option<&str> {
    fn find(v: &Value) -> Option<&str> {
        let map = v.as_object()?;
        ["tool_name", "toolName", "tool_slug", "toolSlug"]
            .iter()
            .find_map(|k| map.get(*k)?.as_str())
            .or_else(|| map.values().find_map(find))
    }
    args.get("args")
        .and_then(find)
        .or_else(|| args.get("tool")?.as_str())
}

fn connected_mail(tool: &str, args: &Value) -> Option<(Mail, String)> {
    let server = connected::server_of(tool)?;
    let said = connected::shown(tool, args)?;
    let name = inner_name(args)?;
    let in_name = name_words(name);
    let is_mail = |w: &String| w.ends_with("mail") || w == "email" || w == "emails";
    if !in_name.iter().any(is_mail) && !name_words(server).iter().any(is_mail) {
        return None;
    }
    let kind = kind_of(&in_name)?;
    let facts = said.facts.as_object()?;
    let mut mail = fill(kind, name, facts);
    let writes = !mail.to.is_empty()
        || !mail.cc.is_empty()
        || !mail.bcc.is_empty()
        || !mail.body.is_empty()
        || mail.original.is_some();
    if !writes {
        return None;
    }
    if let Some(original) = mail.original.as_mut()
        && let Some(seen) = seen_mail::get(server, &original.id)
    {
        let some = |s: String| (!s.is_empty()).then(|| shown(&s));
        original.from = some(seen.from);
        original.subject = some(seen.subject);
    }
    // A reply that names nobody goes to whoever wrote the mail.
    if kind == Kind::Reply
        && mail.to.is_empty()
        && let Some(from) = mail.original.as_ref().and_then(|o| o.from.clone())
    {
        mail.to.push(from);
    }
    let place = said
        .sentence
        .rsplit_once(" in ")
        .map_or("a connected tool", |(_, place)| place)
        .to_string();
    let does = does(&mail, &place);
    Some((mail, does))
}

fn does(mail: &Mail, place: &str) -> String {
    let later = mail.send_at.is_some();
    let what = match mail.kind {
        Kind::Draft if later => "schedule an email",
        Kind::Draft => "save an email draft",
        _ if later => "schedule an email",
        Kind::Send => "send an email",
        Kind::Reply => "reply to an email",
        Kind::Forward => "forward an email",
    };
    format!("{what} in {place}")
}

/// The addresses in a field: "a@example.com, \"Doe, Jo\" <jo@example.com>" is two.
fn addresses(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => {
            let mut out = vec![String::new()];
            let (mut quoted, mut angled) = (false, false);
            for c in s.chars() {
                match c {
                    '"' => quoted = !quoted,
                    '<' if !quoted => angled = true,
                    '>' if !quoted => angled = false,
                    ',' | ';' if !quoted && !angled => {
                        out.push(String::new());
                        continue;
                    }
                    _ => {}
                }
                if let Some(last) = out.last_mut() {
                    last.push(c);
                }
            }
            out.iter()
                .map(|a| shown(a.trim()))
                .filter(|a| !a.is_empty())
                .collect()
        }
        Value::Array(list) => list.iter().flat_map(addresses).collect(),
        Value::Null => Vec::new(),
        other => vec![whole(other)],
    }
}

fn attachment_name(v: &Value) -> String {
    let named = v.as_object().and_then(|map| {
        ["attachmentName", "fileName", "filename", "name"]
            .iter()
            .find_map(|k| map.get(*k)?.as_str())
            .or_else(|| map.get("fileId")?.as_str()?.rsplit('/').next())
    });
    match (named, v.as_str()) {
        (Some(name), _) | (None, Some(name)) => shown(name),
        _ => whole(v),
    }
}

static TAG: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)</?(a|p|br|div|span|html|body|table|h[1-6]|ul|ol|li|b|i|strong|em|img|font|style)\b[^<>]*>").ok()
});
static IMAGE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(?i)<img\b[^<>]*?\bsrc\s*=\s*["']?([^"'\s>]+)"#).ok());

/// Sets the body, as words when it is HTML. Pictures are fetched when the mail is read, so where
/// they come from is listed.
fn set_body(mail: &mut Mail, text: &str, html: Option<bool>) {
    let html = html.unwrap_or_else(|| TAG.as_ref().is_some_and(|t| t.is_match(text)));
    if !html {
        mail.body = shown(text);
        return;
    }
    mail.formatted = true;
    let plain = html2text::from_read(text.as_bytes(), 10_000).unwrap_or_else(|_| text.to_string());
    mail.body = shown(plain.trim_end());
    let pictures: Vec<String> = IMAGE
        .as_ref()
        .map(|r| {
            r.captures_iter(text)
                .filter_map(|c| c.get(1))
                .map(|m| m.as_str())
                // A picture inside the message itself loads nothing.
                .filter(|src| !src.starts_with("data:") && !src.starts_with("cid:"))
                .map(shown)
                .collect()
        })
        .unwrap_or_default();
    if !pictures.is_empty() {
        mail.also("Pictures loaded from", pictures.join("\n"));
    }
}

fn fill(kind: Kind, name: &str, facts: &Map<String, Value>) -> Mail {
    let mut mail = Mail::new(kind);
    let text = |key: &str| facts.get(key).and_then(Value::as_str);
    let flag = |key: &str| facts.get(key).and_then(Value::as_bool);
    let content_type = text("content_type")
        .or_else(|| text("mail_format"))
        .map(str::to_ascii_lowercase);
    let html = match content_type.as_deref() {
        Some("html") | Some("text/html") => Some(true),
        Some("plaintext") | Some("text") | Some("text/plain") => Some(false),
        _ => None,
    };
    let replies = matches!(kind, Kind::Reply | Kind::Forward);
    mail.quotes_original = replies && flag("include_original_content") != Some(false);
    let later = flag("is_schedule") == Some(true)
        || ["schedule_time", "schedule_time_long", "schedule_type"]
            .iter()
            .any(|k| facts.get(*k).is_some_and(|v| !v.is_null()));
    let mut schedule = Vec::new();
    let mut bodies = 0;
    // Added recipients are listed after the named ones.
    let (mut extra_to, mut extra_cc, mut extra_bcc) = (Vec::new(), Vec::new(), Vec::new());
    for (key, value) in facts {
        if value.is_null() {
            continue;
        }
        match key.as_str() {
            "from" | "from_address" if mail.from.is_none() => mail.from = Some(whole(value)),
            "to" | "to_address" => mail.to.extend(addresses(value)),
            "cc" | "cc_address" => mail.cc.extend(addresses(value)),
            "bcc" | "bcc_address" => mail.bcc.extend(addresses(value)),
            "extra_to" => extra_to = addresses(value),
            "extra_cc" => extra_cc = addresses(value),
            "extra_bcc" => extra_bcc = addresses(value),
            "subject" if value.is_string() => mail.subject = Some(whole(value)),
            "content" | "body" | "html" | "html_body" | "text" | "message"
                if value.is_string() && bodies == 0 =>
            {
                bodies += 1;
                let as_html = if key.starts_with("html") {
                    Some(true)
                } else {
                    html
                };
                set_body(&mut mail, value.as_str().unwrap_or_default(), as_html);
            }
            "content_type" | "mail_format" if html.is_some() => {}
            "attachments" => match value.as_array() {
                Some(list) => mail.attachments.extend(list.iter().map(attachment_name)),
                None => mail.attachments.push(attachment_name(value)),
            },
            "attachments_copy" => {
                let n = value.as_array().map_or(1, Vec::len);
                for _ in 0..n {
                    mail.attachments
                        .push("A file copied from an earlier mail".into());
                }
                mail.also("Copied files", whole(value));
            }
            "message_id" => {
                mail.original = Some(Original {
                    id: whole(value),
                    from: None,
                    subject: None,
                });
            }
            "include_original_content" if replies => {}
            "include_signature" if value.is_boolean() => {
                mail.adds_signature = value.as_bool() == Some(true);
            }
            "is_schedule" | "schedule_time" | "schedule_time_long" | "schedule_type"
            | "time_zone"
                if later =>
            {
                schedule.push(format!("{}: {}", words(key).to_lowercase(), whole(value)));
            }
            // Plumbing: which account of the owner's, and the service the tool belongs to.
            "account_id" if value.as_str() == Some("me") => {}
            "service_name" if value.as_str().is_some_and(|s| name.starts_with(s)) => {}
            _ => mail.also(&words(key), whole(value)),
        }
    }
    mail.to.append(&mut extra_to);
    mail.cc.append(&mut extra_cc);
    mail.bcc.append(&mut extra_bcc);
    if later {
        mail.send_at = Some(match text("schedule_time") {
            Some(at) => match text("time_zone") {
                Some(zone) => format!("{} ({})", shown(at), shown(zone)),
                None => shown(at),
            },
            None => schedule.join(", "),
        });
        // The exact fields stay readable: they decide when it goes.
        mail.also("Schedule", schedule.join("\n"));
    }
    mail
}

/// Header words written for mail (`=?UTF-8?B?...?=`), as text.
fn header_words(value: &str) -> String {
    static WORD: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)=\?utf-8\?b\?([A-Za-z0-9+/=]*)\?=").ok());
    static GAP: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\?=\s+=\?").ok());
    let (Some(word), Some(gap)) = (WORD.as_ref(), GAP.as_ref()) else {
        return value.to_string();
    };
    let joined = gap.replace_all(value, "?==?");
    word.replace_all(&joined, |c: &regex::Captures| {
        base64::engine::general_purpose::STANDARD
            .decode(&c[1])
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// A Gmail message of plain headers and one part of text. Anything more involved is `None`, and
/// the card keeps showing it whole as it travels.
fn gmail(args: &Value) -> Option<(Mail, String)> {
    let out = crate::google::outgoing(args)?;
    let (head, body) = out
        .message
        .split_once("\n\n")
        .unwrap_or((out.message.as_str(), ""));
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in head.lines() {
        if line.starts_with([' ', '\t']) {
            let last = headers.last_mut()?;
            last.1.push(' ');
            last.1.push_str(line.trim());
        } else {
            let (name, value) = line.split_once(':')?;
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let mut mail = Mail::new(if out.draft { Kind::Draft } else { Kind::Send });
    let mut html = false;
    for (name, value) in headers {
        let value = header_words(&value);
        let lower = value.to_ascii_lowercase();
        match name.to_ascii_lowercase().as_str() {
            "from" if mail.from.is_none() => mail.from = Some(shown(&value)),
            "to" => mail.to.extend(addresses(&Value::String(value))),
            "cc" => mail.cc.extend(addresses(&Value::String(value))),
            "bcc" => mail.bcc.extend(addresses(&Value::String(value))),
            "subject" if mail.subject.is_none() => mail.subject = Some(shown(&value)),
            "mime-version" => {}
            "content-type" if lower.starts_with("text/plain") => {}
            "content-type" if lower.starts_with("text/html") => html = true,
            "content-transfer-encoding" if lower == "7bit" || lower == "8bit" => {}
            "content-type" | "content-transfer-encoding" => return None,
            _ => mail.also(&shown(&name), shown(&value)),
        }
    }
    set_body(&mut mail, body, Some(html));
    mail.from.get_or_insert_with(|| shown(&out.account));
    for (key, value) in out.other {
        mail.also(&words(&key), shown(&value));
    }
    let does = does(&mail, "Gmail");
    Some((mail, does))
}
