//! MCP over HTTP (JSON-RPC 2.0 Streamable HTTP transport).

use crate::WsState;
use crate::mcp_modern::{self, Era, OLDER_VERSIONS, Reply};
use axum::Json;
use axum::extract::State;
use hq_mcp::reach::Reach;
use serde_json::{Value, json};
use std::sync::Arc;

/// Env var holding the handoff-scoped key.
const HANDOFF_KEY_ENV: &str = "AGENTHQ_HANDOFF_API_KEY";
/// Env var holding the tasks-scoped key.
const TASKS_KEY_ENV: &str = "AGENTHQ_TASKS_API_KEY";
/// Env var holding the notes-scoped key: the read profile plus note writes and task work.
const NOTES_KEY_ENV: &str = "AGENTHQ_NOTES_API_KEY";
const PRESENCE_KEY_ENV: &str = "AGENTHQ_PRESENCE_API_KEY";
pub(crate) fn rpc_ok(id: Value, result: Value) -> Json<Value> {
    Json(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub(crate) fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Json<Value> {
    Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}}))
}

/// MCP over HTTP handler.
/// Handles initialize, server/discover, tools/list, tools/call and tasks/*, in the 2026-07-28
/// protocol and the older ones (`crate::mcp_modern`).
/// Auth: set AGENTHQ_API_KEY (full access) and/or AGENTHQ_SPARK_API_KEY
/// (read-only allowlist) and/or AGENTHQ_TASKS_API_KEY (reads plus task writes,
/// no session tools) and/or AGENTHQ_HANDOFF_API_KEY (reads plus task writes
/// and session spawn/send) and/or AGENTHQ_PRESENCE_API_KEY (`hq_presence` only) env vars; clients send x-api-key or
/// Authorization: Bearer <key>. With no key set every call is refused, except
/// under the loopback-only dev switch. See `crate::auth::resolve_identity`.
pub(crate) async fn mcp_handler(
    headers: axum::http::HeaderMap,
    State(state): State<Arc<WsState>>,
    door: Option<axum::Extension<crate::devices_door::ThroughPairedDoor>>,
    Json(body): Json<Value>,
) -> axum::response::Response {
    let keys = McpKeys::from_env();
    let switch_on = std::env::var(crate::auth::MCP_DEV_NO_AUTH_ENV).is_ok_and(|v| v == "1");
    let dev_open = crate::auth::mcp_dev_open(&headers, switch_on, state.web_bind_is_loopback);
    let caller = Door {
        dev_open,
        paired_devices: door.is_some(),
    };
    respond(&state, &headers, body, &keys, caller).await
}

/// How a request reached `/mcp`, as only this process can tell.
#[derive(Clone, Copy, Default)]
struct Door {
    /// The loopback-only development switch applies.
    dev_open: bool,
    /// It came through the paired-devices door (`bridge.web_listen`), the only place a paired
    /// device's own key is worth anything.
    paired_devices: bool,
}

async fn respond(
    state: &Arc<WsState>,
    headers: &axum::http::HeaderMap,
    body: Value,
    keys: &McpKeys,
    door: Door,
) -> axum::response::Response {
    let is_notification = body.get("id").is_none();
    match handle_mcp(state, headers, body, keys, door).await {
        Ok(reply) => answer(is_notification, reply),
        Err(refusal) => unauthorized(state, headers, refusal),
    }
}

/// A refused call is a `401` carrying the reason. With the connector on, its challenge points
/// claude.ai at the OAuth metadata, which it reads only from a `401`.
fn unauthorized(
    state: &WsState,
    headers: &axum::http::HeaderMap,
    refusal: Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let presented = !crate::auth::presented_secret(headers).is_empty();
    let challenge = crate::oauth::www_authenticate(state.connector.as_ref(), presented);
    (
        axum::http::StatusCode::UNAUTHORIZED,
        [(axum::http::header::WWW_AUTHENTICATE, challenge)],
        refusal,
    )
        .into_response()
}

/// A notification has no response in JSON-RPC, and clients such as Codex fail the connection on a body
/// for one. A refusal is still returned so an unauthorized client learns why.
fn answer(is_notification: bool, reply: Reply) -> axum::response::Response {
    use axum::response::IntoResponse;
    if is_notification && reply.body.0.get("error").is_none() {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }
    (reply.status, reply.body).into_response()
}

/// The configured keys, one per scope.
#[derive(Default, Clone)]
pub(crate) struct McpKeys {
    full: Option<String>,
    spark: Option<String>,
    handoff: Option<String>,
    tasks: Option<String>,
    notes: Option<String>,
    presence: Option<String>,
}

impl McpKeys {
    pub(crate) fn from_env() -> Self {
        Self {
            full: std::env::var("AGENTHQ_API_KEY").ok(),
            spark: std::env::var("AGENTHQ_SPARK_API_KEY").ok(),
            handoff: std::env::var(HANDOFF_KEY_ENV)
                .ok()
                .filter(|k| !k.trim().is_empty()),
            tasks: std::env::var(TASKS_KEY_ENV)
                .ok()
                .filter(|k| !k.trim().is_empty()),
            notes: std::env::var(NOTES_KEY_ENV)
                .ok()
                .filter(|k| !k.trim().is_empty()),
            presence: std::env::var(PRESENCE_KEY_ENV)
                .ok()
                .filter(|k| !k.trim().is_empty()),
        }
    }

    /// Checked ahead of the other keys, so a value set for two scopes never widens to them.
    fn is_presence(&self, secret: &str) -> bool {
        self.presence
            .as_deref()
            .is_some_and(|k| crate::auth::tokens_match(secret, k))
    }

