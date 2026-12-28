//! `lockbox` and `lockbox_call`: HQ's own chat uses the owner's keys by name.
//!
//! `lockbox` says what is in the Lockbox and what it was used for. `lockbox_call` sends one request
//! with one item on it: the model names the item and writes the request, this file puts the value on
//! and takes it out of the reply. The model never holds a value, so there is none for it to repeat,
//! and none in what goes to its provider.
//!
//! An item goes only to the sites the owner named when they put it in, redirects are not followed,
//! and headers that could change who is asked or what is done are refused.
//!
//! Reading needs no card: the owner put the key in for this. A request that changes something waits
//! for the owner (`changes_something`, asked by the approval layer), and runs only with the secret
//! that layer sets. A chat that has read outside text may still read with a key: such a request goes
//! to the owner's own account at a site the owner chose, where the writer of that text sees nothing.

use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use hq_core::types::ValidationResult;
use hq_lockbox::{Access, Kind, Lockbox, LockboxError, SendAs};
use hq_tool_api::connected;
use reqwest::Method;
use serde_json::{Value, json};
use url::Url;

use crate::owner_attestation;
pub mod door;
pub(crate) mod logins;
pub mod request;
use door::Door;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "lockbox";
pub const CALL_TOOL: &str = "lockbox_call";

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;
/// What of a reply the model gets; the rest is said to be missing.
const MAX_REPLY_CHARS: usize = 100_000;
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Longer than any real API address, short of a way to carry a document out in one.
const MAX_URL: usize = 4_000;
const MAX_USES: usize = 50;
const CARD_BODY_CHARS: usize = 1_500;

/// One request, checked.
struct Call {
    item: String,
    method: Method,
    url: Url,
    headers: Vec<(String, String)>,
    body: Option<Value>,
}

impl Call {
    fn parse(args: &Value) -> Result<Self> {
        let item = arg_str(args, "item");
        hq_lockbox::check_name(&item)?;
        let method = match arg_str(args, "method").to_ascii_uppercase().as_str() {
            "" | "GET" => Method::GET,
            "HEAD" => Method::HEAD,
            "POST" => Method::POST,
            "PUT" => Method::PUT,
            "PATCH" => Method::PATCH,
            "DELETE" => Method::DELETE,
            other => bail!("{other:?} is not a method this tool sends"),
        };
        let raw = arg_str(args, "url");
        if raw.len() > MAX_URL {
            bail!("the address is longer than {MAX_URL} characters");
        }
        let url = Url::parse(&raw).context("`url` is a whole address, https://...")?;
        let mut headers = Vec::new();
        for (name, value) in args
            .get("headers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let value = value.as_str().context("a header value is text")?;
            if !header_is_plain(name) {
                bail!("the header {name:?} is set by HQ or not allowed here");
            }
            headers.push((name.clone(), value.to_string()));
        }
        let body = args.get("body").filter(|b| !b.is_null()).cloned();
        if body
            .as_ref()
            .is_some_and(|b| b.to_string().len() > MAX_BODY_BYTES)
        {
            bail!("the body is larger than {MAX_BODY_BYTES} bytes");
        }
        if body.is_some() && matches!(method, Method::GET | Method::HEAD) {
            bail!("a {method} request carries no body");
        }
        Ok(Self {
            item,
            method,
            url,
            headers,
            body,
        })
    }

    fn body_json(&self) -> Option<Value> {
        match self.body.as_ref()? {
            Value::String(text) => serde_json::from_str(text).ok(),
            other => Some(other.clone()),
        }
    }

    /// Whether this only looks. Some services read with POST: a search, a query with filters, a
    /// GraphQL query. Anything not plainly one of those counts as a change.
    fn only_reads(&self) -> bool {
        if matches!(self.method, Method::GET | Method::HEAD) {
            return !address_acts(&self.url);
        }
        if self.method != Method::POST {
            return false;
        }
        let Some(body) = self.body_json() else {
            return false;
        };
        let last = self
            .url
            .path_segments()
            .and_then(|mut s| s.rfind(|p| !p.is_empty()))
            .unwrap_or("")
            .to_ascii_lowercase();
        let text = |key: &str| body.get(key).and_then(Value::as_str);
        match last.rsplit(':').next().unwrap_or("") {
            "search" | "_search" => true,
            // `query` may also run SQL, which can change anything: only a filter is a look.
            "query" => ["query", "sql", "statement", "statements", "command"]
                .iter()
                .all(|k| body.get(*k).is_none()),
            "graphql" => text("query").is_some_and(graphql_only_reads),
            _ => false,
        }
    }

