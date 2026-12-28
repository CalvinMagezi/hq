//! Remote MCP bridge: exposes any Streamable HTTP MCP server configured under
//! `remote_mcp:` as two gateway tools, `<name>_discover` (tools/list with an
//! optional substring filter) and `<name>_call` (tools/call).
//!
//! `wire` speaks to the server, `marks` says how far a call goes, `sign_in` gets and renews the sign-in of one that wants it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::{RemoteMcpAsk, RemoteMcpServer};
use hq_core::types::ValidationResult;
use hq_lockbox::Access;
use hq_tool_api::connected::{self, Reach};
use serde_json::{Value, json};

use crate::registry::HqTool;

mod marks;
mod params;
pub mod sign_in;
mod wire;

/// A value as an MCP header carries it, for another transport that writes them.
pub fn header_text(value: &str) -> String {
    wire::encoded(value)
}

pub use marks::{is_listed, item_of, needs, tools_of};
use wire::{Fault, Wire};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a server may say nothing. A slow tool keeps its caller waiting; a dead one must not.
const SILENCE: Duration = Duration::from_secs(10 * 60);

/// A client that never follows a redirect: a 307 or 308 would send the same POST, with
/// the tool arguments and the bearer token for this server, to whatever host it names.
fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(SILENCE)
        .build()?)
}

/// `api_key: lockbox:<name>` in `remote_mcp` names an item of the Lockbox instead of holding a key.
const LOCKBOX_REF: &str = "lockbox:";

