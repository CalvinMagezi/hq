//! Remote MCP bridge: exposes any Streamable HTTP MCP server configured under
//! `remote_mcp:` as two gateway tools, `<name>_discover` (tools/list with an
//! optional substring filter) and `<name>_call` (tools/call).
//!
//! `wire` speaks to the server, `sign_in` gets and renews the sign-in of one that wants it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::{RemoteMcpAsk, RemoteMcpServer};
use hq_core::types::ValidationResult;
use serde_json::{Value, json};

use crate::registry::HqTool;

mod params;
pub mod sign_in;
mod wire;

/// A value as an MCP header carries it, for another transport that writes them.
pub fn header_text(value: &str) -> String {
    wire::encoded(value)
}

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

/// Who stands between a caller from outside HQ and the owner's sign-ins (`hq_tools::lockbox::door`).
#[async_trait]
pub trait Keeper: Send + Sync {
    /// Opens `item` for whoever made the call with `args`, or says why not. `looks`: the call
    /// changes nothing.
    async fn open(
        &self,
        item: &str,
        args: &Value,
        looks: bool,
        what: &str,
    ) -> Result<hq_lockbox::Opened>;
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
        Some(
            self.server
                .api_key
                .as_ref()?
                .strip_prefix(LOCKBOX_REF)?
                .trim(),
        )
    }

    fn what(&self) -> String {
        let host = reqwest::Url::parse(&self.server.url)
            .ok()
            .and_then(|u| u.host_str().map(String::from));
        format!("MCP {}", host.as_deref().unwrap_or("?"))
    }

    /// What the keeper opened for a caller from outside; none when HQ itself calls, or no item is used.
    async fn asked(&self, args: &Value, looks: bool) -> Result<Option<hq_lockbox::Opened>> {
        match (&self.keeper, self.item()) {
            (Some(keeper), Some(item)) => {
                let opened = keeper.open(item, args, looks, &self.what()).await?;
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
            (None, None) => lockbox.open(
                item,
                &hq_lockbox::Who::Hq,
                hq_lockbox::Access::Change,
                &self.what(),
            )?,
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

    async fn run(&self, work: Work<'_>, asked: Option<hq_lockbox::Opened>) -> Result<Value> {
        let mut pass = self.pass(None, asked).await?;
        let mut done = self.once(&pass, &work).await;
        // A sign-in can end before its time. The server looked at nothing, so asking again is safe.
        if matches!(done, Err(Fault::SignIn { .. }))
            && pass.opened.as_ref().is_some_and(sign_in::is_tool_sign_in)
        {
            pass = self.pass(Some(&pass), None).await?;
            done = self.once(&pass, &work).await;
        }
        let name = &self.server.name;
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
            e => anyhow::anyhow!("{name} MCP server: {e}"),
        })
    }

    async fn list(&self, asked: Option<hq_lockbox::Opened>) -> Result<Vec<Value>> {
        let tools = self.run(Work::List, asked).await?;
        let tools = tools.as_array().cloned().unwrap_or_default();
        record_tool_list(&self.server.name, &tools);
        Ok(tools)
    }

    /// Text blocks are joined and parsed as JSON when possible; an image
    /// block is surfaced separately instead of inlined as base64 text.
    async fn call_tool(
        &self,
        tool: &str,
        args: Value,
        asked: Option<hq_lockbox::Opened>,
    ) -> Result<Value> {
        let result = self.run(Work::Call(tool, &args), asked).await?;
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
        let image = content.iter().find(|b| b["type"] == "image").cloned();

        let mut out = match result.get("structuredContent") {
            Some(v) if text.is_empty() && !v.is_null() => v.clone(),
            _ => serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({ "text": text })),
        };
        if let (Some(img), Some(obj)) = (image, out.as_object_mut()) {
            obj.insert("image".to_string(), img);
        }
        if result["isError"].as_bool().unwrap_or(false) {
            anyhow::bail!("{} tool {tool} returned an error: {out}", self.server.name);
        }
        Ok(out)
    }
}

