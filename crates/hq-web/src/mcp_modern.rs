//! The 2026-07-28 MCP protocol on `/mcp`, served beside the older ones.
//!
//! A request says which it speaks: the current protocol carries its version in `params._meta` and
//! mirrors it, the method and the tool name in headers; an older one opens with `initialize`.
//! Nothing is kept between requests either way.

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use serde_json::{Value, json};

/// The stateless protocol version.
pub(crate) const CURRENT: &str = "2026-07-28";
/// Protocol versions that open with `initialize`, newest first. A client asking for one of these
/// gets it back; any other request gets the newest.
pub(crate) const OLDER_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// The extension a client declares to take a task for an answer.
pub(crate) const TASKS_EXTENSION: &str = "io.modelcontextprotocol/tasks";

const VERSION_HEADER: &str = "mcp-protocol-version";
const METHOD_HEADER: &str = "mcp-method";
const NAME_HEADER: &str = "mcp-name";
const VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO_META: &str = "io.modelcontextprotocol/serverInfo";
/// How long a client may keep the tool list and the discovery answer.
const CACHE_TTL_MS: u64 = 300_000;

const HEADER_MISMATCH: i64 = -32020;
const MISSING_CAPABILITY: i64 = -32021;
const UNSUPPORTED_VERSION: i64 = -32022;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// A JSON-RPC answer and the HTTP status it goes out with.
pub(crate) struct Reply {
    pub status: StatusCode,
    pub body: Json<Value>,
}

impl From<Json<Value>> for Reply {
    fn from(body: Json<Value>) -> Self {
        Self {
            status: StatusCode::OK,
            body,
        }
    }
}

/// Which protocol one request speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Era {
    Older,
    Current {
        /// The client takes a task for an answer to this request.
        tasks: bool,
    },
}

fn refusal(id: &Value, code: i64, message: &str, data: Option<Value>) -> Reply {
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    Reply {
        status: StatusCode::BAD_REQUEST,
        body: Json(json!({"jsonrpc": "2.0", "id": id, "error": error})),
    }
}

fn supported() -> Vec<&'static str> {
    std::iter::once(CURRENT)
        .chain(OLDER_VERSIONS.iter().copied())
        .collect()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

/// A header value as sent, or decoded from the `=?base64?..?=` form used for names that are not
/// plain header text.
fn decoded(value: &str) -> Option<String> {
    let Some(packed) = value
        .strip_prefix("=?base64?")
        .and_then(|v| v.strip_suffix("?="))
    else {
        return Some(value.to_string());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(packed)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// Which protocol the request speaks, or the refusal for one that does not hold together.
/// `older_only` answers everything as HQ did before 2026-07-28.
pub(crate) fn era(headers: &HeaderMap, body: &Value, older_only: bool) -> Result<Era, Reply> {
    let method = body["method"].as_str().unwrap_or_default();
    // `initialize` negotiates its own version in its params.
    if older_only || method == "initialize" {
        return Ok(Era::Older);
    }
    let id = &body["id"];
    let is_request = body.get("id").is_some();
    let meta = &body["params"]["_meta"];
    let asked = meta[VERSION_META].as_str();
    let sent = header(headers, VERSION_HEADER);
    let unsupported = |version: &str| {
        refusal(
            id,
            UNSUPPORTED_VERSION,
            "Unsupported protocol version",
            Some(json!({"supported": supported(), "requested": version})),
        )
    };
    if asked != Some(CURRENT) {
        if let Some(version) = asked.filter(|v| !OLDER_VERSIONS.contains(v)) {
            return Err(unsupported(version));
        }
        return match sent {
            Some(CURRENT) if is_request => Err(refusal(
                id,
                INVALID_PARAMS,
                "params._meta needs the protocol version and client capabilities",
                None,
            )),
            Some(CURRENT) => Ok(Era::Older),
            Some(version) if !OLDER_VERSIONS.contains(&version) => Err(unsupported(version)),
            _ => Ok(Era::Older),
        };
    }
    // A notification gets no answer, so there is nothing to check it for.
    if !is_request {
        return Ok(Era::Current { tasks: false });
    }
    let mismatch = |what: &str| {
        refusal(
            id,
            HEADER_MISMATCH,
            &format!("Header mismatch: {what} does not match the request body"),
            None,
        )
    };
    if sent != Some(CURRENT) {
        return Err(mismatch("MCP-Protocol-Version"));
    }
    if header(headers, METHOD_HEADER) != Some(method) {
        return Err(mismatch("Mcp-Method"));
    }
    let named = match method {
        "tools/call" => body["params"]["name"].as_str(),
        "resources/read" => body["params"]["uri"].as_str(),
        "tasks/get" | "tasks/update" | "tasks/cancel" => body["params"]["taskId"].as_str(),
        _ => None,
    };
    if let Some(named) = named
        && header(headers, NAME_HEADER).and_then(decoded).as_deref() != Some(named)
    {
        return Err(mismatch("Mcp-Name"));
    }
    let capabilities = &meta[CAPABILITIES_META];
    if !capabilities.is_object() {
        return Err(refusal(
            id,
            INVALID_PARAMS,
            "params._meta needs the client capabilities",
            None,
        ));
    }
    Ok(Era::Current {
        tasks: capabilities["extensions"][TASKS_EXTENSION].is_object(),
    })
}

/// The refusal for a task request from a client that did not say it takes tasks.
pub(crate) fn tasks_not_declared(id: &Value) -> Reply {
    refusal(
        id,
        MISSING_CAPABILITY,
        "This request needs the tasks extension",
        Some(json!({"requiredCapabilities": {"extensions": {TASKS_EXTENSION: {}}}})),
    )
}

/// The `server/discover` result, before [`finish`] adds what every result carries.
pub(crate) fn discover_result(instructions: Option<String>, tasks: bool) -> Value {
    let mut capabilities = json!({"tools": {}, "resources": {}});
    if tasks {
        capabilities["extensions"] = json!({TASKS_EXTENSION: {}});
    }
    let mut result = json!({"supportedVersions": supported(), "capabilities": capabilities});
    if let Some(instructions) = instructions {
        result["instructions"] = instructions.into();
    }
    result
}

/// An answer in the current protocol: every result says its type and who served it, the lists say
/// how long they keep, and an unknown method is a 404.
pub(crate) fn finish(method: &str, mut body: Json<Value>) -> Reply {
    let status = match body.0["error"]["code"].as_i64() {
        Some(METHOD_NOT_FOUND) => StatusCode::NOT_FOUND,
        Some(MISSING_CAPABILITY) => StatusCode::BAD_REQUEST,
        _ => StatusCode::OK,
    };
    if let Some(result) = body.0.get_mut("result").and_then(Value::as_object_mut) {
        if result.get("resultType").is_none_or(Value::is_null) {
            result.insert("resultType".into(), json!("complete"));
        }
        if matches!(
            method,
            "server/discover"
                | "tools/list"
                | "resources/list"
                | "resources/read"
                | "resources/templates/list"
        ) {
            result.insert("ttlMs".into(), json!(CACHE_TTL_MS));
            // What is listed depends on the caller's key.
            result.insert("cacheScope".into(), json!("private"));
        }
        let meta = result.entry("_meta").or_insert_with(|| json!({}));
        if let Some(meta) = meta.as_object_mut() {
            meta.insert(
                SERVER_INFO_META.into(),
                json!({"name": "agent-hq", "version": env!("CARGO_PKG_VERSION")}),
            );
        }
    }
    Reply { status, body }
}

#[cfg(test)]
mod tests;