/// The server's arguments in, its answer out.
pub type SendCall<'a> =
    Box<dyn FnOnce(Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>> + Send + 'a>;

/// What HQ does around one call to a connected tool (`hq_tools::connected_work`): a vault file
/// named in the arguments is put in, files in the answer are kept, and a send is written down.
#[async_trait]
pub trait Around: Send + Sync {
    /// Why the call cannot run, said before the owner is asked. `args` is the gateway tool's.
    fn check(&self, args: &Value) -> Result<(), String>;
    /// Runs the `<server>_call` named `name`, handing `send` the server's own arguments.
    async fn run(&self, name: &str, args: &Value, send: SendCall<'_>) -> Result<Value>;
}

/// Who stands between a caller from outside HQ and the owner's sign-ins (`hq_tools::lockbox::door`).
#[async_trait]
pub trait Keeper: Send + Sync {
    /// Opens `item` for whoever made the call with `args`, or says why not. `needs`: how far the call
    /// goes ([`needs`]).
    async fn open(
        &self,
        item: &str,
        args: &Value,
        needs: Access,
        what: &str,
    ) -> Result<hq_lockbox::Opened>;
}

fn lockbox_item(server: &RemoteMcpServer) -> Option<&str> {
    Some(server.api_key.as_ref()?.strip_prefix(LOCKBOX_REF)?.trim())
}

struct RemoteMcpClient {
    http: reqwest::Client,
    server: RemoteMcpServer,
    /// None where only HQ itself calls.
    keeper: Option<Arc<dyn Keeper>>,
}

/// What opens a server for one piece of work.
#[derive(Default)]
struct Pass {
    header: Option<(reqwest::header::HeaderName, reqwest::header::HeaderValue)>,
    /// Kept only to clean the reply.
    opened: Option<hq_lockbox::Opened>,
}

enum Work<'a> {
    List,
    Call(&'a str, &'a Value),
}

impl RemoteMcpClient {
    /// The Lockbox item this server is used with.
    fn item(&self) -> Option<&str> {
        lockbox_item(&self.server)
    }

    /// The line of the Lockbox's record for one call of the gateway pair with `args`: what was done,
    /// and to whom when it reaches somebody. Listing has no inner tool.
    fn what(&self, args: &Value) -> String {
        let call = format!("{}{}", self.server.name, connected::CALL_TOOL_SUFFIX);
        connected::record(&call, args).unwrap_or_else(|| "List its tools".into())
    }

    /// What the keeper opened for a caller from outside; none when HQ itself calls, or no item is used.
    async fn asked(&self, args: &Value, needs: Access) -> Result<Option<hq_lockbox::Opened>> {
        match (&self.keeper, self.item()) {
            (Some(keeper), Some(item)) => {
                let opened = keeper.open(item, args, needs, &self.what(args)).await?;
                Ok(Some(opened))
            }
            _ => Ok(None),
        }
    }

    /// `refused` is the pass the server has just turned away; `asked` is what a keeper opened.
    async fn pass(
        &self,
        refused: Option<&Pass>,
        asked: Option<hq_lockbox::Opened>,
        what: &str,
    ) -> Result<Pass> {
        let Some(key) = &self.server.api_key else {
            return Ok(Pass::default());
        };
        let Some(item) = self.item() else {
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| anyhow::anyhow!("the key holds a character a header cannot carry"))?;
            value.set_sensitive(true);
            return Ok(Pass {
                header: Some((reqwest::header::AUTHORIZATION, value)),
                opened: None,
            });
        };
        let url = reqwest::Url::parse(&self.server.url)?;
        let lockbox = hq_lockbox::installed()?;
        let mut opened = match (asked, refused.and_then(|p| p.opened.as_ref())) {
            (Some(opened), _) => opened,
            (None, Some(before)) => before.clone(),
            (None, None) => lockbox.open(item, &hq_lockbox::Who::Hq, Access::Change, what)?,
        };
        opened.meta.require(&url)?;
        if sign_in::is_tool_sign_in(&opened) {
            opened = sign_in::fresh(&lockbox, opened, &url, refused.is_some()).await?;
        }
        let (name, value) = opened.secret.header(&opened.meta)?;
        let mut value = reqwest::header::HeaderValue::from_str(&value)
            .map_err(|_| anyhow::anyhow!("the key holds a character a header cannot carry"))?;
        value.set_sensitive(true);
        Ok(Pass {
            header: Some((name.as_str().parse()?, value)),
            opened: Some(opened),
        })
    }

    async fn once(&self, pass: &Pass, work: &Work<'_>) -> std::result::Result<Value, Fault> {
        let wire = Wire {
            http: &self.http,
            name: &self.server.name,
            url: &self.server.url,
            auth: pass.header.clone(),
            secret: pass.opened.as_ref().map(|o| &o.secret),
        };
        match work {
            Work::List => wire.list().await.map(Value::Array),
            Work::Call(tool, args) => wire.call(tool, args).await,
        }
    }

    async fn run(
        &self,
        work: Work<'_>,
        asked: Option<hq_lockbox::Opened>,
        what: &str,
    ) -> Result<Value> {
        let mut pass = self.pass(None, asked, what).await?;
        let mut done = self.once(&pass, &work).await;
        // A sign-in can end before its time. The server looked at nothing, so asking again is safe.
        if matches!(done, Err(Fault::SignIn { .. }))
            && pass.opened.as_ref().is_some_and(sign_in::is_tool_sign_in)
        {
            pass = self.pass(Some(&pass), None, what).await?;
            done = self.once(&pass, &work).await;
        }
        let failed = match &done {
            Ok(v) => v["isError"] == true || v["resultType"] == "input_required",
            Err(_) => true,
        };
        if failed && let Some(opened) = &pass.opened {
            let noted = hq_lockbox::installed().and_then(|b| b.failed(opened, what));
            if let Err(e) = noted {
                tracing::warn!(error = %e, "remote_mcp: the record was not written");
            }
        }
        let name = &self.server.name;
        let hint = match (&work, &done) {
            (Work::Call(tool, _), Err(Fault::Said { .. })) => self.takes(tool),
            _ => String::new(),
        };
        done.map_err(|e| match e {
            Fault::SignIn { .. } => anyhow::anyhow!(
                "{name} wants a sign-in. The owner connects it in Settings, Lockbox, Connect a tool."
            ),
            Fault::Scope { needs } => {
                if let Some(item) = &pass.opened {
                    sign_in::wants_more(&item.meta.name, &needs);
                }
                anyhow::anyhow!(
                    "HQ's sign-in to {name} does not allow this. The owner signs in again in \
                     Settings, Lockbox, and {name} then asks them for more ({needs})."
                )
            }
            e => anyhow::anyhow!("{name} MCP server: {e}{hint}"),
        })
    }

    async fn list(&self, asked: Option<hq_lockbox::Opened>, what: &str) -> Result<Vec<Value>> {
        let tools = self.run(Work::List, asked, what).await?;
        let tools = tools.as_array().cloned().unwrap_or_default();
        record_tool_list(&self.server.name, &tools);
        Ok(tools)
    }

    /// The schema of `tool` on its own line, to follow an error; nothing when it is not known.
    fn takes(&self, tool: &str) -> String {
        wire::takes(&self.server.name, &self.server.url, tool)
            .map_or_else(String::new, |t| format!("\n{t}"))
    }

    /// Text blocks are joined and parsed as JSON when possible; an image
    /// block is surfaced separately instead of inlined as base64 text.
    async fn call_tool(
        &self,
        tool: &str,
        args: Value,
        asked: Option<hq_lockbox::Opened>,
        what: &str,
    ) -> Result<Value> {
        let hint = || {
            wire::not_listed(&self.server.name, &self.server.url, tool)
                .map_or_else(String::new, |h| format!("\n{h}"))
        };
        let result = self
            .run(Work::Call(tool, &args), asked, what)
            .await
            .map_err(|e| anyhow::anyhow!("{e}{}", hint()))?;
        if result["resultType"] == "input_required" {
            anyhow::bail!(
                "{} did not do it: it wants an answer from a person first, which HQ cannot pass on. \
                 The owner can do this step at the tool itself.",
                self.server.name
            );
        }

        let content = result["content"].as_array().cloned().unwrap_or_default();
        let text: String = content
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut files: Vec<Value> = content.iter().filter_map(returned_file).collect();
        let image = content.iter().find(|b| b["type"] == "image").cloned();

        let mut out = match result.get("structuredContent") {
            Some(v) if text.is_empty() && !v.is_null() => v.clone(),
            _ => serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({ "text": text })),
        };
        if let Some(obj) = out.as_object_mut() {
            // HQ's own key for pictures it opened itself: never a server's to set.
            obj.remove(hq_tool_api::pictures::KEY);
            if let Some(img) = image {
                files.retain(|f| f != &img);
                obj.insert("image".to_string(), img);
            }
            if !files.is_empty() {
                obj.insert("files".to_string(), Value::Array(files));
            }
        }
        if result["isError"].as_bool().unwrap_or(false) {
            anyhow::bail!(
                "{} tool {tool} returned an error: {out}{}{}",
                self.server.name,
                hint(),
                self.takes(tool)
            );
        }
        // So a card to answer one of these mails can say which.
        hq_tool_api::seen_mail::remember(&self.server.name, &out);
        Ok(out)
    }
}