    #[cfg(test)]
    pub(crate) fn with_spark(key: &str) -> Self {
        Self {
            spark: Some(key.to_string()),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn with_full(key: &str) -> Self {
        Self {
            full: Some(key.to_string()),
            ..Self::default()
        }
    }

    /// Whether the request carries one of these keys. Session tokens, connector grants and the
    /// development switch count for nothing here.
    pub(crate) fn presented(&self, headers: &axum::http::HeaderMap) -> bool {
        if self.is_presence(crate::auth::presented_secret(headers)) {
            return true;
        }
        crate::auth::resolve_identity_with_notes(
            headers,
            self.full.as_deref(),
            self.spark.as_deref(),
            self.handoff.as_deref(),
            self.tasks.as_deref(),
            self.notes.as_deref(),
            false,
        )
        .is_some()
    }

    fn none_configured(&self) -> bool {
        self.full.is_none()
            && self.spark.is_none()
            && self.handoff.is_none()
            && self.tasks.is_none()
            && self.notes.is_none()
            && self.presence.is_none()
    }
}

async fn handle_mcp(
    state: &Arc<WsState>,
    headers: &axum::http::HeaderMap,
    body: Value,
    keys: &McpKeys,
    door: Door,
) -> Result<Reply, Json<Value>> {
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let secret = crate::auth::presented_secret(headers);
    // A paired device's own key (minted at pairing) counts whether or not any key is configured in
    // the environment, but only through the paired-devices door: on the main listener (`tailscale
    // serve`, Caddy, the public connector) it is nothing. It is limited until the owner gives that
    // computer full access, read on every request so taking it back works at once.
    let presence = keys.is_presence(secret);
    let mut device_peer: Option<String> = None;
    let identity = if presence {
        Some(crate::auth::ApiIdentity::Presence)
    } else {
        crate::auth::resolve_identity_with_notes(
            headers,
            keys.full.as_deref(),
            keys.spark.as_deref(),
            keys.handoff.as_deref(),
            keys.tasks.as_deref(),
            keys.notes.as_deref(),
            door.dev_open && keys.presence.is_none(),
        )
        .or_else(|| {
            device_peer = door
                .paired_devices
                .then(|| device_peer_for_secret(state, secret))
                .flatten();
            device_peer.as_deref().map(|peer| {
                if hq_db::bridge_setup::full_access(&state.db, peer).unwrap_or(false) {
                    crate::auth::ApiIdentity::Full
                } else {
                    crate::auth::ApiIdentity::LimitedDevice
                }
            })
        })
    };
    // A launched agent's own token, when none of the configured keys matched.
    let session = match identity {
        Some(_) => None,
        None => session_for_secret(state, secret),
    };
    // Then an agent's own key (`hq principal add`).
    let principal = match (identity, &session) {
        (None, None) => principal_for_secret(state, secret),
        _ => hq_db::principals::Standing::Unknown,
    };
    match &principal {
        hq_db::principals::Standing::Paused(p) => {
            return Err(rpc_err(
                id,
                -32001,
                format!(
                    "Unauthorized: {} is paused in HQ. Resume it with `hq principal resume {}`.",
                    p.id, p.id
                ),
            ));
        }
        hq_db::principals::Standing::Revoked(p) => {
            return Err(rpc_err(
                id,
                -32001,
                format!("Unauthorized: {} was revoked in HQ.", p.id),
            ));
        }
        _ => {}
    }
    let principal = match principal {
        hq_db::principals::Standing::Active(p) => Some(p),
        _ => None,
    };
    // Then a claude.ai connector's access token.
    let grant = match (identity, &session, &principal) {
        (None, None, None) => grant_for_secret(state, secret),
        _ => None,
    };
    if identity.is_none() && session.is_none() && grant.is_none() && principal.is_none() {
        // Whether a key is set at all is this machine's business, not a remote caller's.
        if keys.none_configured() && !crate::auth::forwarded(headers) {
            tracing::warn!("mcp_http: refused, no AGENTHQ_API_KEY configured");
            return Err(rpc_err(
                id,
                -32001,
                "Unauthorized: this server has no AGENTHQ_API_KEY configured",
            ));
        }
        return Err(rpc_err(id, -32001, "Unauthorized"));
    }
    // Without a key in the request, the only way in is the loopback development switch.
    let actor = actor_for(
        identity,
        identity.is_some() && secret.is_empty(),
        device_peer.as_deref(),
        session.as_deref(),
        grant.as_ref(),
        principal.as_ref(),
    );
    let allowed: Option<&[&str]> = match (identity, &grant) {
        (Some(crate::auth::ApiIdentity::Full), _) => None,
        (Some(crate::auth::ApiIdentity::Spark), _) => {
            Some(hq_mcp::gateway::spark_readonly_allowlist())
        }
        (Some(crate::auth::ApiIdentity::Tasks), _) => Some(hq_mcp::gateway::tasks_allowlist()),
        (Some(crate::auth::ApiIdentity::Notes), _) => Some(hq_mcp::gateway::notes_allowlist()),
        (Some(crate::auth::ApiIdentity::Handoff), _) => Some(hq_mcp::gateway::handoff_allowlist()),
        (Some(crate::auth::ApiIdentity::Presence), _) => {
            Some(hq_mcp::gateway::presence_allowlist())
        }
        (Some(crate::auth::ApiIdentity::LimitedDevice), _) => {
            Some(hq_mcp::gateway::limited_device_allowlist())
        }
        (None, Some(g)) => grant_allowlist(g.grant_scope),
        _ if principal.is_some() => {
            principal_allowlist(principal.as_ref().map_or("", |p| &p.profile))
        }
        (None, None) if session_is_desktop(state, session.as_deref()) => {
            Some(hq_mcp::gateway::desktop_session_allowlist())
        }
        (None, None) => Some(hq_mcp::gateway::session_allowlist()),
    };

    // What the owner's levels in the Lockbox add for an app, an agent or a helper they can name.
    let named = grant.is_some()
        || principal.is_some()
        || (session.is_some() && !session_is_desktop(state, session.as_deref()));
    let reach = if named && identity.is_none() {
        Reach::of(&state.db, &actor, allowed)
    } else {
        Reach::default()
    };
    let reach = match grant {
        Some(_) => reach.with_own_requests(),
        None => reach,
    };

    let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("");
    tracing::debug!(method = %method, "mcp_http: handling json-rpc method");
    // Read after the caller is known, so an unknown one still gets the 401 that starts a sign-in.
    let older_only = state
        .hq_config
        .as_ref()
        .is_some_and(|c| c.mcp_connector.older_protocol_only);
    let era = match mcp_modern::era(headers, &body, older_only) {
        Ok(era) => era,
        Err(refused) => return Ok(refused),
    };
    let current = matches!(era, Era::Current { .. });
    let tasks = matches!(era, Era::Current { tasks: true });

    // A limited computer is told why, and what the owner can do, not that a tool does not exist.
    if identity == Some(crate::auth::ApiIdentity::LimitedDevice) && beyond_limited(method, &body) {
        return Ok(rpc_err(id, -32001, LIMITED_DEVICE).into());
    }

    let reply = match method {
        "initialize" => rpc_ok(
            id,
            initialize_result(state.registry().as_deref(), allowed, &reach, &body),
        ),
        // Only an approval a connector call waits on becomes a task, so only a grant is offered
        // them.
        "server/discover" if current => rpc_ok(
            id,
            mcp_modern::discover_result(
                instructions(state.registry().as_deref(), allowed, &reach),
                grant.is_some(),
            ),
        ),
        "tasks/get" | "tasks/update" | "tasks/cancel" if current => {
            if !tasks {
                return Ok(mcp_modern::tasks_not_declared(&id));
            }
            crate::oauth::guard::task_request(state, id, method, &body, grant.as_ref(), &actor)
                .await
        }
        // The current protocol has no ping.
        "ping" if !current => rpc_ok(id, json!({})),
        // Every notification is acknowledged with an empty 202: clients such as Codex drop
        // the connection on a body, and newer protocol versions send `notifications/cancelled`.
        m if m.starts_with("notifications/") => rpc_ok(id, json!({})),
        "tools/list" => {
            let tools = state
                .registry()
                .and_then(|r| {
                    serde_json::to_value(hq_mcp::gateway::create_gateway_tools_for(
                        &r, allowed, &reach,
                    ))
                    .ok()
                })
                .unwrap_or(json!([]));
            rpc_ok(id, json!({"tools": tools}))
        }
        "resources/list" => {
            let shown = state
                .registry()
                .is_some_and(|r| hq_mcp::show::available(&r, allowed, &reach));
            rpc_ok(id, hq_mcp::show::resources(shown))
        }
        "resources/templates/list" => rpc_ok(id, json!({"resourceTemplates": []})),
        "resources/read" => {
            let uri = body["params"]["uri"].as_str().unwrap_or_default();
            match hq_mcp::show::read_resource(uri) {
                Some(page) => rpc_ok(id, page),
                None => rpc_err(id, -32002, "Resource not found"),
            }
        }
        "tools/call" => match &grant {
            Some(g) => {
                let from = crate::oauth::guard::Connector {
                    grant: g,
                    actor: &actor,
                    allowed,
                    reach: &reach,
                };
                crate::oauth::guard::connector_call(state, id, &body, from, tasks).await
            }
            None => {
                // A proven session is also marked as spawned, so it can never start more.
                let spawned = session.as_deref().or_else(|| spawned_by(headers));
                if let Some(p) = &principal {
                    let id = p.id.clone();
                    let _ = state
                        .db
                        .with_conn(move |c| hq_db::principals::touch(c, &id));
                }
                let caller = CallCaller {
                    spawned_by: spawned,
                    session: session.as_deref(),
                    connector: None,
                    principal: principal.as_ref().map(|p| p.id.as_str()),
                    actor: Some(&actor),
                    reach: Some(&reach),
                };
                match session.as_deref() {
                    Some(sid) => {
                        crate::oauth::guard::session_call(state, id, &body, allowed, caller, sid)
                            .await
                    }
                    None => match principal.as_ref() {
                        Some(p) => {
                            crate::oauth::guard::principal_call(
                                state, id, &body, allowed, caller, &p.id,
                            )
                            .await
                        }
                        None => call_tool(state, id, &body, allowed, caller).await,
                    },
                }
            }
        },
        hq_tools::google::lend::METHOD => {
            crate::lockbox_pass::answer(state, id, &body, &actor).await
        }
        // Load-bearing: a client of an older protocol, or one told we only speak those, probes
        // `server/discover` first and falls back to `initialize` only on this error.
        _ => rpc_err(id, -32601, "Method not found"),
    };
    Ok(if current {
        mcp_modern::finish(method, reply)
    } else {
        reply.into()
    })
}

/// Why a limited computer's call was refused. Older builds on the computer print it as it is.
const LIMITED_DEVICE: &str = "This computer has limited access to HQ. On your phone, open HQ, go to \
     Settings, then Computers and tools, find this computer and tap \"Give full access\".";

/// Whether a limited computer's request asks for more than it has: any tool but sending text, or
/// a pass from the Lockbox.
fn beyond_limited(method: &str, body: &Value) -> bool {
    if method == hq_tools::google::lend::METHOD {
        return true;
    }
    if method != "tools/call" {
        return false;
    }
    let name = body["params"]["name"].as_str().unwrap_or_default();
    if name == "hq_discover" {
        return false;
    }
    let tool = body["params"]["arguments"]["tool"].as_str();
    !(hq_mcp::gateway::runs_a_tool(name)
        && tool.is_some_and(|t| hq_mcp::gateway::limited_device_allowlist().contains(&t)))
}

/// Whether a presented secret is a live per-device key a paired machine got at setup
/// (`hq/setup/1`). Revoking the device revokes it. Any failure is "no".
pub(crate) fn device_key_for_secret(state: &WsState, secret: &str) -> bool {
    device_peer_for_secret(state, secret).is_some()
}

/// The paired peer a presented device key belongs to.
pub(crate) fn device_peer_for_secret(state: &WsState, secret: &str) -> Option<String> {
    if secret.is_empty() {
        return None;
    }
    hq_db::bridge_setup::device_key_peer(&state.db, secret)
        .ok()
        .flatten()
}

/// The caller as one actor id (`hq_db::actors`), from what this request proved. Every branch of
/// `handle_mcp` that lets a call in names exactly one.
fn actor_for(
    identity: Option<crate::auth::ApiIdentity>,
    unkeyed: bool,
    device_peer: Option<&str>,
    session: Option<&str>,
    grant: Option<&hq_db::mcp_connector::GrantAccess>,
    principal: Option<&hq_db::principals::Principal>,
) -> String {
    use crate::auth::ApiIdentity as I;
    if let Some(g) = grant {
        return hq_db::actors::grant(&g.grant_id);
    }
    if let Some(p) = principal {
        return hq_db::actors::agent_key(&p.id);
    }
    if let Some(s) = session {
        return hq_db::actors::helper(s);
    }
    if let Some(peer) = device_peer {
        return hq_db::actors::owner_device(peer);
    }
    hq_db::actors::env(match identity {
        _ if unkeyed => "dev-open",
        Some(I::Full) => "full",
        Some(I::Spark) => "spark",
        Some(I::Tasks) => "tasks",
        Some(I::Notes) => "notes",
        Some(I::Handoff) => "handoff",
        Some(I::Presence) => "presence",
        Some(I::LimitedDevice) => "limited-device",
        None => "unknown",
    })
}

/// The running session a presented secret belongs to, if it is a session token.
pub(crate) fn session_for_secret(state: &WsState, secret: &str) -> Option<String> {
    if secret.is_empty() {
        return None;
    }
    state
        .db
        .with_conn(|c| hq_db::session_tokens::session_for_token(c, secret))
        .ok()
        .flatten()
}

/// Whether the proven session is an agent the owner runs by hand in a desktop pane, which gets
/// a read-only subset of what a launched helper may call. A lookup that fails counts as desktop:
/// the narrower list is the safe one.
fn session_is_desktop(state: &WsState, session: Option<&str>) -> bool {
    let Some(id) = session else { return false };
    let id = id.to_string();
    match state
        .db
        .with_conn(|c| hq_db::harness_sessions_registry::get(c, &id))
    {
        Ok(Some(row)) => row.origin == hq_db::harness_sessions_registry::ORIGIN_DESKTOP,
        Ok(None) => false,
        Err(_) => true,
    }
}

/// What a presented secret means as an agent's own key. A failed lookup counts as no.
fn principal_for_secret(state: &WsState, secret: &str) -> hq_db::principals::Standing {
    if !secret.starts_with(hq_db::principals::KEY_PREFIX) {
        return hq_db::principals::Standing::Unknown;
    }
    let secret = secret.to_string();
    state
        .db
        .with_conn(move |c| hq_db::principals::standing(c, &secret))
        .unwrap_or(hq_db::principals::Standing::Unknown)
}

/// A principal's profile as a gateway allowlist. An unknown profile gets the narrowest list.
fn principal_allowlist(profile: &str) -> Option<&'static [&'static str]> {
    match profile {
        "notes" => Some(hq_mcp::gateway::notes_allowlist()),
        "agent" => Some(hq_mcp::gateway::agent_allowlist()),
        _ => Some(hq_mcp::gateway::spark_readonly_allowlist()),
    }
}

/// The live connector grant an access token belongs to. A disabled connector honours none,
/// so turning it off in config cuts every client at once.
fn grant_for_secret(state: &WsState, secret: &str) -> Option<hq_db::mcp_connector::GrantAccess> {
    if state.connector.is_none() || secret.is_empty() {
        return None;
    }
    let now = crate::oauth::now();
    state
        .db
        .with_conn(|c| hq_db::mcp_connector::grant_for_access_token(c, secret, now))
        .ok()
        .flatten()
}

/// A grant's scope as a gateway allowlist; `None` is the full registry.
pub(crate) fn grant_allowlist(
    scope: hq_db::mcp_connector::GrantScope,
) -> Option<&'static [&'static str]> {
    use hq_db::mcp_connector::GrantScope;
    match scope {
        GrantScope::Full => None,
        GrantScope::ReadOnly => Some(hq_mcp::gateway::spark_readonly_allowlist()),
        GrantScope::Tasks => Some(hq_mcp::gateway::tasks_allowlist()),
        GrantScope::Notes => Some(hq_mcp::gateway::notes_allowlist()),
        GrantScope::Agent => Some(hq_mcp::gateway::agent_allowlist()),
    }
}