    fn needs(&self) -> Access {
        if self.only_reads() {
            Access::Read
        } else {
            Access::Act
        }
    }

    fn what(&self) -> String {
        format!("{} {}", self.method, self.url.host_str().unwrap_or("?"))
    }
}

/// Some APIs act on a GET: a text message gateway that sends on `/sendsms?to=..`, or one that takes
/// the deed as a parameter (`?action=delete`). Those are changes, whatever the method says.
fn address_acts(url: &Url) -> bool {
    const DEEDS: &[&str] = &[
        "send",
        "sendsms",
        "sendmessage",
        "sendmail",
        "sendemail",
        "sendbulk",
        "delete",
    ];
    const KEYS: &[&str] = &[
        "action",
        "cmd",
        "command",
        "op",
        "operation",
        "method",
        "act",
        "do",
        "task",
    ];
    let deed = |s: &str| {
        connected::words_of(s)
            .iter()
            .any(|w| DEEDS.contains(&w.as_str()))
    };
    // `form_urlencoded` also undoes percent escapes in a path segment.
    let in_path = url.path_segments().into_iter().flatten().any(|segment| {
        url::form_urlencoded::parse(segment.as_bytes()).any(|(k, v)| deed(&k) || deed(&v))
    });
    in_path
        || url
            .query_pairs()
            .any(|(k, v)| KEYS.contains(&k.to_ascii_lowercase().as_str()) && deed(&v))
}

/// A GraphQL document with no mutation in it. The word anywhere counts, so a query that merely
/// mentions one asks the owner, never the other way round.
pub(crate) fn graphql_only_reads(document: &str) -> bool {
    let lower = document.to_ascii_lowercase();
    !document.trim().is_empty() && !lower.contains("mutation") && !lower.contains("subscription")
}

/// Headers a model may set. One that says who is asking, where the request goes or what it really
/// does is HQ's.
fn header_is_plain(name: &str) -> bool {
    const PARTS: &[&str] = &[
        "auth",
        "token",
        "cookie",
        "host",
        "forward",
        "proxy",
        "method",
        "override",
        "secret",
        "key",
        "connection",
        "length",
        "encoding",
        "upgrade",
        "expect",
        "origin",
        "referer",
        "original",
        "rewrite",
    ];
    let lower = name.to_ascii_lowercase();
    // A repeat of a write is told apart by this one, and it names nothing.
    if lower == "idempotency-key" {
        return true;
    }
    !lower.is_empty()
        && lower
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !PARTS.iter().any(|p| lower.contains(p))
}

/// Whether the owner is asked first. A call that cannot be read counts as one that changes
/// something.
pub fn changes_something(args: &Value) -> bool {
    Call::parse(args).map_or(true, |c| !c.only_reads())
}

/// What a request is in the Lockbox's record: the method and the host.
pub fn record_words(args: &Value) -> Option<String> {
    Some(Call::parse(args).ok()?.what())
}

/// The item a request uses and how far it goes with it.
pub(crate) fn wants(lockbox: &Lockbox, args: &Value) -> Option<(hq_lockbox::Meta, Access)> {
    let call = Call::parse(args).ok()?;
    Some((lockbox.meta(&call.item).ok()?, call.needs()))
}

/// What a request that changes something goes to, for the Skip permissions switch: the site and path,
/// the GraphQL document if it sends one, and whether it deletes. `None` for one that only looks, or
/// that the tool refuses anyway.
pub(crate) fn change(args: &Value) -> Option<Change> {
    let call = Call::parse(args).ok().filter(|c| !c.only_reads())?;
    let document = call
        .body_json()
        .and_then(|b| b.get("query").and_then(Value::as_str).map(str::to_string));
    Some(Change {
        place: format!(
            "{}{}",
            call.url.host_str().unwrap_or("").to_ascii_lowercase(),
            call.url.path()
        ),
        // For a GET that acts, the deed may be in the parameters.
        path: match call.url.query() {
            Some(query) if matches!(call.method, Method::GET | Method::HEAD) => {
                format!("{}?{query}", call.url.path())
            }
            _ => call.url.path().to_string(),
        },
        document: document.unwrap_or_default(),
        deletes: call.method == Method::DELETE,
    })
}

pub(crate) struct Change {
    pub(crate) place: String,
    pub(crate) path: String,
    pub(crate) document: String,
    pub(crate) deletes: bool,
}