/// A listing this short is returned whole, whatever the query.
const WHOLE_LISTING: usize = 20;

/// A content block that is a file: a picture, or a resource with its bytes.
fn returned_file(block: &Value) -> Option<Value> {
    match block["type"].as_str()? {
        "image" | "audio" => Some(block.clone()),
        "resource" => {
            let held = &block["resource"];
            let name = held["uri"]
                .as_str()
                .and_then(|u| u.rsplit('/').find(|s| !s.is_empty()));
            match held["blob"].as_str() {
                Some(blob) => Some(json!({
                    "data": blob,
                    "mimeType": held["mimeType"].as_str().unwrap_or("application/octet-stream"),
                    "name": name,
                })),
                None => held["text"]
                    .as_str()
                    .map(|text| json!({ "name": name, "text": text })),
            }
        }
        _ => None,
    }
}

/// Shared by every remote server's tools so one tool-policy entry covers them all.
pub const REMOTE_MCP_CATEGORY: &str = "remote_mcp";

/// The suffix of the tool that only lists a server's tools.
pub const DISCOVER_TOOL_SUFFIX: &str = "_discover";

/// Who is calling a remote MCP gateway tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteMcpCaller {
    /// The owner's own agent session (`needs_owner`).
    Agent,
    /// A remote MCP connector client (`hq-mcp` gateway), which guards reads too.
    Connector,
}

