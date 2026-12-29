//! Speaking to one Streamable HTTP MCP server, whichever revision it knows.
//!
//! Since 2026-07-28 every request stands alone and says its own version. Older servers open a
//! session with `initialize` first. Which one a server is comes from a listing, which changes
//! nothing, so a call that does something is never sent twice to find out.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hq_lockbox::Secret;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, WWW_AUTHENTICATE};
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};

use super::params::{self, ParamHeader};

/// The most a server reply may be. A tool reply is cut far below this before a model
/// sees it; the cap only keeps a hostile or broken server from filling memory. An email with a
/// few phone photos in it is well over ten megabytes.
pub(super) const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
/// Pages of a listing that are read.
const MAX_PAGES: usize = 20;
/// Tool names in one hint: enough for a server that lists a few and runs the rest through them.
const MAX_NAMES_SHOWN: usize = 20;
/// The longest input schema a failed call is answered with.
const MAX_SCHEMA_BYTES: usize = 2_000;
const MAX_ERROR_CHARS: usize = 500;

const NOW: &str = "2026-07-28";
/// Revisions with a session, newest first. What HQ uses of them is the same in all four.
const SESSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_HEADER: &str = "MCP-Protocol-Version";
const SESSION_HEADER: &str = "Mcp-Session-Id";

/// Error codes only a server of the current revision gives.
mod code {
    pub const HEADER_MISMATCH: i64 = -32020;
    pub const MISSING_CAPABILITY: i64 = -32021;
    pub const UNSUPPORTED_VERSION: i64 = -32022;
}

#[derive(Debug, thiserror::Error)]
pub enum Fault {
    /// 401. `challenge` is the server's `WWW-Authenticate`.
    #[error("the server wants a sign-in")]
    SignIn { challenge: String },
    /// 403 with `insufficient_scope`: the sign-in holds, and does not reach this far.
    #[error("the sign-in does not allow this")]
    Scope { needs: String },
    /// The server answered no, in MCP's own words.
    #[error("error {error}")]
    Said { status: StatusCode, error: Value },
    /// The server answered no in some other way.
    #[error("HTTP error {status}: {text}")]
    Http { status: StatusCode, text: String },
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

type Reply<T> = std::result::Result<T, Fault>;

impl Fault {
    fn code(&self) -> Option<i64> {
        match self {
            Self::Said { error, .. } => error.get("code")?.as_i64(),
            _ => None,
        }
    }