/// What a call would do, for the approval card.
pub fn describe(args: &Value) -> Option<String> {
    let call = Call::parse(args).ok()?;
    let label = hq_lockbox::installed()
        .and_then(|b| b.meta(&call.item))
        .map_or_else(|_| call.item.clone(), |m| m.label);
    let does = match call.method {
        Method::DELETE => "delete something",
        Method::POST => "add or send something",
        _ => "change something",
    };
    let mut out = format!(
        "Use your {label} key to {does}.\n{} {}",
        call.method, call.url
    );
    if let Some(body) = &call.body {
        let text = match body {
            Value::String(t) => t.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        };
        let shown: String = text.chars().take(CARD_BODY_CHARS).collect();
        out.push_str("\n\n");
        out.push_str(&shown);
        let rest = text.chars().count().saturating_sub(CARD_BODY_CHARS);
        if rest > 0 {
            out.push_str(&format!("\n[{rest} more characters are not shown here]"));
        }
    }
    Some(out)
}

async fn read_reply(mut resp: reqwest::Response) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if out.len() + chunk.len() > MAX_REPLY_BYTES {
            bail!("the reply is larger than {MAX_REPLY_BYTES} bytes; ask for fewer results");
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Sends `call` with its item on it. The value lives from here to the end of this function.
async fn send(lockbox: &Lockbox, call: Call, door: &Door, args: &Value) -> Result<Value> {
    let looks = call.only_reads();
    let access = call.needs();
    let item = lockbox.meta(&call.item)?;
    if item.kind == Kind::WebsiteLogin {
        bail!(
            "{:?} is a website login: `browser` types it into its site",
            item.name
        );
    }
    // Before anybody is asked: a card for a place the item never goes to is no use to the owner.
    item.require(&call.url)?;
    // A change got here with the owner's yes to exactly this call (`execute`).
    let opened = door
        .open(lockbox, args, &item, access, &call.what(), !looks)
        .await?;
    // And again on the opened item: only there are its sites proven.
    opened.meta.require(&call.url)?;
    let (name, value) = opened.secret.header(&opened.meta)?;
    let mut auth = reqwest::header::HeaderValue::from_str(&value)
        .map_err(|_| anyhow::anyhow!("the key holds a character a header cannot carry"))?;
    auth.set_sensitive(true);

    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .user_agent("hq")
        .build()?;
    let mut req = http.request(call.method.clone(), call.url.clone());
    for (n, v) in &call.headers {
        req = req.header(n, v);
    }
    req = match &call.body {
        Some(Value::String(text)) => {
            let typed = call
                .headers
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case("content-type"));
            let req = req.body(text.clone());
            if typed {
                req
            } else {
                req.header("Content-Type", "application/json")
            }
        }
        Some(other) => req.json(other),
        None => req,
    };
    // Last, so nothing above can take its place.
    let mut built = req.build()?;
    built.headers_mut().insert(
        reqwest::header::HeaderName::from_bytes(name.as_bytes())?,
        auth,
    );
    let clean = |text: &str| opened.secret.scrub(text);
    let resp = http
        .execute(built)
        .await
        .map_err(|e| anyhow::anyhow!("{}", clean(&format!("{:#}", anyhow::Error::from(e)))))?;
    let status = resp.status();
    if !status.is_success() {
        lockbox.failed(&opened, &call.what())?;
    }
    let kind = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if status.is_redirection() {
        bail!(
            "{} answered with a redirect ({status}), which is not followed: a key is not sent on to another address",
            call.what()
        );
    }
    let bytes = read_reply(resp).await?;
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok(json!({
            "status": status.as_u16(),
            "content_type": kind,
            "note": format!("{} bytes that are not text, not shown", bytes.len()),
        }));
    };
    let text = clean(text);
    let total = text.chars().count();
    let mut out = json!({"status": status.as_u16()});
    if total > MAX_REPLY_CHARS {
        let cut: String = text.chars().take(MAX_REPLY_CHARS).collect();
        out["body"] = json!(cut);
        out["note"] = json!(format!(
            "cut at {MAX_REPLY_CHARS} of {total} characters; ask for fewer results or fields"
        ));
    } else {
        out["body"] = serde_json::from_str(&text).unwrap_or(json!(text));
    }
    Ok(out)
}

fn send_words(send: &SendAs) -> String {
    match send {
        SendAs::Bearer => "bearer".into(),
        SendAs::Basic => "basic".into(),
        SendAs::Header(name) => format!("header:{name}"),
        SendAs::Nowhere => "typed into the site".into(),
    }
}

/// What is in the Lockbox, by name.
pub struct LockboxTool {
    pub door: Door,
}