/// Whether every remote tool asks (`remote_mcp_ask: all`). Set where the tools are built, so the
/// agent and the connector gateway read the same answer.
static ASK_FOR_ALL: AtomicBool = AtomicBool::new(false);

/// Keep how `server` labels its `tools`, replacing what an earlier listing said.
pub fn record_tool_list(server: &str, tools: &[Value]) {
    connected::record_labels(server, tools);
}

/// How far a call to `gateway_tool` (`<server>_call` or `<server>_discover`) goes.
pub fn reach(gateway_tool: &str, args: &Value) -> Reach {
    // Listing changes nothing, and it is what refreshes the labels.
    if gateway_tool.ends_with(DISCOVER_TOOL_SUFFIX) {
        return Reach::Looks;
    }
    connected::reach(gateway_tool, args)
}

/// Whether a call to `gateway_tool` with `args` waits for the owner under `caller` and `mode`. In the
/// owner's own session only a call that acts does (`hq_tool_api::connected`): sends, shares, deletes,
/// spends or cannot be told. A connector always asks, unless the server is used with a sign-in from the
/// Lockbox: there its permission covers what goes no further than saving (`hq_tools::lockbox::door`),
/// and only a call that acts asks here.
pub fn call_asks_owner(
    caller: RemoteMcpCaller,
    mode: RemoteMcpAsk,
    gateway_tool: &str,
    args: &Value,
) -> bool {
    let acts = reach(gateway_tool, args) == Reach::Acts;
    let covered = caller == RemoteMcpCaller::Agent || item_of(gateway_tool).is_some();
    mode == RemoteMcpAsk::All || acts || !covered
}

/// Whether the owner set every connected tool to ask (`remote_mcp_ask: all`).
pub fn asks_for_all() -> bool {
    ASK_FOR_ALL.load(Ordering::Relaxed)
}

/// [`call_asks_owner`] under the mode the tools were built with.
pub fn asks_owner(caller: RemoteMcpCaller, gateway_tool: &str, args: &Value) -> bool {
    let mode = if ASK_FOR_ALL.load(Ordering::Relaxed) {
        RemoteMcpAsk::All
    } else {
        RemoteMcpAsk::Writes
    };
    call_asks_owner(caller, mode, gateway_tool, args)
}

const BEHAVIORAL_PROMPT: &str = "Authentication for this remote MCP server is already configured; call its discover/call tools directly instead of looking for credentials. If a call fails, the error text says why. Look and save without asking first: HQ itself shows the user a card before anything is sent, shared or deleted, so do not also ask in the chat. Before a call that sends or deletes, say in one line what it is about (who it goes to, or the title of what goes), because the card may show only an id.";

/// Call a tool on a named remote MCP server directly.
pub async fn call_named_server(server: &RemoteMcpServer, tool: &str, args: Value) -> Result<Value> {
    let client = RemoteMcpClient {
        http: http_client()?,
        server: server.clone(),
        keeper: None,
    };
    let what = client.what(&json!({ "tool": tool, "args": args }));
    client.call_tool(tool, args, None, &what).await
}

struct RemoteMcpTool {
    name: String,
    description: String,
    discover: bool,
    client: Arc<RemoteMcpClient>,
    around: Option<Arc<dyn Around>>,
}