    /// Whether this may be an older server that wants `initialize` first.
    fn may_want_a_session(&self) -> bool {
        match self {
            Self::Said { error, .. } => match self.code() {
                Some(code::HEADER_MISMATCH | code::MISSING_CAPABILITY) => false,
                Some(code::UNSUPPORTED_VERSION) => error
                    .pointer("/data/supported")
                    .and_then(Value::as_array)
                    .is_some_and(|all| {
                        all.iter()
                            .any(|v| v.as_str().is_some_and(|v| SESSIONS.contains(&v)))
                    }),
                _ => true,
            },
            Self::Http { status, .. } => {
                status.is_client_error() && *status != StatusCode::TOO_MANY_REQUESTS
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Era {
    /// Every request stands alone.
    Now,
    Session {
        version: String,
        id: Option<HeaderValue>,
    },
}

/// What a listing showed of a server.
struct Known {
    era: Era,
    /// Arguments that also travel as headers, by tool.
    headers: HashMap<String, Vec<ParamHeader>>,
}

/// By the server's name and address, for as long as this process runs.
type Servers = HashMap<(String, String), Arc<Known>>;
static KNOWN: LazyLock<Mutex<Servers>> = LazyLock::new(Default::default);

fn known() -> std::sync::MutexGuard<'static, HashMap<(String, String), Arc<Known>>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Forgets how `name` speaks: it is asked again next time.
pub(super) fn forget(name: &str) {
    known().retain(|(n, _), _| n != name);
}

/// The tools of one listing, in the server's order, each with its input schema.
type Listing = Vec<(String, Value)>;
type Listings = HashMap<(String, String), Arc<Listing>>;

/// Each server's last listing. Kept apart from [`KNOWN`], which forgets a server after a refused
/// call, the very moment its listing is wanted.
static LISTED: LazyLock<Mutex<Listings>> = LazyLock::new(Default::default);

/// What the server last listed, when it has been asked since HQ started.
fn listed(name: &str, url: &str) -> Option<Arc<Listing>> {
    let all = LISTED.lock().unwrap_or_else(|e| e.into_inner());
    all.get(&(name.to_string(), url.to_string())).cloned()
}

/// The arguments `tool` takes, so a refused call can be put right without guessing.
pub(super) fn takes(name: &str, url: &str, tool: &str) -> Option<String> {
    let listed = listed(name, url)?;
    let (_, schema) = listed.iter().find(|(n, _)| n == tool)?;
    let schema = (!schema.is_null()).then(|| schema.to_string())?;
    (schema.len() <= MAX_SCHEMA_BYTES).then(|| format!("{tool} takes: {schema}"))
}

/// What to do instead, when the last listing of `name` has no `tool`. Some servers list a few tools
/// that find and run the rest, and a model then calls one of those by its own name.
pub(super) fn not_listed(name: &str, url: &str, tool: &str) -> Option<String> {
    let listed = listed(name, url)?;
    if listed.is_empty() || listed.iter().any(|(n, _)| n == tool) {
        return None;
    }
    let shown = listed.iter().take(MAX_NAMES_SHOWN);
    let shown = shown
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let more = match listed.len().saturating_sub(MAX_NAMES_SHOWN) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some(format!(
        "`{tool}` is not a tool {name} can be asked for directly. It lists: {shown}{more}. If one of \
         these runs other tools by name, call that one and put `{tool}` and its arguments inside \
         `args`, as its schema in {name}_discover says."
    ))
}

/// One server for one piece of work, with what opens it.
pub(super) struct Wire<'a> {
    pub http: &'a Client,
    pub name: &'a str,
    pub url: &'a str,
    pub auth: Option<(HeaderName, HeaderValue)>,
    /// Values to take out of every reply.
    pub secret: Option<&'a Secret>,
}

struct Answer {
    result: Value,
    session: Option<HeaderValue>,
}

impl Wire<'_> {
    fn key(&self) -> (String, String) {
        (self.name.to_string(), self.url.to_string())
    }

    /// Every tool the server has. Also learns how it speaks.
    pub async fn list(&self) -> Reply<Vec<Value>> {
        let before = known().get(&self.key()).map(|k| k.era.clone());
        let era = before.clone().unwrap_or(Era::Now);
        let (era, tools) = match self.pages(&era).await {
            Ok(tools) => (era, tools),
            Err(e) if e.may_want_a_session() => {
                // Also when a session it had is over.
                let session = match self.initialize().await {
                    Ok(session) => session,
                    Err(Fault::SignIn { challenge }) => return Err(Fault::SignIn { challenge }),
                    Err(_) => {
                        known().remove(&self.key());
                        return Err(e);
                    }
                };
                let tools = self.pages(&session).await?;
                (session, tools)
            }
            Err(e) => return Err(e),
        };
        let mut headers = HashMap::new();
        let mut good = Vec::with_capacity(tools.len());
        for tool in tools {
            let name = tool["name"].as_str().unwrap_or_default().to_string();
            match params::headers_of(&tool["inputSchema"]) {
                Ok(h) => {
                    if !h.is_empty() {
                        headers.insert(name, h);
                    }
                    good.push(tool);
                }
                // One bad tool does not take the others with it.
                Err(why) => {
                    tracing::warn!(
                        server = self.name,
                        tool = name,
                        why,
                        "remote_mcp: tool left out"
                    )
                }
            }
        }
        known().insert(self.key(), Arc::new(Known { era, headers }));
        let listing: Listing = good
            .iter()
            .filter_map(|t| Some((t["name"].as_str()?.to_string(), t["inputSchema"].clone())))
            .collect();
        LISTED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.key(), Arc::new(listing));
        Ok(good)
    }

    async fn pages(&self, era: &Era) -> Reply<Vec<Value>> {
        let mut all = Vec::new();
        let mut params = json!({});
        for _ in 0..MAX_PAGES {
            let result = self
                .send(era, "tools/list", params, HeaderMap::new())
                .await?
                .result;
            if let Some(tools) = result["tools"].as_array() {
                all.extend(tools.iter().cloned());
            }
            match result["nextCursor"].as_str() {
                Some(next) if !next.is_empty() => params = json!({"cursor": next}),
                _ => break,
            }
        }
        Ok(all)
    }

    /// Calls a tool once. It is sent again only where the server said it did not look at it.
    pub async fn call(&self, tool: &str, args: &Value) -> Reply<Value> {
        let known_before = known().contains_key(&self.key());
        match self.call_once(tool, args).await {
            Err(e) if known_before && self.not_looked_at(&e) => {
                known().remove(&self.key());
                self.call_once(tool, args).await
            }
            other => other,
        }
    }

    /// A session that is over answers 404, and headers that no longer fit the tool have a code.
    fn not_looked_at(&self, e: &Fault) -> bool {
        let in_session = known()
            .get(&self.key())
            .is_some_and(|k| matches!(k.era, Era::Session { .. }));
        let status = match e {
            Fault::Said { status, .. } | Fault::Http { status, .. } => *status,
            _ => return false,
        };
        e.code() == Some(code::HEADER_MISMATCH) || (in_session && status == StatusCode::NOT_FOUND)
    }

    async fn call_once(&self, tool: &str, args: &Value) -> Reply<Value> {
        let there = known().get(&self.key()).cloned();
        let k = match there {
            Some(k) => k,
            None => {
                self.list().await?;
                known()
                    .get(&self.key())
                    .cloned()
                    .ok_or_else(|| anyhow!("the server's tools were forgotten; try again"))?
            }
        };
        let mut extra = HeaderMap::new();
        if k.era == Era::Now {
            extra.insert("Mcp-Name", params::header_value(tool)?);
            for h in k.headers.get(tool).into_iter().flatten() {
                if let Some((name, value)) = h.of(args)? {
                    extra.insert(name, value);
                }
            }
        }
        let params = json!({"name": tool, "arguments": args});
        let done = self.send(&k.era, "tools/call", params, extra).await;
        // A session that went wrong is not used again.
        if matches!(k.era, Era::Session { .. })
            && let Err(Fault::Http { status, .. } | Fault::Said { status, .. }) = &done
            && status.is_client_error()
            && *status != StatusCode::NOT_FOUND
        {
            known().remove(&self.key());
        }
        Ok(done?.result)
    }

    async fn initialize(&self) -> Reply<Era> {
        let hello = Era::Session {
            version: SESSIONS[0].into(),
            id: None,
        };
        let params = json!({
            "protocolVersion": SESSIONS[0],
            "capabilities": {},
            "clientInfo": client_info(),
        });
        let answer = self
            .send(&hello, "initialize", params, HeaderMap::new())
            .await?;
        let version = answer.result["protocolVersion"].as_str().unwrap_or("");
        if !SESSIONS.contains(&version) {
            return Err(anyhow!("the server speaks a version of MCP that HQ does not").into());
        }
        let era = Era::Session {
            version: version.to_string(),
            id: answer.session,
        };
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let resp = self
            .request(&era)
            .json(&note)
            .send()
            .await
            .map_err(unreachable_words)?;
        if resp.status().is_client_error() || resp.status().is_server_error() {
            return Err(self.refusal(resp).await);
        }
        Ok(era)
    }

    fn request(&self, era: &Era) -> reqwest::RequestBuilder {
        let mut b = self
            .http
            .post(self.url)
            .header("Accept", "application/json, text/event-stream");
        b = match era {
            Era::Now => b.header(VERSION_HEADER, NOW),
            Era::Session { version, id } => {
                let b = b.header(VERSION_HEADER, version);
                match id {
                    Some(id) => b.header(SESSION_HEADER, id.clone()),
                    None => b,
                }
            }
        };
        match &self.auth {
            Some((name, value)) => b.header(name.clone(), value.clone()),
            None => b,
        }
    }

    async fn send(
        &self,
        era: &Era,
        method: &str,
        mut params: Value,
        extra: HeaderMap,
    ) -> Reply<Answer> {
        let id = uuid::Uuid::new_v4().to_string();
        let mut request = self.request(era).headers(extra);
        if *era == Era::Now {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": NOW,
                "io.modelcontextprotocol/clientInfo": client_info(),
                "io.modelcontextprotocol/clientCapabilities": {},
            });
            request = request.header("Mcp-Method", method);
        }
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let resp = request
            .json(&body)
            .send()
            .await
            .map_err(unreachable_words)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(self.refusal(resp).await);
        }
        let session = resp.headers().get(SESSION_HEADER).cloned();
        let reply = if is_stream(&resp) {
            self.read_stream(resp, &id).await?
        } else {
            let text = self.text(resp).await?;
            let v: Value = serde_json::from_str(&text)
                .map_err(|e| anyhow!("the reply to {method} is not JSON: {e}"))?;
            ours(v, &id).ok_or_else(|| anyhow!("the server did not answer {method}"))?
        };
        match reply.get("error") {
            Some(error) if !error.is_null() => Err(Fault::Said {
                status,
                error: error.clone(),
            }),
            _ => Ok(Answer {
                result: reply["result"].clone(),
                session,
            }),
        }
    }

    fn clean(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        match self.secret {
            Some(s) => s.scrub(&text),
            None => text.into_owned(),
        }
    }

    async fn text(&self, resp: Response) -> Result<String> {
        let bytes = crate::web::read_limited(resp, MAX_RESPONSE_BYTES).await?;
        Ok(self.clean(&bytes))
    }

    async fn refusal(&self, resp: Response) -> Fault {
        let status = resp.status();
        if status.is_redirection() {
            return anyhow!(
                "the server answered with a redirect ({status}), which is not followed: set the final URL in remote_mcp"
            )
            .into();
        }
        let challenge = resp
            .headers()
            .get_all(WWW_AUTHENTICATE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(", ");
        if status == StatusCode::UNAUTHORIZED {
            return Fault::SignIn { challenge };
        }
        if status == StatusCode::FORBIDDEN
            && challenge_part(&challenge, "error").as_deref() == Some("insufficient_scope")
        {
            return Fault::Scope {
                needs: challenge_part(&challenge, "scope").unwrap_or_default(),
            };
        }
        let text = match self.text(resp).await {
            Ok(t) => t,
            Err(e) => return e.into(),
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(v) if v["error"].is_object() => Fault::Said {
                status,
                error: v["error"].clone(),
            },
            _ => Fault::Http {
                status,
                text: text.chars().take(MAX_ERROR_CHARS).collect(),
            },
        }
    }

    /// Reads events until the answer to `id`. Progress and the server's own requests go by: HQ
    /// offers it nothing it could ask for.
    async fn read_stream(&self, mut resp: Response, id: &str) -> Reply<Value> {
        let mut buf: Vec<u8> = Vec::new();
        let mut seen = 0;
        loop {
            let chunk = resp.chunk().await.map_err(unreachable_words)?;
            let over = chunk.is_none();
            if let Some(chunk) = chunk {
                seen += chunk.len();
                if seen > MAX_RESPONSE_BYTES {
                    return Err(anyhow!(
                        "Response body too large: over {MAX_RESPONSE_BYTES} bytes"
                    )
                    .into());
                }
                buf.extend(chunk);
            } else {
                buf.extend(b"\n\n");
            }
            while let Some((event, rest)) = next_event(&buf) {
                let data = event_data(&self.clean(event));
                buf = rest.to_vec();
                if let Some(v) = serde_json::from_str::<Value>(&data)
                    .ok()
                    .and_then(|v| ours(v, id))
                {
                    return Ok(v);
                }
            }
            if over {
                return Err(anyhow!("the server closed the connection before it answered").into());
            }
        }
    }
}