/// Header an MCP client config fills from the `HQ_SESSION_ID` a pane launched by HQ carries.
const SPAWNED_SESSION_HEADER: &str = "x-hq-session-id";

fn spawned_by(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(SPAWNED_SESSION_HEADER)?
        .to_str()
        .ok()
        .filter(|v| !v.trim().is_empty())
}

/// Who a `tools/call` comes from, as the transport proved it.
#[derive(Default, Clone, Copy)]
pub(crate) struct CallCaller<'a> {
    pub spawned_by: Option<&'a str>,
    pub session: Option<&'a str>,
    /// A claude.ai connector grant's label.
    pub connector: Option<&'a str>,
    /// The id of an agent that proved itself with its own key.
    pub principal: Option<&'a str>,
    /// The caller as one `hq_db::actors` id.
    pub actor: Option<&'a str>,
    /// What the owner's levels in the Lockbox add to its profile or take from it.
    pub reach: Option<&'a Reach>,
}

pub(crate) async fn call_tool(
    state: &WsState,
    id: Value,
    body: &Value,
    allowed: Option<&[&str]>,
    caller: CallCaller<'_>,
) -> Json<Value> {
    let params = body.get("params").and_then(|v| v.as_object());
    let tool_name = params
        .and_then(|p| p.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let arguments = params
        .and_then(|p| p.get("arguments"))
        .and_then(|v| v.as_object())
        .cloned();
    let arguments = match caller.spawned_by {
        Some(session) => hq_mcp::gateway::mark_spawned_session(arguments.as_ref(), session),
        None => arguments,
    };
    let Some(registry) = state.registry() else {
        return rpc_err(id, -32603, "MCP registry not initialized");
    };
    // What the call says about itself. A client that sent no session handle is given one, and
    // echoes it in `_meta` on its next calls so HQ can tell its sessions apart.
    let mut origin = hq_db::actors::Origin::from_meta(params.and_then(|p| p.get("_meta")));
    let issued = origin.agent_session.is_none().then(|| {
        let handle = hq_db::actors::Origin::issue_handle();
        origin.agent_session = Some(handle.clone());
        handle
    });
    let result = hq_mcp::gateway::dispatch_for(
        &registry,
        tool_name,
        arguments.as_ref(),
        &state.db,
        allowed,
        hq_mcp::gateway::Caller {
            session: caller.session,
            connector: caller.connector,
            principal: caller.principal,
            actor: caller.actor,
            origin: Some(&origin),
            reach: caller.reach,
            ..Default::default()
        },
    )
    .await;
    match result {
        Ok(call_result) => {
            let mut reply = serde_json::to_value(&call_result).unwrap_or(json!({"content": []}));
            if let (Some(handle), Some(obj)) = (issued, reply.as_object_mut()) {
                let meta = obj.entry("_meta").or_insert_with(|| json!({}));
                if let Some(meta) = meta.as_object_mut() {
                    meta.insert(hq_db::actors::SESSION_META_KEY.into(), json!(handle));
                }
            }
            rpc_ok(id, reply)
        }
        Err(e) => rpc_err(id, e.code.0.into(), e.message),
    }
}

/// The `initialize` result.
fn initialize_result(
    registry: Option<&hq_tool_api::registry::ToolRegistry>,
    allowed: Option<&[&str]>,
    reach: &Reach,
    request: &Value,
) -> Value {
    let mut result = json!({
        "protocolVersion": negotiated_version(request),
        "capabilities": {"tools": {}, "resources": {}},
        "serverInfo": {"name": "agent-hq", "version": env!("CARGO_PKG_VERSION")}
    });
    if let Some(text) = instructions(registry, allowed, reach) {
        result["instructions"] = text.into();
    }
    result
}

/// What a connection is told about the server. Read-only (Spark) callers see only their allowlist
/// through hq_discover, so they are told where to start and get no catalog. Any other list gets
/// nothing, and the key is then omitted rather than null because strict clients (the TS SDK's
/// optional string) reject null.
fn instructions(
    registry: Option<&hq_tool_api::registry::ToolRegistry>,
    allowed: Option<&[&str]>,
    reach: &Reach,
) -> Option<String> {
    let profile = match (registry, allowed) {
        (Some(registry), None) => Some(hq_mcp::gateway::server_instructions(registry)),
        (Some(_), Some(allowed)) if allowed == hq_mcp::gateway::tasks_allowlist() => {
            Some(hq_mcp::gateway::tasks_scope_instructions())
        }
        (Some(_), Some(allowed)) if hq_mcp::gateway::is_notes_like(Some(allowed)) => {
            Some(hq_mcp::gateway::notes_scope_instructions())
        }
        (Some(_), Some(allowed)) if allowed == hq_mcp::gateway::session_allowlist() => {
            Some(hq_mcp::gateway::session_scope_instructions())
        }
        (Some(_), Some(allowed)) if allowed == hq_mcp::gateway::spark_readonly_allowlist() => {
            Some(hq_mcp::gateway::read_scope_instructions())
        }
        _ => None,
    };
    match (profile, reach.words()) {
        (Some(text), Some(more)) => Some(format!("{text}\n\n{more}")),
        (text, more) => text.or(more),
    }
}

/// The version a client asked for in `initialize`, when HQ speaks it, else the newest.
fn negotiated_version(request: &Value) -> &'static str {
    let asked = request["params"]["protocolVersion"].as_str().unwrap_or("");
    OLDER_VERSIONS
        .iter()
        .find(|v| **v == asked)
        .unwrap_or(&OLDER_VERSIONS[0])
}