/// Shared by every remote server's tools so one tool-policy entry covers them all.
pub const REMOTE_MCP_CATEGORY: &str = "remote_mcp";

/// The suffix of the tool that calls a server's tools; the rest of its name is the server.
const CALL_TOOL_SUFFIX: &str = "_call";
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

/// Tools each server marked `annotations.readOnlyHint: true` in its last `tools/list`, by server
/// name. Only a literal `true` is stored, so a tool with no mark, a `false` or a non-boolean is
/// never in the set and is treated as a write.
static READ_ONLY_TOOLS: LazyLock<RwLock<HashMap<String, HashSet<String>>>> =
    LazyLock::new(Default::default);

/// Whether every remote tool asks (`remote_mcp_ask: all`). Set where the tools are built, so the
/// agent and the connector gateway read the same answer.
static ASK_FOR_ALL: AtomicBool = AtomicBool::new(false);

/// Keep which of `server`'s `tools` are marked read-only, replacing what an earlier listing said.
pub fn record_tool_list(server: &str, tools: &[Value]) {
    let read_only: HashSet<String> = tools
        .iter()
        .filter(|t| t["annotations"]["readOnlyHint"] == Value::Bool(true))
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    match READ_ONLY_TOOLS.write() {
        Ok(mut all) => {
            all.insert(server.to_string(), read_only);
        }
        Err(e) => tracing::warn!(error = %e, "remote_mcp: read-only marks not stored"),
    }
}