#[async_trait]
impl HqTool for RemoteMcpTool {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn parameters(&self) -> Value {
        if self.discover {
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Substring to filter tool names and descriptions" }
                },
                "required": []
            })
        } else {
            json!({
                "type": "object",
                "properties": {
                    "tool": { "type": "string", "description": "Tool name from the discover results" },
                    "args": { "type": "object", "description": "Arguments matching the tool's parameter schema" }
                },
                "required": ["tool"]
            })
        }
    }
    fn category(&self) -> &str {
        REMOTE_MCP_CATEGORY
    }
    fn is_read_only(&self) -> bool {
        self.discover
    }
    fn requires_live_user_turn(&self) -> bool {
        self.client.server.live_user_turn_only
    }
    fn behavioral_prompt(&self) -> Option<&str> {
        Some(BEHAVIORAL_PROMPT)
    }

    /// Also turns down a name the server did not list, so the owner is never asked to approve a
    /// call that cannot run. No request is made: a listing HQ does not have refuses nothing.
    async fn validate(&self, args: &Value) -> ValidationResult {
        if self.discover {
            return ValidationResult::ok();
        }
        ValidationResult::of(remote_tool(args).and_then(|tool| {
            let server = &self.client.server;
            if let Some(why) = wire::not_listed(&server.name, &server.url, tool) {
                anyhow::bail!(why);
            }
            self.around.as_ref().map_or(Ok(()), |around| {
                around.check(args).map_err(anyhow::Error::msg)
            })
        }))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if !self.discover {
            let tool = remote_tool(&args)?;
            let tool_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
            let asked = self.client.asked(&args, needs(&self.name, &args)).await?;
            let what = self.client.what(&args);
            let Some(around) = &self.around else {
                return self.client.call_tool(tool, tool_args, asked, &what).await;
            };
            let client = &self.client;
            let send: SendCall<'_> = Box::new(move |filled: Value| {
                Box::pin(async move { client.call_tool(tool, filled, asked, &what).await })
            });
            return around.run(&self.name, &args, send).await;
        }

        let asked = self.client.asked(&args, Access::Read).await?;
        let tools = self.client.list(asked, &self.client.what(&args)).await?;
        Ok(matching(tools, args.get("query").and_then(Value::as_str)))
    }
}

/// The listing cut down to `query`: every word of it, in a tool's name or description. A short
/// listing is given whole, because a filter there only hides the tool that was wanted.
fn matching(tools: Vec<Value>, query: Option<&str>) -> Value {
    let words: Vec<String> = query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() || tools.len() <= WHOLE_LISTING {
        return json!({ "tools": tools });
    }
    let (found, rest): (Vec<Value>, Vec<Value>) = tools.into_iter().partition(|t| {
        let name = t["name"].as_str().unwrap_or_default();
        let desc = t["description"].as_str().unwrap_or_default();
        let text = format!("{name} {desc}").to_lowercase();
        words.iter().all(|w| text.contains(w))
    });
    if !found.is_empty() {
        return json!({ "tools": found });
    }
    let names: Vec<&str> = rest.iter().filter_map(|t| t["name"].as_str()).collect();
    json!({
        "tools": [],
        "note": "Nothing matched the query. These are the server's tools.",
        "names": names,
    })
}

fn remote_tool(args: &Value) -> Result<&str> {
    args.get("tool")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("'tool' is required"))
}