#[async_trait]
impl HqTool for LockboxTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "The Lockbox: the owner's API keys and tool sign-ins, kept on this machine. `list` (default) \
         names what is there and which sites each works on; `uses` shows what was used, when and by \
         whom. Values are never shown to anyone. To use a key call `lockbox_call`. To add one call \
         `secret_request` with target_kind `lockbox` (a helper or outside agent calls `lockbox_request`): the owner types it on a card. Never ask for a \
         key in the chat."
    }
    fn search_hint(&self) -> Option<&str> {
        Some("the owner's API keys and tool sign-ins")
    }
    fn category(&self) -> &str {
        TOOL
    }
    fn is_read_only(&self) -> bool {
        true
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "uses"]}
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let lockbox = hq_lockbox::installed()?;
        if arg_str(&args, "action") == "uses" {
            if self.door.is_outside() {
                bail!("the record of uses is shown in HQ only");
            }
            return Ok(json!({"uses": lockbox.uses(MAX_USES)}));
        }
        let theirs = door::levels::Theirs::of(&self.door, &lockbox, &args)?;
        let items: Vec<Value> = lockbox
            .list()
            .iter()
            // There can be hundreds, and which sites the owner has accounts on is nobody's to list:
            // `browser` names the ones they switched on.
            .filter(|m| m.kind != Kind::WebsiteLogin)
            .filter_map(|m| Some((m, theirs.may(&m.name)?)))
            .map(|(m, may)| {
                let mut one = json!({
                    "item": m.name,
                    "label": m.label,
                    "kind": m.kind,
                    "sites": m.origins,
                    "sent_as": send_words(&m.send_as),
                    "on": m.on,
                });
                if !may.is_empty() {
                    one["you_may"] = json!(may);
                }
                one
            })
            .collect();
        let mut out = json!({"items": items});
        if let Some(why) = lockbox.trouble() {
            out["cannot_be_used_now"] = json!(why);
        }
        Ok(out)
    }
}

/// One request to a tool of the owner's, with their key on it.
pub struct LockboxCallTool {
    pub door: Door,
}

#[async_trait]
impl HqTool for LockboxCallTool {
    fn name(&self) -> &str {
        CALL_TOOL
    }
    fn description(&self) -> &str {
        "Call an online tool's API with a key from the Lockbox. One request, to Notion, Linear or any \
         REST or GraphQL service. Name the `item`; HQ adds the key itself, so never write an \
         Authorization header or a key. Works only on the sites the owner named for that item. \
         Reading runs at once, POST searches and GraphQL queries included; anything that adds, \
         changes, sends or deletes waits for the owner."
    }
    fn category(&self) -> &str {
        TOOL
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "item": {"type": "string", "description": "Name from `lockbox`"},
                "method": {"type": "string", "enum": ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"]},
                "url": {"type": "string", "description": "The whole address, query included"},
                "headers": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Extra headers such as a version; never a key"},
                "body": {"description": "JSON, or text"}
            },
            "required": ["item", "url"]
        })
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(check(args, &self.door))
    }

    /// Said before the owner is asked: a card for a call that could never run wastes their tap.
    async fn cannot_run_now(&self, _args: &Value) -> Option<String> {
        match hq_lockbox::installed() {
            Ok(b) => b.trouble(),
            Err(e) => Some(e.to_string()),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let call = Call::parse(&args)?;
        if self.door.is_outside() && !call.only_reads() && !owner_attestation::granted(&args) {
            bail!(door::NOT_FROM_HERE);
        }
        owner_attestation::require_when(!call.only_reads(), &args)?;
        send(&*hq_lockbox::installed()?, call, &self.door, &args).await
    }
}

/// A mistake in a call, said before anybody is asked: the item is there, on, and for that site.
fn check(args: &Value, door: &Door) -> Result<()> {
    let call = Call::parse(args)?;
    let lockbox = hq_lockbox::installed()?;
    let meta = lockbox.meta(&call.item)?;
    if door::levels::Theirs::of(door, &lockbox, args)?
        .may(&meta.name)
        .is_none()
    {
        return Err(LockboxError::NotFound(meta.name).into());
    }
    if meta.kind == Kind::WebsiteLogin {
        bail!("{:?} is a website login, not a key for requests", meta.name);
    }
    if crate::google::sign_in::is_google(&meta) {
        bail!("{:?} is a Google sign-in: use the `google` tool", meta.name);
    }
    if crate::github_user::account::is_github(&meta) {
        bail!(
            "{:?} is the GitHub connection: use the `github` tool",
            meta.name
        );
    }
    if meta.kind == Kind::SignIn {
        bail!(
            "{0:?} is a sign-in to a tool with tools of its own: use `{0}_discover` and `{0}_call`",
            meta.name
        );
    }
    if !meta.on {
        return Err(hq_lockbox::LockboxError::Off(meta.name).into());
    }
    meta.require(&call.url)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_logins;
#[cfg(test)]
mod tests;