/// Whether a call to `gateway_tool` (`<server>_call` or `<server>_discover`) with `args` waits
/// for the owner under `caller` and `mode`. Connector callers always ask; in the owner's own
/// session a tool is spared only when its server marked it `readOnlyHint: true` in a listing we
/// have seen.
pub fn call_asks_owner(
    caller: RemoteMcpCaller,
    mode: RemoteMcpAsk,
    gateway_tool: &str,
    args: &Value,
) -> bool {
    if caller == RemoteMcpCaller::Connector {
        return true;
    }
    if mode == RemoteMcpAsk::All {
        return true;
    }
    // Listing changes nothing, and it is what refreshes the read-only marks.
    if gateway_tool.ends_with(DISCOVER_TOOL_SUFFIX) {
        return false;
    }
    let Some(server) = gateway_tool.strip_suffix(CALL_TOOL_SUFFIX) else {
        return true;
    };
    let Some(tool) = args.get("tool").and_then(Value::as_str) else {
        return true;
    };
    let Ok(all) = READ_ONLY_TOOLS.read() else {
        return true;
    };
    !all.get(server).is_some_and(|set| set.contains(tool))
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

const BEHAVIORAL_PROMPT: &str = "Authentication for this remote MCP server is already configured; call its discover/call tools directly instead of looking for credentials. If a call fails, the error text says why. Actions on a remote server can have real effects: confirm mutating calls with the user unless they already asked for that exact action.";

/// Call a tool on a named remote MCP server directly.
pub async fn call_named_server(server: &RemoteMcpServer, tool: &str, args: Value) -> Result<Value> {
    let client = RemoteMcpClient {
        http: http_client()?,
        server: server.clone(),
        keeper: None,
    };
    client.call_tool(tool, args, None).await
}

struct RemoteMcpTool {
    name: String,
    description: String,
    discover: bool,
    client: Arc<RemoteMcpClient>,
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

    async fn validate(&self, args: &Value) -> ValidationResult {
        if self.discover {
            return ValidationResult::ok();
        }
        ValidationResult::of(remote_tool(args))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if !self.discover {
            let tool = remote_tool(&args)?;
            let tool_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
            let looks = !call_asks_owner(
                RemoteMcpCaller::Agent,
                RemoteMcpAsk::Writes,
                &self.name,
                &args,
            );
            let asked = self.client.asked(&args, looks).await?;
            return self.client.call_tool(tool, tool_args, asked).await;
        }

        let asked = self.client.asked(&args, true).await?;
        let tools = self.client.list(asked).await?;
        let Some(q) = args
            .get("query")
            .and_then(|v| v.as_str())
            .map(str::to_lowercase)
        else {
            return Ok(json!({ "tools": tools }));
        };
        let filtered: Vec<Value> = tools
            .into_iter()
            .filter(|t| {
                let name = t["name"].as_str().unwrap_or_default().to_lowercase();
                let desc = t["description"].as_str().unwrap_or_default().to_lowercase();
                name.contains(&q) || desc.contains(&q)
            })
            .collect();
        Ok(json!({ "tools": filtered }))
    }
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
        }));
        tools.push(Box::new(RemoteMcpTool {
            name: format!("{name}_call"),
            description: format!(
                "Call a tool on the remote `{name}` MCP server by name. Use {name}_discover first to find tools and their schemas."
            ),
            discover: false,
            client,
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
        let tools = create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, None);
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

    fn listing(server: &str, tools: Value) {
        record_tool_list(server, tools.as_array().unwrap());
    }

    #[test]
    fn only_a_literal_true_mark_spares_a_tool() {
        listing(
            "marks",
            json!([
                {"name": "get", "annotations": {"readOnlyHint": true}},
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
        assert!(!asks("get"));
        for tool in ["put", "bare", "noann", "text", "num", "never_listed"] {
            assert!(asks(tool), "{tool} must ask");
        }
        assert!(call_asks_owner(
            RemoteMcpCaller::Connector,
            RemoteMcpAsk::Writes,
            "marks_call",
            &json!({"tool": "get"}),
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
        let args = json!({"tool": "get"});
        assert!(call_asks_owner(
            RemoteMcpCaller::Agent,
            RemoteMcpAsk::Writes,
            "unlisted_call",
            &args
        ));
        listing(
            "known",
            json!([{"name": "get", "annotations": {"readOnlyHint": true}}]),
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
            json!([{"name": "get", "annotations": {"readOnlyHint": true}}]),
        );
        listing(
            "fresh",
            json!([{"name": "get", "annotations": {"readOnlyHint": false}}]),
        );
        let args = json!({"tool": "get"});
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
            {"name": "change_it"}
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
        let tools = create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, None);
        let discover = tools
            .iter()
            .find(|t| t.name() == "listed_discover")
            .unwrap();
        // Filtered to nothing, the marks are still kept from the full listing.
        discover.execute(json!({"query": "zzz"})).await.unwrap();
        let read = json!({"tool": "read_it"});
        let change = json!({"tool": "change_it"});
        assert!(!asks_owner(RemoteMcpCaller::Agent, "listed_call", &read));
        assert!(asks_owner(RemoteMcpCaller::Agent, "listed_call", &change));
        assert!(asks_owner(RemoteMcpCaller::Connector, "listed_call", &read));
    }

    /// Asked before anything is sent, and told whether the call only looks.
    #[tokio::test]
    async fn a_keeper_is_asked_first_and_its_no_ends_the_call() {
        #[derive(Default)]
        struct No(std::sync::Mutex<Vec<(String, bool)>>);
        #[async_trait]
        impl Keeper for No {
            async fn open(
                &self,
                item: &str,
                _: &Value,
                looks: bool,
                _: &str,
            ) -> Result<hq_lockbox::Opened> {
                self.0.lock().unwrap().push((item.into(), looks));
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
        let tools = create_remote_mcp_tools(&servers, RemoteMcpAsk::Writes, Some(keeper.clone()));
        record_tool_list(
            "kept",
            &[json!({"name": "get", "annotations": {"readOnlyHint": true}})],
        );
        assert!(tools[0].execute(json!({})).await.is_err());
        for tool in ["get", "put"] {
            let said = tools[1].execute(json!({"tool": tool})).await.unwrap_err();
            assert_eq!(said.to_string(), "not for you");
        }
        let asked = keeper.0.lock().unwrap().clone();
        assert_eq!(
            asked,
            [true, true, false].map(|looks| ("garden".to_string(), looks))
        );
        assert!(mock.received_requests().await.unwrap().is_empty());
    }
}