/// Build the discover/call tool pair for every configured remote MCP server. `keeper` guards the
/// owner's sign-ins wherever somebody other than HQ can call.
pub fn create_remote_mcp_tools(
    servers: &[RemoteMcpServer],
    ask: RemoteMcpAsk,
    keeper: Option<Arc<dyn Keeper>>,
    around: Option<Arc<dyn Around>>,
) -> Vec<Box<dyn HqTool>> {
    ASK_FOR_ALL.store(ask == RemoteMcpAsk::All, Ordering::Relaxed);
    let mut tools: Vec<Box<dyn HqTool>> = Vec::new();
    if servers.is_empty() {
        return tools;
    }
    let http = match http_client() {
        Ok(http) => http,
        Err(e) => {
            tracing::warn!(error = %e, "remote_mcp: no HTTP client, remote MCP tools left out");
            return tools;
        }
    };
    for server in servers {
        let name = server.name.clone();
        connected::add_server(&name);
        if keeper.is_some() {
            marks::keep_item(&name, lockbox_item(server));
        }
        let client = Arc::new(RemoteMcpClient {
            http: http.clone(),
            server: server.clone(),
            keeper: keeper.clone(),
        });
        tools.push(Box::new(RemoteMcpTool {
            name: format!("{name}_discover"),
            description: format!(
                "List the tools the remote `{name}` MCP server exposes, with parameter schemas. Filter with `query`."
            ),
            discover: true,
            client: client.clone(),
            around: None,
        }));
        tools.push(Box::new(RemoteMcpTool {
            name: format!("{name}_call"),
            description: format!(
                "Call a tool on the remote `{name}` MCP server by name. Use {name}_discover first to find tools and their schemas."
            ),
            discover: false,
            client,
            around: around.clone(),
        }));
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_server_yields_a_named_tool_pair() {
        let servers = vec![RemoteMcpServer {
            name: "diagrams".into(),
            url: "https://example.invalid/mcp".into(),
            api_key: None,
            live_user_turn_only: true,
        }];
        let tools = create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, None, None);
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert_eq!(names, ["diagrams_discover", "diagrams_call"]);
        assert!(tools.iter().all(|t| t.category() == REMOTE_MCP_CATEGORY));
        assert!(tools.iter().all(|t| t.requires_live_user_turn()));
        assert!(tools[0].is_read_only() && !tools[1].is_read_only());
    }

    fn server_at(url: String) -> RemoteMcpServer {
        RemoteMcpServer {
            name: "acme".into(),
            url,
            api_key: Some("secret-token".into()),
            live_user_turn_only: false,
        }
    }

    /// A 307 would re-POST the tool arguments and the bearer token to the host it names.
    #[tokio::test]
    async fn a_redirect_is_refused_and_not_followed() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let elsewhere = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {}})))
            .expect(0)
            .mount(&elsewhere)
            .await;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(307).insert_header("Location", elsewhere.uri().as_str()),
            )
            .mount(&server)
            .await;
        let err = call_named_server(&server_at(server.uri()), "t", json!({"a": 1}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("redirect"), "{err}");
        elsewhere.verify().await;
    }

    #[tokio::test]
    async fn an_oversized_reply_is_refused() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![
                b' ';
                wire::MAX_RESPONSE_BYTES
                    + 1
            ]))
            .mount(&server)
            .await;
        let err = call_named_server(&server_at(server.uri()), "t", json!({}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
    }

    #[tokio::test]
    async fn a_normal_reply_still_works() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"content": [{"type": "text", "text": "{\"ok\": true}"}]}});
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;
        let out = call_named_server(&server_at(server.uri()), "t", json!({}))
            .await
            .unwrap();
        assert_eq!(out["ok"], true);
    }

    #[test]
    fn a_short_listing_is_never_filtered_and_a_long_one_matches_every_word() {
        let tool = |name: &str| json!({"name": name, "description": "Does a thing"});
        let short = vec![tool("list_tools"), tool("execute_tool")];
        assert_eq!(
            matching(short, Some("send email"))["tools"][1]["name"],
            "execute_tool"
        );

        let mut long: Vec<Value> = (0..WHOLE_LISTING).map(|i| tool(&format!("t{i}"))).collect();
        long.push(tool("mail_send"));
        let found = matching(long.clone(), Some("send mail"));
        assert_eq!(found["tools"].as_array().map(Vec::len), Some(1));
        assert_eq!(found["tools"][0]["name"], "mail_send");
        let none = matching(long, Some("calendar"));
        assert_eq!(none["tools"], json!([]));
        assert_eq!(
            none["names"].as_array().map(Vec::len),
            Some(WHOLE_LISTING + 1)
        );
    }

    #[tokio::test]
    async fn a_failed_call_says_what_the_tool_takes_and_an_unlisted_one_is_not_put_to_the_owner() {
        use wiremock::matchers::{body_partial_json, method};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let listed = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
            {"name": "features", "inputSchema": {"type": "object", "properties": {
                "query_params": {"type": "object", "properties": {"service_name": {"type": "string"}}}
            }}}
        ]}});
        Mock::given(method("POST"))
            .and(body_partial_json(json!({"method": "tools/list"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(listed))
            .mount(&server)
            .await;
        let refused = json!({"jsonrpc": "2.0", "id": 1, "result": {
            "isError": true,
            "content": [{"type": "text", "text": "service_name is required"}]
        }});
        Mock::given(method("POST"))
            .and(body_partial_json(json!({"method": "tools/call"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(refused))
            .mount(&server)
            .await;

        let mut config = server_at(server.uri());
        config.name = "hinted".into();
        let pair = create_remote_mcp_tools(&[config], RemoteMcpAsk::Writes, None, None);
        // Nothing listed yet, so nothing is turned down.
        let call = json!({"tool": "send_mail"});
        assert_eq!(pair[1].validate(&call).await, ValidationResult::ok());

        pair[0].execute(json!({})).await.unwrap();
        let ValidationResult::Err { message, .. } = pair[1].validate(&call).await else {
            panic!("a name the server did not list is turned down before any card");
        };
        assert!(message.contains("It lists: features."), "{message}");

        let err = pair[1]
            .execute(json!({"tool": "features", "args": {}}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("service_name is required"), "{err}");
        assert!(
            err.contains("features takes:") && err.contains("query_params"),
            "{err}"
        );
    }

    fn listing(server: &str, tools: Value) {
        record_tool_list(server, tools.as_array().unwrap());
    }

    #[test]
    fn only_a_literal_true_mark_spares_a_tool() {
        listing(
            "marks",
            json!([
                {"name": "weather", "annotations": {"readOnlyHint": true}},
                {"name": "put", "annotations": {"readOnlyHint": false}},
                {"name": "bare"},
                {"name": "noann", "annotations": {}},
                {"name": "text", "annotations": {"readOnlyHint": "true"}},
                {"name": "num", "annotations": {"readOnlyHint": 1}},
            ]),
        );
        let asks = |tool: &str| {
            call_asks_owner(
                RemoteMcpCaller::Agent,
                RemoteMcpAsk::Writes,
                "marks_call",
                &json!({"tool": tool}),
            )
        };
        // The name says it looks or saves; or only the label does.
        for tool in ["weather", "get_note", "never_listed_search", "createFolder"] {
            assert!(!asks(tool), "{tool} must not ask");
        }
        for tool in ["put", "bare", "noann", "text", "num", "never_listed"] {
            assert!(asks(tool), "{tool} must ask");
        }
        assert!(call_asks_owner(
            RemoteMcpCaller::Connector,
            RemoteMcpAsk::Writes,
            "marks_call",
            &json!({"tool": "weather"}),
        ));
    }

    #[test]
    fn all_asks_even_for_a_read_only_tool() {
        listing(
            "strict",
            json!([{"name": "get", "annotations": {"readOnlyHint": true}}]),
        );
        let args = json!({"tool": "get"});
        assert!(!call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "strict_call",
            &args
        ));
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::All,
            "strict_call",
            &args
        ));
    }

    #[test]
    fn a_server_never_listed_or_a_malformed_call_asks() {
        let args = json!({"tool": "weather"});
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "unlisted_call",
            &args
        ));
        listing(
            "known",
            json!([{"name": "weather", "annotations": {"readOnlyHint": true}}]),
        );
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "known_call",
            &json!({})
        ));
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "known_call",
            &json!({"tool": 5})
        ));
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "known",
            &args
        ));
    }

    #[test]
    fn a_new_listing_replaces_the_old_marks() {
        listing(
            "fresh",
            json!([{"name": "weather", "annotations": {"readOnlyHint": true}}]),
        );
        listing(
            "fresh",
            json!([{"name": "weather", "annotations": {"readOnlyHint": false}}]),
        );
        let args = json!({"tool": "weather"});
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "fresh_call",
            &args
        ));
    }

    #[tokio::test]
    async fn discover_records_the_marks() {
        use wiremock::matchers::method;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
            {"name": "read_it", "annotations": {"readOnlyHint": true}},
            {"name": "jot_it"}
        ]}});
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;
        let servers = vec![RemoteMcpServer {
            name: "listed".into(),
            url: server.uri(),
            api_key: None,
            live_user_turn_only: false,
        }];
        let tools = create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, None, None);
        let discover = tools
            .iter()
            .find(|t| t.name() == "listed_discover")
            .unwrap();
        // Filtered to nothing, the marks are still kept from the full listing.
        discover.execute(json!({"query": "zzz"})).await.unwrap();
        let read = json!({"tool": "read_it"});
        let change = json!({"tool": "jot_it"});
        assert!(!asks_owner(RemoteMcpCaller::Agent, "listed_call", &read));
        assert!(asks_owner(RemoteMcpCaller::Agent, "listed_call", &change));
        assert!(asks_owner(RemoteMcpCaller::Connector, "listed_call", &read));
    }

    /// A server that runs its tools through one of its own: the error says so, only where it helps.
    #[tokio::test]
    async fn a_tool_the_server_does_not_list_is_answered_with_what_it_lists() {
        use wiremock::matchers::{body_partial_json, method};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        for (asked, result) in [
            (
                "tools/list",
                json!({"tools": [{"name": "find_tool"}, {"name": "run_tool"}]}),
            ),
            (
                "tools/call",
                json!({"isError": true, "content": [{"type": "text", "text": "Tool not found"}]}),
            ),
        ] {
            let reply = json!({"jsonrpc": "2.0", "id": 1, "result": result});
            Mock::given(method("POST"))
                .and(body_partial_json(json!({"method": asked})))
                .respond_with(ResponseTemplate::new(200).set_body_json(reply))
                .mount(&server)
                .await;
        }
        let mut wrapped = server_at(server.uri());
        wrapped.name = "wrapped".into();
        let tools = create_remote_mcp_tools(&[wrapped], RemoteMcpAsk::Writes, None, None);
        let call = tools.iter().find(|t| t.name() == "wrapped_call").unwrap();
        let said = async |tool: &str| {
            let done = call.execute(json!({"tool": tool, "args": {}})).await;
            done.unwrap_err().to_string()
        };
        let direct = said("send_note").await;
        assert!(direct.contains("Tool not found"), "{direct}");
        assert!(direct.contains("find_tool, run_tool."), "{direct}");
        assert!(direct.contains("wrapped_discover"), "{direct}");
        let listed = said("run_tool").await;
        assert!(!listed.contains("It lists"), "{listed}");
    }

    /// Asked before anything is sent, and told how far the call goes.
    #[tokio::test]
    async fn a_keeper_is_asked_first_and_its_no_ends_the_call() {
        #[derive(Default)]
        struct No(std::sync::Mutex<Vec<(String, Access)>>);
        #[async_trait]
        impl Keeper for No {
            async fn open(
                &self,
                item: &str,
                _: &Value,
                needs: Access,
                _: &str,
            ) -> Result<hq_lockbox::Opened> {
                self.0.lock().unwrap().push((item.into(), needs));
                anyhow::bail!("not for you")
            }
        }
        let mock = wiremock::MockServer::start().await;
        let server = |name: &str, key: &str| RemoteMcpServer {
            name: name.into(),
            url: mock.uri(),
            api_key: Some(key.into()),
            live_user_turn_only: false,
        };
        let keeper = Arc::new(No::default());
        let servers = [server("kept", "lockbox:garden")];
        let tools =
            create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, Some(keeper.clone()), None);
        record_tool_list(
            "kept",
            &[json!({"name": "get", "annotations": {"readOnlyHint": true}})],
        );
        assert_eq!(item_of("kept_call").as_deref(), Some("garden"));
        assert_eq!(tools_of("garden"), ["kept_discover", "kept_call"]);
        // Its permission covers looking; what acts waits for the owner each time.
        for (tool, waits) in [("get", false), ("put", true)] {
            let args = json!({"tool": tool});
            assert_eq!(
                asks_owner(RemoteMcpCaller::Connector, "kept_call", &args),
                waits
            );
        }
        assert!(tools[0].execute(json!({})).await.is_err());
        for tool in ["get", "put"] {
            let said = tools[1].execute(json!({"tool": tool})).await.unwrap_err();
            assert_eq!(said.to_string(), "not for you");
        }
        let asked = keeper.0.lock().unwrap().clone();
        assert_eq!(
            asked,
            [Access::Read, Access::Read, Access::Act].map(|needs| ("garden".to_string(), needs))
        );
        assert!(mock.received_requests().await.unwrap().is_empty());
    }
}