fn client_info() -> Value {
    json!({"name": "HQ", "version": env!("CARGO_PKG_VERSION")})
}

fn unreachable_words(e: reqwest::Error) -> anyhow::Error {
    anyhow!("the server could not be reached: {}", e.without_url())
}

fn is_stream(resp: &Response) -> bool {
    resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| {
            t.trim_start()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
        })
}

/// The answer to `id` in what came back: a message, or one of a batch. A server that leaves the id
/// out of an error, or answers with another one, still answered this request: there is no other.
fn ours(v: Value, id: &str) -> Option<Value> {
    let answers = |v: &Value| v.get("result").is_some() || v.get("error").is_some();
    match v {
        Value::Array(all) => all
            .into_iter()
            .find(|v| answers(v) && v["id"].as_str() == Some(id)),
        v if answers(&v) => Some(v),
        _ => None,
    }
}

/// The first whole event of a stream and what follows it.
fn next_event(buf: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut line_start = 0;
    let mut i = 0;
    while i < buf.len() {
        let end = match buf[i] {
            b'\n' => i + 1,
            // The end of what has come so far may hide the second half of a line's end.
            b'\r' if i + 1 == buf.len() => return None,
            b'\r' if buf[i + 1] == b'\n' => i + 2,
            b'\r' => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        if i == line_start {
            return Some((&buf[..i], &buf[end..]));
        }
        line_start = end;
        i = end;
    }
    None
}

fn event_data(event: &str) -> String {
    event
        .split(['\n', '\r'])
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One `name="value"` of a `WWW-Authenticate` header.
pub(super) fn challenge_part(challenge: &str, name: &str) -> Option<String> {
    let mut rest = challenge;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',', '=']);
        let end = rest.find([' ', '\t', ',', '='])?;
        let (word, after) = rest.split_at(end);
        // `Bearer` and its like stand alone.
        let Some(value) = after.trim_start().strip_prefix('=') else {
            rest = after;
            continue;
        };
        let value = value.trim_start();
        let (value, after) = match value.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => value.split_at(value.find([' ', '\t', ',']).unwrap_or(value.len())),
        };
        if word.eq_ignore_ascii_case(name) {
            return Some(value.to_string());
        }
        rest = after;
    }
}

/// A value as a header carries it (the specification's "Value Encoding").
pub(super) fn encoded(value: &str) -> String {
    let plain = value.bytes().all(|b| matches!(b, 0x20..=0x7e | b'\t'))
        && value.trim() == value
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if plain {
        value.to_string()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(value))
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