/// A paired peer with a device key, as a hub's setup leaves it. Returns the key.
#[cfg(test)]
pub(crate) fn paired_device_key(db: &hq_db::Database, peer: &str) -> String {
    use hq_db::bridge_setup as rows;
    hq_db::bridge::add_peer(db, peer, "laptop", &[], &[]).unwrap();
    let key = rows::new_device_key();
    let setup = rows::Setup {
        peer_id: peer.into(),
        peer_role: rows::ROLE_MACHINE.into(),
        peer_name: "laptop".into(),
        local_port: 47_401,
        peer_offers: true,
        peer_port: Some(47_402),
        mcp_key: None,
        offered: false,
    };
    assert!(rows::record(db, &setup, Some(&key)).unwrap());
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_header_marks_a_call_and_a_blank_one_does_not() {
        let mut headers = axum::http::HeaderMap::new();
        assert_eq!(spawned_by(&headers), None);
        headers.insert(SPAWNED_SESSION_HEADER, "".parse().unwrap());
        assert_eq!(
            spawned_by(&headers),
            None,
            "an unset session variable in the client config sends a blank header"
        );
        headers.insert(SPAWNED_SESSION_HEADER, "hs-claude-code-1".parse().unwrap());
        assert_eq!(spawned_by(&headers), Some("hs-claude-code-1"));
    }

    #[tokio::test]
    async fn a_notification_gets_an_empty_202_and_a_request_or_a_refusal_gets_its_body() {
        let ok = rpc_ok(Value::Null, json!({}));
        let accepted = answer(true, ok.into());
        assert_eq!(accepted.status(), axum::http::StatusCode::ACCEPTED);
        assert!(
            axum::body::to_bytes(accepted.into_body(), usize::MAX)
                .await
                .unwrap()
                .is_empty()
        );

        let answered = answer(false, rpc_ok(json!(1), json!({"tools": []})).into());
        assert_eq!(answered.status(), axum::http::StatusCode::OK);
        let refused = answer(true, rpc_err(Value::Null, -32001, "Unauthorized").into());
        let bytes = axum::body::to_bytes(refused.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("Unauthorized"));
    }

    /// A value set for both scopes stays narrow, and the key counts as configured.
    #[test]
    fn the_presence_key_is_recognised_and_is_not_the_full_key() {
        let keys = McpKeys {
            full: Some("same".into()),
            presence: Some("same".into()),
            ..McpKeys::default()
        };
        assert!(keys.is_presence("same"));
        assert!(!keys.is_presence("other") && !keys.is_presence(""));
        assert!(!keys.none_configured());
    }

    #[test]
    fn initialize_omits_instructions_instead_of_sending_null() {
        let spark: &[&str] = &["vault_read"];
        let registry = hq_tool_api::registry::ToolRegistry::new();
        let req = json!({});
        assert!(
            initialize_result(None, None, &Reach::default(), &req)
                .get("instructions")
                .is_none()
        );
        assert!(
            initialize_result(Some(&registry), Some(spark), &Reach::default(), &req)
                .get("instructions")
                .is_none()
        );
        assert!(
            initialize_result(Some(&registry), None, &Reach::default(), &req)["instructions"]
                .is_string()
        );
    }

    #[test]
    fn a_read_only_connection_is_told_where_to_start() {
        let registry = hq_tool_api::registry::ToolRegistry::new();
        let read = hq_mcp::gateway::spark_readonly_allowlist();
        let result = initialize_result(Some(&registry), Some(read), &Reach::default(), &json!({}));
        let text = result["instructions"].as_str().unwrap();
        assert!(text.starts_with("Start with `brief`."), "{text}");
        assert!(text.contains("Then `vault_changes`. Read sections, not whole notes."));
    }

    #[test]
    fn initialize_answers_the_version_asked_for_or_the_newest() {
        let ask = |v: &str| json!({"params": {"protocolVersion": v}});
        for v in OLDER_VERSIONS {
            assert_eq!(negotiated_version(&ask(v)), *v);
        }
        assert_eq!(negotiated_version(&ask("2099-01-01")), OLDER_VERSIONS[0]);
        assert_eq!(negotiated_version(&json!({})), OLDER_VERSIONS[0]);
        assert_eq!(
            initialize_result(None, None, &Reach::default(), &ask("2025-11-25"))["protocolVersion"],
            "2025-11-25"
        );
    }

    use axum::body::Body;
    use axum::http::Request;
    use hq_tool_api::registry::{HqTool, ToolRegistry};
    use tower::ServiceExt;

    const FULL: &str = "full-key-1111";
    const SPARK: &str = "spark-key-2222";
    const HANDOFF: &str = "handoff-key-3333";
    const TASKS: &str = "tasks-key-4444";
    const NOTES: &str = "notes-key-5555";

    struct Fake(&'static str, &'static str);

    #[async_trait::async_trait]
    impl HqTool for Fake {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "fake"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        fn category(&self) -> &str {
            self.1
        }
        async fn execute(&self, _args: Value) -> anyhow::Result<Value> {
            Ok(json!({"ran": self.0}))
        }
    }

    /// `vault_search` is in every scope, `harness_session_logs` only in Spark's,
    /// `task_create` only in handoff's, and `config_edit` in neither.
    fn app() -> axum::Router {
        app_with(None)
    }

    fn app_with(connector: Option<hq_core::config::ConnectorSettings>) -> axum::Router {
        app_and_state(connector).0
    }

    fn app_and_state(
        connector: Option<hq_core::config::ConnectorSettings>,
    ) -> (axum::Router, Arc<WsState>) {
        let mut registry = ToolRegistry::new();
        for (name, category) in [
            ("vault_search", "vault"),
            ("harness_session_logs", "sessions"),
            ("task_create", "tasks"),
            ("config_edit", "config"),
            ("harness_session_spawn", "sessions"),
            ("vault_note", "vault"),
            ("vault_delete", "vault"),
        ] {
            registry.register(Box::new(Fake(name, category)));
        }
        let vault = tempfile::TempDir::new().unwrap();
        let mut state =
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry));
        state.connector = connector;
        let state = Arc::new(state);
        let served = state.clone();
        let keys = Arc::new(McpKeys {
            full: Some(FULL.into()),
            spark: Some(SPARK.into()),
            handoff: Some(HANDOFF.into()),
            tasks: Some(TASKS.into()),
            notes: Some(NOTES.into()),
            presence: None,
        });
        let router = axum::Router::new().route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let (state, keys) = (state.clone(), keys.clone());
                    async move { respond(&state, &headers, body, &keys, Door::default()).await }
                },
            ),
        );
        (router, served)
    }

    async fn send(app: &axum::Router, key: Option<&str>, body: Value) -> axum::response::Response {
        let mut req = Request::post("/mcp").header("content-type", "application/json");
        if let Some(key) = key {
            req = req.header("authorization", format!("Bearer {key}"));
        }
        app.clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap()
    }

    async fn rpc(app: &axum::Router, key: Option<&str>, body: Value) -> Value {
        let res = send(app, key, body).await;
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn list() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})
    }

    fn call(tool: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
               "params": {"name": "hq_call", "arguments": {"tool": tool, "args": {}}}})
    }

    fn discover() -> Value {
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "hq_discover", "arguments": {}}})
    }

    /// The tools `hq_discover` lists for `key`: a bare call names the categories, then each
    /// category is asked for its tools.
    async fn discover_names(app: &axum::Router, key: Option<&str>) -> Vec<String> {
        let tool_text = |reply: &Value| {
            reply["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("{}")
                .to_string()
        };
        let index: Value =
            serde_json::from_str(&tool_text(&rpc(app, key, discover()).await)).unwrap();
        let mut names = Vec::new();
        for category in index["categories"]
            .as_object()
            .map(|c| c.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
        {
            let ask = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": {"name": "hq_discover", "arguments": {"category": category}}});
            let body: Value = serde_json::from_str(&tool_text(&rpc(app, key, ask).await)).unwrap();
            names.extend(
                body["tools"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|t| t["name"].as_str().unwrap().to_string()),
            );
        }
        names
    }

    #[tokio::test]
    async fn a_request_without_a_key_is_refused_for_every_method() {
        let app = app();
        for body in [list(), call("vault_search"), discover()] {
            let res = rpc(&app, None, body).await;
            assert_eq!(res["error"]["code"], -32001, "{res}");
            assert!(res.get("result").is_none(), "{res}");
        }
        let wrong = rpc(&app, Some("nope"), list()).await;
        assert_eq!(wrong["error"]["code"], -32001);
    }

    fn challenge(res: &axum::response::Response) -> String {
        res.headers()
            .get(axum::http::header::WWW_AUTHENTICATE)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_refusal_is_a_401_with_a_challenge_and_a_key_is_a_200() {
        use axum::http::StatusCode;
        let app = app();
        let res = send(&app, None, list()).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(challenge(&res), r#"Bearer realm="agent-hq""#);
        let wrong = send(&app, Some("nope"), list()).await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        assert!(challenge(&wrong).contains(r#"error="invalid_token""#));
        assert!(!challenge(&wrong).contains("resource_metadata"));
        let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let refused = send(&app, None, notification.clone()).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        for key in [FULL, SPARK, HANDOFF, TASKS] {
            assert_eq!(send(&app, Some(key), list()).await.status(), StatusCode::OK);
            let accepted = send(&app, Some(key), notification.clone()).await;
            assert_eq!(accepted.status(), StatusCode::ACCEPTED, "{key}");
        }
    }

    #[tokio::test]
    async fn with_the_connector_on_the_challenge_points_at_the_metadata() {
        let app = app_with(Some(hq_core::config::ConnectorSettings {
            public: "https://hq.example.com".into(),
            consent: "https://hq.example.com".into(),
            default_scope: "read_only".into(),
        }));
        let res = send(&app, None, list()).await;
        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert_eq!(
            challenge(&res),
            r#"Bearer realm="agent-hq", resource_metadata="https://hq.example.com/.well-known/oauth-protected-resource""#
        );
    }

    #[tokio::test]
    async fn every_notification_is_an_empty_202() {
        let app = app();
        for method in ["notifications/initialized", "notifications/cancelled"] {
            let note = json!({"jsonrpc": "2.0", "method": method});
            let res = send(&app, Some(FULL), note).await;
            assert_eq!(res.status(), axum::http::StatusCode::ACCEPTED, "{method}");
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(bytes.is_empty(), "{method}");
        }
    }

    #[tokio::test]
    async fn unknown_methods_answer_method_not_found() {
        let app = app();
        let probe = json!({"jsonrpc": "2.0", "id": 9, "method": "server/discover"});
        let res = rpc(&app, Some(FULL), probe).await;
        assert_eq!(res["error"]["code"], -32601, "{res}");
    }

    /// A request as a 2026-07-28 client sends it: the version and capabilities in `_meta`, the
    /// version, method and name mirrored in headers.
    async fn current(app: &axum::Router, key: Option<&str>, mut body: Value) -> (u16, Value) {
        body["params"]["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "claude-code", "version": "2.1.358"},
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        let method = body["method"].as_str().unwrap().to_string();
        let mut req = Request::post("/mcp")
            .header("content-type", "application/json")
            .header("mcp-protocol-version", "2026-07-28")
            .header("mcp-method", &method);
        if let Some(name) = body["params"]["name"].as_str() {
            req = req.header("mcp-name", name);
        }
        if let Some(key) = key {
            req = req.header("authorization", format!("Bearer {key}"));
        }
        let res = app
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    fn ask(method: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": {}})
    }

    #[tokio::test]
    async fn a_current_client_discovers_lists_and_calls_without_initialize() {
        let app = app();
        let (status, res) = current(&app, Some(FULL), ask("server/discover")).await;
        assert_eq!(status, 200, "{res}");
        let result = &res["result"];
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["supportedVersions"][0], "2026-07-28");
        assert_eq!(result["capabilities"]["tools"], json!({}));
        assert!(
            result["capabilities"].get("extensions").is_none(),
            "tasks are for connector grants: {res}"
        );
        assert!(result["instructions"].is_string());
        assert_eq!(result["cacheScope"], "private");

        let (status, res) = current(&app, Some(FULL), ask("tools/list")).await;
        assert_eq!(status, 200);
        assert_eq!(res["result"]["tools"].as_array().map(Vec::len), Some(4));
        assert!(res["result"]["ttlMs"].is_u64(), "{res}");

        let mut body = ask("tools/call");
        body["params"] = json!({"name": "hq_call", "arguments": {"tool": "vault_search"}});
        let (status, res) = current(&app, Some(FULL), body).await;
        assert_eq!(status, 200);
        assert_eq!(res["result"]["resultType"], "complete", "{res}");
        assert!(
            res["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("vault_search")
        );
    }

    #[tokio::test]
    async fn a_current_client_without_a_key_is_challenged_before_anything_else() {
        let app = app();
        let (status, res) = current(&app, None, ask("server/discover")).await;
        assert_eq!(status, 401, "{res}");
    }

    #[tokio::test]
    async fn the_current_protocol_has_no_ping_and_no_task_for_a_client_that_did_not_ask() {
        let app = app();
        for method in ["ping", "subscriptions/listen", "events/list"] {
            let (status, res) = current(&app, Some(FULL), ask(method)).await;
            assert_eq!(
                (status, &res["error"]["code"]),
                (404, &json!(-32601)),
                "{method}"
            );
        }
        let mut body = ask("tasks/get");
        body["params"]["taskId"] = "task_1".into();
        let (status, res) = current(&app, Some(FULL), body).await;
        // `Mcp-Name` is missing, which is checked first.
        assert_eq!(
            (status, &res["error"]["code"]),
            (400, &json!(-32020)),
            "{res}"
        );
    }

    /// The client HQ uses for another HQ (`remote_mcp`), against this server over a real socket.
    #[tokio::test]
    async fn hqs_own_client_speaks_the_current_protocol_to_it() {
        let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let saw = seen.clone();
        let app = app().layer(axum::middleware::from_fn(
            move |req: Request<Body>, next: axum::middleware::Next| {
                let method = req.headers().get("mcp-method");
                if let Some(method) = method.and_then(|m| m.to_str().ok()) {
                    saw.lock().unwrap().push(method.to_string());
                }
                next.run(req)
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let server = hq_core::config::RemoteMcpServer {
            name: "hub".into(),
            url,
            api_key: Some(FULL.into()),
            live_user_turn_only: true,
        };
        let args = json!({"tool": "vault_search", "args": {}});
        let out = hq_tools_web::remote_mcp::call_named_server(&server, "hq_call", args)
            .await
            .unwrap();
        assert!(out.to_string().contains("vault_search"), "{out}");
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|m| m == "tools/call"), "{seen:?}");
    }

    /// Claude Code 2.1.352 opened with `server/discover` carrying the 2026-07-28 `_meta` and no
    /// older handshake. A client that asks for 2026-07-28 in `initialize` is answered with the
    /// newest version that handshake speaks, not an error.
    #[tokio::test]
    async fn initialize_still_works_for_a_client_that_asks_for_the_current_version() {
        let app = app();
        let init = json!({"jsonrpc": "2.0", "id": 3, "method": "initialize",
                          "params": {"protocolVersion": "2026-07-28", "capabilities": {}}});
        let res = rpc(&app, Some(FULL), init).await;
        assert_eq!(res["result"]["protocolVersion"], "2025-11-25", "{res}");
        assert!(res["result"].get("resultType").is_none(), "{res}");
    }

    #[tokio::test]
    async fn tools_list_is_the_two_gateway_tools_and_names_only_reachable_categories() {
        let app = app();
        let description = |res: &Value| res["result"]["tools"].to_string();
        for key in [FULL, SPARK, HANDOFF, TASKS] {
            let res = rpc(&app, Some(key), list()).await;
            let tools = res["result"]["tools"].as_array().unwrap();
            let listed: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
            // A key that reaches only read tools is not offered a tool to write with.
            let expected: &[&str] = if key == SPARK {
                &["hq_discover", "hq_read", "hq_call"]
            } else {
                &["hq_discover", "hq_read", "hq_write", "hq_call"]
            };
            assert_eq!(listed, expected, "{key}");
        }
        let full = description(&rpc(&app, Some(FULL), list()).await);
        assert!(
            full.contains("config") && full.contains("tasks") && full.contains("sessions"),
            "{full}"
        );
        let spark = description(&rpc(&app, Some(SPARK), list()).await);
        assert!(
            spark.contains("vault") && spark.contains("sessions"),
            "{spark}"
        );
        assert!(
            !spark.contains("config") && !spark.contains("tasks"),
            "{spark}"
        );
        let handoff = description(&rpc(&app, Some(HANDOFF), list()).await);
        assert!(
            handoff.contains("tasks") && !handoff.contains("config"),
            "{handoff}"
        );
        assert!(
            handoff.contains("sessions"),
            "handoff can spawn sessions: {handoff}"
        );
        let tasks = description(&rpc(&app, Some(TASKS), list()).await);
        assert!(tasks.contains("tasks"), "{tasks}");
        assert!(
            !tasks.contains("vault") && !tasks.contains("config") && !tasks.contains("sessions"),
            "{tasks}"
        );
    }

    #[tokio::test]
    async fn discovery_is_filtered_to_the_key_scope() {
        let app = app();
        let full = discover_names(&app, Some(FULL)).await;
        assert_eq!(full.len(), 7, "{full:?}");
        let spark = discover_names(&app, Some(SPARK)).await;
        assert_eq!(spark, ["harness_session_logs", "vault_search"]);
        let handoff = discover_names(&app, Some(HANDOFF)).await;
        assert_eq!(
            handoff,
            ["harness_session_spawn", "task_create", "vault_search"]
        );
        let tasks = discover_names(&app, Some(TASKS)).await;
        assert_eq!(
            tasks,
            ["task_create"],
            "no vault and no session tools on the tasks key"
        );
        let notes = discover_names(&app, Some(NOTES)).await;
        assert_eq!(
            notes,
            [
                "harness_session_logs",
                "task_create",
                "vault_note",
                "vault_search"
            ],
            "the notes key sees its reads, its note write and its task tool, and not vault_delete"
        );
    }

    /// The `notes` profile: reads, creating notes, and task work. Everything that deletes, runs
    /// code, starts a session or changes settings is out of scope, and reads as a missing tool.
    #[tokio::test]
    async fn the_notes_key_reads_writes_notes_and_files_tasks_and_nothing_more() {
        let app = app();
        for (tool, runs) in [
            ("vault_search", true),
            ("harness_session_logs", true),
            ("vault_note", true),
            ("task_create", true),
            ("vault_delete", false),
            ("harness_session_spawn", false),
            ("config_edit", false),
        ] {
            let res = rpc(&app, Some(NOTES), call(tool)).await;
            if runs {
                assert!(!call_failed(&res), "notes should run {tool}: {res}");
                assert!(res.to_string().contains(tool), "{res}");
            } else {
                let message = res["error"]["message"].as_str().unwrap();
                assert!(
                    message.starts_with(&format!("unknown tool: {tool}.")),
                    "notes {tool}: {res}"
                );
            }
        }
        // The narrower profiles stay narrow: the read key cannot write a note.
        for key in [SPARK, TASKS] {
            let res = rpc(&app, Some(key), call("vault_note")).await;
            assert!(call_failed(&res), "{key} must not write notes: {res}");
        }
        // And the full key still reaches what the notes key cannot.
        let res = rpc(&app, Some(FULL), call("vault_delete")).await;
        assert!(!call_failed(&res), "{res}");
        let init = rpc(
            &app,
            Some(NOTES),
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2025-11-25", "capabilities": {}}}),
        )
        .await;
        let text = init["result"]["instructions"].as_str().unwrap_or_default();
        assert!(
            text.contains("vault_note") && text.contains("cannot delete"),
            "the notes key is told what it may do: {init}"
        );
    }

    #[test]
    fn an_agent_grant_maps_to_the_agent_allowlist() {
        use hq_db::mcp_connector::GrantScope;
        assert_eq!(
            grant_allowlist(GrantScope::Agent),
            Some(hq_mcp::gateway::agent_allowlist())
        );
        assert_eq!(GrantScope::parse("agent"), Some(GrantScope::Agent));
        assert_eq!(GrantScope::Agent.as_str(), "agent");
    }

    #[test]
    fn a_notes_grant_maps_to_the_notes_allowlist() {
        use hq_db::mcp_connector::GrantScope;
        assert_eq!(
            grant_allowlist(GrantScope::Notes),
            Some(hq_mcp::gateway::notes_allowlist())
        );
        assert_eq!(GrantScope::parse("notes"), Some(GrantScope::Notes));
        assert_eq!(GrantScope::Notes.as_str(), "notes");
    }

    fn call_failed(res: &Value) -> bool {
        res.get("error").is_some() || res["result"]["isError"] == true
    }

    #[tokio::test]
    async fn a_tool_outside_the_key_scope_is_refused_and_one_inside_it_runs() {
        let app = app();
        let cases = [
            (FULL, "config_edit", true),
            (FULL, "task_create", true),
            (SPARK, "vault_search", true),
            (SPARK, "harness_session_logs", true),
            (SPARK, "task_create", false),
            (SPARK, "config_edit", false),
            (HANDOFF, "task_create", true),
            (HANDOFF, "vault_search", true),
            (HANDOFF, "harness_session_logs", false),
            (HANDOFF, "config_edit", false),
            (TASKS, "task_create", true),
            (TASKS, "vault_search", false),
            (TASKS, "harness_session_spawn", false),
            (TASKS, "harness_session_logs", false),
            (TASKS, "config_edit", false),
        ];
        for (key, tool, runs) in cases {
            let res = rpc(&app, Some(key), call(tool)).await;
            if runs {
                assert!(!call_failed(&res), "{key} should run {tool}: {res}");
                assert!(res.to_string().contains(tool), "{res}");
            } else {
                // Out of scope reads as "no such tool", so a key cannot probe for what exists.
                let message = res["error"]["message"].as_str().unwrap();
                assert!(
                    message.starts_with(&format!("unknown tool: {tool}.")),
                    "{key} {tool}: {res}"
                );
                assert!(!message.contains("permitted"), "{key} {tool}: {res}");
            }
        }
    }

    /// Records the caller session each call arrives with.
    struct WhoAmI;

    #[async_trait::async_trait]
    impl HqTool for WhoAmI {
        fn name(&self) -> &str {
            "task_get"
        }
        fn description(&self) -> &str {
            "reports the attested caller"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        async fn execute(&self, args: Value) -> anyhow::Result<Value> {
            Ok(json!({"caller": hq_tools::harness_session::caller_session(&args)}))
        }
    }

    /// An app whose database holds one running session and its token.
    fn session_app() -> (axum::Router, String) {
        session_app_as(false)
    }

    /// `session_app`, the session being an agent the owner runs by hand in a desktop pane when
    /// `desktop`.
    fn session_app_as(desktop: bool) -> (axum::Router, String) {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Fake("team_roster", "agent-comm")));
        registry.register(Box::new(WhoAmI));
        registry.register(Box::new(Fake("vault_search", "vault")));
        registry.register(Box::new(Fake("config_edit", "config")));
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry)),
        );
        let token = state
            .db
            .with_conn(|c| {
                hq_db::harness_sessions_registry::insert(
                    c,
                    &hq_db::harness_sessions_registry::NewSession {
                        id: "hs-agent",
                        harness: "claude-code",
                        label: "t",
                        cwd: "/t",
                        mission_id: None,
                        placement: hq_db::harness_sessions_registry::Placement {
                            host: "native",
                            agent_name: "hs-agent",
                            workspace_id: "hs-agent",
                            pane_id: "hs-agent",
                        },
                        purpose: None,
                    },
                )?;
                if desktop {
                    hq_db::harness_sessions_registry::set_origin(
                        c,
                        "hs-agent",
                        hq_db::harness_sessions_registry::ORIGIN_DESKTOP,
                    )?;
                }
                hq_db::session_tokens::mint(c, "hs-agent")
            })
            .unwrap();
        let keys = Arc::new(McpKeys {
            full: Some(FULL.into()),
            ..McpKeys::default()
        });
        let app = axum::Router::new().route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let (state, keys) = (state.clone(), keys.clone());
                    async move { respond(&state, &headers, body, &keys, Door::default()).await }
                },
            ),
        );
        (app, token)
    }

    fn call_with(tool: &str, args: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
               "params": {"name": "hq_call", "arguments": {"tool": tool, "args": args}}})
    }

    fn result_of(res: &Value) -> Value {
        let text = res["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("null");
        serde_json::from_str(text).unwrap_or(Value::Null)
    }

    #[tokio::test]
    async fn a_session_token_is_attested_and_limited_to_the_session_allowlist() {
        let (app, token) = session_app();
        let ok = rpc(&app, Some(&token), call_with("task_get", json!({}))).await;
        assert_eq!(result_of(&ok)["caller"], "hs-agent", "{ok}");

        for tool in ["vault_search", "config_edit"] {
            let denied = rpc(&app, Some(&token), call_with(tool, json!({}))).await;
            assert!(denied.get("error").is_some(), "{tool}: {denied}");
        }
    }

    #[tokio::test]
    async fn a_desktop_panes_session_reaches_the_roster_and_nothing_a_helper_may_write() {
        let (app, token) = session_app_as(true);
        let roster = rpc(&app, Some(&token), call_with("team_roster", json!({}))).await;
        assert!(roster.get("error").is_none(), "{roster}");
        // `task_get` is open to a launched helper and closed to a desktop pane.
        let denied = rpc(&app, Some(&token), call_with("task_get", json!({}))).await;
        assert!(denied.get("error").is_some(), "{denied}");
        // The same token shape on a launched session still works.
        let (helper, helper_token) = session_app_as(false);
        let ok = rpc(
            &helper,
            Some(&helper_token),
            call_with("task_get", json!({})),
        )
        .await;
        assert!(ok.get("error").is_none(), "{ok}");
    }

    #[tokio::test]
    async fn a_session_token_connects_with_instructions_that_name_its_tools() {
        let (app, token) = session_app();
        let init = json!({"jsonrpc": "2.0", "id": 9, "method": "initialize",
                          "params": {"protocolVersion": "2025-06-18"}});
        let res = rpc(&app, Some(&token), init.clone()).await;
        let text = res["result"]["instructions"].as_str().unwrap_or_default();
        assert!(
            text.contains("report_blocked") && text.contains("sandbox_request"),
            "a helper is told how to get unstuck: {res}"
        );
        // The full key gets the catalog, never the helper's guide.
        let full = rpc(&app, Some(FULL), init).await;
        let full = full["result"]["instructions"].as_str().unwrap_or_default();
        assert!(!full.contains("Working as an HQ helper"), "{full}");
    }

    #[tokio::test]
    async fn a_session_cannot_pose_as_another_session() {
        let (app, token) = session_app();
        let spoof = call_with("task_get", json!({"_hq_caller_session": "hs-victim"}));
        let res = rpc(&app, Some(&token), spoof).await;
        assert_eq!(result_of(&res)["caller"], "hs-agent", "{res}");
    }

    #[tokio::test]
    async fn keys_are_never_given_an_attested_session_and_bad_tokens_are_refused() {
        let (app, _token) = session_app();
        let spoof = call_with("task_get", json!({"_hq_caller_session": "hs-victim"}));
        let res = rpc(&app, Some(FULL), spoof).await;
        assert_eq!(result_of(&res)["caller"], Value::Null, "{res}");

        for secret in ["hqs_forged", "not-a-token"] {
            let res = rpc(&app, Some(secret), call_with("task_get", json!({}))).await;
            assert_eq!(res["error"]["code"], -32001, "{secret}: {res}");
        }
    }

    /// A computer the owner has not given full access reaches sending text and nothing else, is
    /// told why, and loses and gains the rest with no new key and no restart.
    #[tokio::test]
    async fn a_limited_computers_key_sends_text_and_nothing_else() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Fake("config_edit", "config")));
        registry.register(Box::new(Fake("vault_search", "vault")));
        registry.register(Box::new(Fake("send_to_devices", "notifications")));
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry)),
        );
        let key = paired_device_key(&state.db, "aa11");
        let served = state.clone();
        let app = axum::Router::new().route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let state = served.clone();
                    async move {
                        let door = Door {
                            dev_open: false,
                            paired_devices: true,
                        };
                        respond(&state, &headers, body, &McpKeys::default(), door).await
                    }
                },
            ),
        );
        let limited = |res: &Value| {
            res["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("limited access"))
        };
        for tool in ["config_edit", "vault_search", "run_steps", "no_such_tool"] {
            let res = rpc(&app, Some(&key), call(tool)).await;
            assert!(limited(&res), "{tool}: {res}");
        }
        for name in ["hq_read", "hq_write"] {
            let mut body = call("vault_search");
            body["params"]["name"] = name.into();
            assert!(limited(&rpc(&app, Some(&key), body).await), "{name}");
        }
        let pass = json!({"jsonrpc": "2.0", "id": 1, "method": hq_tools::google::lend::METHOD,
                          "params": {"account": ""}});
        assert!(limited(&rpc(&app, Some(&key), pass).await));
        let sent = rpc(&app, Some(&key), call("send_to_devices")).await;
        assert!(!call_failed(&sent), "sending still works: {sent}");
        // It still connects, and its list names nothing it cannot use.
        let listing = rpc(&app, Some(&key), list()).await.to_string();
        assert!(!listing.contains("vault"), "{listing}");

        hq_db::bridge_setup::set_full_access(&state.db, "aa11", true).unwrap();
        let res = rpc(&app, Some(&key), call("config_edit")).await;
        assert!(!call_failed(&res), "full access runs config_edit: {res}");
        hq_db::bridge_setup::set_full_access(&state.db, "aa11", false).unwrap();
        assert!(limited(&rpc(&app, Some(&key), call("config_edit")).await));
    }

    /// A paired device's key, on a server with no key in its environment (a phone): full scope,
    /// once the owner gave it that, through the paired-devices door, nothing on the main listener.
    #[tokio::test]
    async fn a_paired_devices_key_has_full_scope_and_dies_with_the_pairing() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Fake("config_edit", "config")));
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry)),
        );
        let key = paired_device_key(&state.db, "aa11");
        hq_db::bridge_setup::set_full_access(&state.db, "aa11", true).unwrap();
        let keys = Arc::new(McpKeys::default());
        let route = |paired_devices: bool| {
            let (state, keys) = (state.clone(), keys.clone());
            axum::Router::new().route(
                "/mcp",
                axum::routing::post(
                    move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                        let (state, keys) = (state.clone(), keys.clone());
                        let door = Door {
                            dev_open: false,
                            paired_devices,
                        };
                        async move { respond(&state, &headers, body, &keys, door).await }
                    },
                ),
            )
        };
        // Mutation: drop `door.paired_devices` from the device key check. The main listener
        // then gives a stolen device key the owner's full scope.
        let main = route(false);
        let res = rpc(&main, Some(&key), call("config_edit")).await;
        assert_eq!(res["error"]["code"], -32001, "main listener: {res}");
        let app = route(true);
        let res = rpc(&app, Some(&key), call("config_edit")).await;
        assert!(!call_failed(&res), "full scope runs config_edit: {res}");
        let forged = hq_db::bridge_setup::new_device_key();
        assert_eq!(
            rpc(&app, Some(&forged), list()).await["error"]["code"],
            -32001
        );
        hq_db::bridge::revoke(&state.db, "aa11").unwrap();
        assert_eq!(rpc(&app, Some(&key), list()).await["error"]["code"], -32001);
    }

    /// An agent's own key opens exactly its profile, is told apart from the owner's keys, and
    /// stops working the moment it is paused or revoked, without touching any other key.
    #[tokio::test]
    async fn an_agent_key_opens_its_profile_and_stops_when_paused_or_revoked() {
        let (app, state) = app_and_state(None);
        let make = |name: &str, profile: &str| {
            state
                .db
                .with_conn(|c| hq_db::principals::create(c, name, "openai", "cli-local", profile))
                .unwrap()
        };
        let reader = make("reader", "read");
        let writer = make("writer", "notes");

        let seen = |res: &Value| res["result"]["content"][0]["text"].to_string();
        // Read: can search, cannot write.
        assert!(seen(&rpc(&app, Some(&reader.key), call("vault_search")).await).contains("ran"));
        let denied = rpc(&app, Some(&reader.key), call("vault_note")).await;
        assert!(denied.to_string().contains("unknown tool"), "{denied}");
        // Notes: can write notes, not config or sessions.
        assert!(seen(&rpc(&app, Some(&writer.key), call("vault_note")).await).contains("ran"));
        for tool in ["config_edit", "harness_session_spawn", "vault_delete"] {
            let res = rpc(&app, Some(&writer.key), call(tool)).await;
            assert!(res.to_string().contains("unknown tool"), "{tool}: {res}");
        }
        // Its list shows only what it can reach.
        let listing = rpc(&app, Some(&writer.key), list()).await.to_string();
        assert!(!listing.contains("config"), "{listing}");

        // Pause one: its calls stop with a clear reason, the other and the owner go on.
        state
            .db
            .with_conn(|c| hq_db::principals::pause(c, &writer.principal.id))
            .unwrap();
        let paused = rpc(&app, Some(&writer.key), call("vault_note")).await;
        assert_eq!(paused["error"]["code"], -32001, "{paused}");
        assert!(paused.to_string().contains("paused"), "{paused}");
        assert!(seen(&rpc(&app, Some(&reader.key), call("vault_search")).await).contains("ran"));
        assert!(seen(&rpc(&app, Some(FULL), call("config_edit")).await).contains("ran"));

        state
            .db
            .with_conn(|c| hq_db::principals::revoke(c, &writer.principal.id))
            .unwrap();
        let revoked = rpc(&app, Some(&writer.key), call("vault_note")).await;
        assert!(revoked.to_string().contains("revoked"), "{revoked}");

        // A key that merely looks like an agent key is just refused.
        let forged = rpc(&app, Some("hqp_0000"), call("vault_search")).await;
        assert_eq!(forged["error"]["code"], -32001, "{forged}");
        assert!(!forged.to_string().contains("paused"), "{forged}");
    }
    /// The `agent` profile is the notes profile without the session-log tools: it writes notes
    /// like a notes key, and what only made noise for an outside agent is out of its reach.
    #[tokio::test]
    async fn an_agent_profile_key_writes_notes_but_has_no_session_logs() {
        let (app, state) = app_and_state(None);
        let make = |name: &str, profile: &str| {
            state
                .db
                .with_conn(|c| hq_db::principals::create(c, name, "openai", "cli-local", profile))
                .unwrap()
        };
        let agent = make("agent-one", "agent");
        let notes = make("notes-one", "notes");
        let seen = |res: &Value| res["result"]["content"][0]["text"].to_string();

        assert!(seen(&rpc(&app, Some(&agent.key), call("vault_note")).await).contains("ran"));
        assert!(seen(&rpc(&app, Some(&agent.key), call("vault_search")).await).contains("ran"));
        for tool in ["config_edit", "harness_session_spawn", "vault_delete"] {
            let res = rpc(&app, Some(&agent.key), call(tool)).await;
            assert!(res.to_string().contains("unknown tool"), "{tool}: {res}");
        }
        // A notes key reads session logs; the agent profile does not.
        assert!(
            seen(&rpc(&app, Some(&notes.key), call("harness_session_logs")).await).contains("ran")
        );
        let logs = rpc(&app, Some(&agent.key), call("harness_session_logs")).await;
        assert!(logs.to_string().contains("unknown tool"), "{logs}");
    }

    /// One agent key is held to a call budget per minute. A runaway agent stops alone: the owner's
    /// own keys and every other agent go on.
    #[tokio::test]
    async fn a_looping_agent_key_is_limited_alone() {
        let (app, state) = app_and_state(None);
        let make = |name: &str| {
            state
                .db
                .with_conn(|c| hq_db::principals::create(c, name, "openai", "cli-local", "read"))
                .unwrap()
        };
        let looper = make("looper");
        let other = make("other");
        let seen = |res: &Value| res["result"]["content"][0]["text"].to_string();

        for _ in 0..crate::oauth::guard::MAX_PRINCIPAL_CALLS_PER_MINUTE {
            let res = rpc(&app, Some(&looper.key), call("vault_search")).await;
            assert!(seen(&res).contains("ran"), "{res}");
        }
        let stopped = rpc(&app, Some(&looper.key), call("vault_search")).await;
        assert!(seen(&stopped).contains("Too many calls"), "{stopped}");
        assert_eq!(stopped["result"]["isError"], true, "{stopped}");
        assert!(seen(&rpc(&app, Some(&other.key), call("vault_search")).await).contains("ran"));
        assert!(seen(&rpc(&app, Some(FULL), call("vault_search")).await).contains("ran"));
    }

    /// Hands back the actor the gateway set, so a test sees what a tool would.
    struct ActorEcho(&'static str);

    #[async_trait::async_trait]
    impl HqTool for ActorEcho {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "reports the actor"
        }
        fn parameters(&self) -> Value {
            json!({})
        }
        async fn execute(&self, args: Value) -> anyhow::Result<Value> {
            Ok(json!({"actor": args.get(hq_db::actors::ACTOR_ARG), "args": args}))
        }
    }

    /// Every way in is logged under its own actor id, a tool is told the same id, and a caller's
    /// own `_hq_actor` never reaches a tool. Before, every outside call was `mcp-external`.
    #[tokio::test]
    async fn every_way_in_is_logged_and_passed_on_as_its_own_actor() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(ActorEcho("vault_search")));
        registry.register(Box::new(ActorEcho("task_get")));
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry)),
        );
        let agent = state
            .db
            .with_conn(|c| {
                hq_db::principals::create(c, "codex-laptop", "openai", "cli-local", "read")
            })
            .unwrap();
        let device = paired_device_key(&state.db, "aabbccddeeff00112233");
        hq_db::bridge_setup::set_full_access(&state.db, "aabbccddeeff00112233", true).unwrap();
        let session = state
            .db
            .with_conn(|c| {
                hq_db::harness_sessions_registry::insert(
                    c,
                    &hq_db::harness_sessions_registry::NewSession {
                        id: "hs-agent",
                        harness: "claude-code",
                        label: "t",
                        cwd: "/t",
                        mission_id: None,
                        placement: hq_db::harness_sessions_registry::Placement {
                            host: "native",
                            agent_name: "hs-agent",
                            workspace_id: "hs-agent",
                            pane_id: "hs-agent",
                        },
                        purpose: None,
                    },
                )?;
                hq_db::session_tokens::mint(c, "hs-agent")
            })
            .unwrap();
        let keys = Arc::new(McpKeys {
            full: Some(FULL.into()),
            notes: Some(NOTES.into()),
            ..McpKeys::default()
        });
        let served = state.clone();
        let app = axum::Router::new().route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let (state, keys) = (served.clone(), keys.clone());
                    let door = Door {
                        dev_open: false,
                        paired_devices: true,
                    };
                    async move { respond(&state, &headers, body, &keys, door).await }
                },
            ),
        );
        // A launched helper's list holds `task_get`, not `vault_search`.
        let cases = [
            (FULL, "vault_search", "env:full"),
            (NOTES, "vault_search", "env:notes"),
            (agent.key.as_str(), "vault_search", "pr_codex-laptop"),
            (device.as_str(), "vault_search", "owner@aabbccddeeff"),
            (session.as_str(), "task_get", "helper:hs-agent"),
        ];
        for (key, tool, actor) in cases {
            // A caller that writes its own `_hq_actor` still gets the one the gateway proved.
            let forged = call_with(tool, json!({"_hq_actor": "owner@someone-else"}));
            let res = rpc(&app, Some(key), forged).await;
            assert_eq!(result_of(&res)["actor"], actor, "{res}");
        }
        let logged: Vec<String> = state
            .db
            .with_conn(|c| {
                let mut stmt = c.prepare("SELECT agent_name FROM tool_usage ORDER BY id")?;
                Ok(stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<String>, _>>()?)
            })
            .unwrap();
        let want: Vec<&str> = cases.iter().map(|(_, _, actor)| *actor).collect();
        assert_eq!(logged, want);
    }
    /// With no handle a call is given one and told it in `_meta`; a client that echoes it keeps
    /// one session, and the client name and trace id it sends reach the tool. Nothing a caller
    /// put in the arguments for these markers survives.
    #[tokio::test]
    async fn a_call_gets_a_session_handle_and_its_meta_reaches_the_tool() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(ActorEcho("vault_search")));
        let vault = tempfile::TempDir::new().unwrap();
        let state = Arc::new(
            WsState::new(vault.path().to_path_buf(), None).with_registry(Arc::new(registry)),
        );
        let served = state.clone();
        let keys = Arc::new(McpKeys::with_full(FULL));
        let app = axum::Router::new().route(
            "/mcp",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                    let (state, keys) = (served.clone(), keys.clone());
                    async move { respond(&state, &headers, body, &keys, Door::default()).await }
                },
            ),
        );
        let with_meta = |meta: Value| {
            let mut body = call_with(
                "vault_search",
                json!({"_hq_agent_session": "as_forged", "_hq_client": "forged", "_hq_trace_id": "f"}),
            );
            body["params"]["_meta"] = meta;
            body
        };

        // First call: no handle sent, one is issued and the tool sees it.
        let first = rpc(&app, Some(FULL), with_meta(json!({}))).await;
        let handle = first["result"]["_meta"]["hq/agentSession"]
            .as_str()
            .expect("a handle is issued")
            .to_string();
        assert!(
            handle.starts_with("as_") && handle != "as_forged",
            "{first}"
        );
        let seen = result_of(&first);
        assert_eq!(
            seen["args"]["_hq_agent_session"],
            handle.as_str(),
            "{first}"
        );
        assert_eq!(
            seen["args"]["_hq_client"],
            Value::Null,
            "forged client dropped: {first}"
        );
        // A caller's own trace id is dropped; with none sent, HQ gives the call a fresh one so the
        // ledger rows of one call share it.
        let fresh = seen["args"]["_hq_trace_id"].as_str().unwrap_or_default();
        assert!(
            fresh.len() == 32 && fresh.bytes().all(|b| b.is_ascii_hexdigit()) && fresh != "f",
            "{first}"
        );

        // Second call echoes it, with a client and a trace: nothing new is issued.
        let second = rpc(
            &app,
            Some(FULL),
            with_meta(json!({
                "hq/agentSession": handle,
                "io.modelcontextprotocol/clientInfo": {"name": "gemini-cli", "version": "0.9.1"},
                "traceparent": "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01"
            })),
        )
        .await;
        assert!(second["result"]["_meta"].is_null(), "{second}");
        let seen = result_of(&second);
        assert_eq!(
            seen["args"]["_hq_agent_session"],
            handle.as_str(),
            "{second}"
        );
        assert_eq!(seen["args"]["_hq_client"], "gemini-cli/0.9.1", "{second}");
        assert_eq!(
            seen["args"]["_hq_trace_id"], "0af7651916cd43dd8448eb211c80319c",
            "{second}"
        );

        // Both calls are one session in the log.
        let sessions: Vec<String> = state
            .db
            .with_conn(|c| {
                let mut stmt = c.prepare("SELECT session_id FROM tool_usage ORDER BY id")?;
                Ok(stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<String>, _>>()?)
            })
            .unwrap();
        assert_eq!(sessions, [handle.clone(), handle]);
    }
}
