//! Who made an outside call: one actor id per caller, set by the transport and never by the caller.
//!
//! Every way in to the MCP gateway proves something different (an environment key, a paired
//! device's key, an agent's own `hqp_` key, a claude.ai grant, a launched helper's token). Each
//! gets an id of one shape, so a log row, a note's provenance or a task event can say which one it
//! was without parsing a free-text name. The kind is part of the id's prefix, so a grant, a key and
//! a helper can never collide, whatever a person names them. Ids are plain text on purpose: no
//! table to keep in step (`docs/security/AGENT_PRINCIPALS.md`).
//!
//! | Kind | Id | Proved by |
//! |------|----|-----------|
//! | `Env` | `env:full`, `env:notes`, `env:dev-open` ... | a key in HQ's environment |
//! | `OwnerDevice` | `owner@<12 hex of the peer id>` | a paired device's key |
//! | `AgentKey` | `pr_<name>` | an agent's own key (`hq principal add`) |
//! | `Grant` | `grant:<grant id>` | a claude.ai connector's access token |
//! | `Helper` | `helper:<session id>` | a launched helper's session token |

/// The argument the gateway sets on every call with the caller's actor id. A caller's own copy is
/// dropped first, like every `_hq_*` marker.
pub const ACTOR_ARG: &str = "_hq_actor";

/// The id of an agent's own key stays as `principals` made it, so nothing there is renamed.
const AGENT_KEY_PREFIX: &str = crate::principals::ID_PREFIX;
const ENV_PREFIX: &str = "env:";
const GRANT_PREFIX: &str = "grant:";
const HELPER_PREFIX: &str = "helper:";
const OWNER_DEVICE_PREFIX: &str = "owner@";
/// Characters of a paired device's peer id kept in its actor id: enough to tell devices apart,
/// short enough to read in a log.
const DEVICE_ID_CHARS: usize = 12;
/// A hand-typed id part longer than this is cut, so a long label cannot fill a log row.
const MAX_PART_CHARS: usize = 64;

/// What proved the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Env,
    OwnerDevice,
    AgentKey,
    Grant,
    Helper,
}

/// The key in HQ's environment a call came in on: `scope` is `full`, `spark`, `tasks`, `handoff`,
/// `notes` or `presence`, or `dev-open` for the loopback development switch.
pub fn env(scope: &str) -> String {
    format!("{ENV_PREFIX}{}", part(scope))
}

/// A paired device, from its bridge peer id.
pub fn owner_device(peer_id: &str) -> String {
    let short: String = part(peer_id).chars().take(DEVICE_ID_CHARS).collect();
    format!("{OWNER_DEVICE_PREFIX}{short}")
}

/// An agent's own key: the principal id as `principals` made it.
pub fn agent_key(principal_id: &str) -> String {
    if principal_id.starts_with(AGENT_KEY_PREFIX) {
        part(principal_id)
    } else {
        format!("{AGENT_KEY_PREFIX}{}", part(principal_id))
    }
}

/// A claude.ai connector grant, by its id (labels are for display and are not unique).
pub fn grant(grant_id: &str) -> String {
    format!("{GRANT_PREFIX}{}", part(grant_id))
}

/// A helper HQ launched, by its session id.
pub fn helper(session_id: &str) -> String {
    format!("{HELPER_PREFIX}{}", part(session_id))
}

/// What kind of caller an id names, or `None` for text that is not an actor id.
pub fn kind_of(id: &str) -> Option<Kind> {
    if id.starts_with(ENV_PREFIX) {
        Some(Kind::Env)
    } else if id.starts_with(OWNER_DEVICE_PREFIX) {
        Some(Kind::OwnerDevice)
    } else if id.starts_with(AGENT_KEY_PREFIX) {
        Some(Kind::AgentKey)
    } else if id.starts_with(GRANT_PREFIX) {
        Some(Kind::Grant)
    } else if id.starts_with(HELPER_PREFIX) {
        Some(Kind::Helper)
    } else {
        None
    }
}

/// Keep the characters an id may hold, so an id is safe in a log line, a path and a query.
fn part(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(MAX_PART_CHARS)
        .collect()
}

/// Set by the gateway on every call: the agent session handle, the client's name and version, and
/// the trace id. Recorded for the ledger, never trusted for authority; a caller's own copies of
/// these are dropped like every `_hq_*` marker.
pub const SESSION_ARG: &str = "_hq_agent_session";
pub const CLIENT_ARG: &str = "_hq_client";
pub const TRACE_ARG: &str = "_hq_trace_id";
/// Set by the MCP gateway on every call: it came over a connection, not from the owner's own
/// screens or chat. A caller's own copy is dropped first.
pub const MCP_ARG: &str = "_hq_mcp";

/// Where a client puts the handle HQ issued it, in a call's `_meta`, and where HQ hands one back.
pub const SESSION_META_KEY: &str = "hq/agentSession";
const CLIENT_INFO_META_KEY: &str = "io.modelcontextprotocol/clientInfo";
const TRACEPARENT_META_KEY: &str = "traceparent";
const SESSION_HANDLE_PREFIX: &str = "as_";
const MAX_CLIENT_CHARS: usize = 64;

/// What a call says about itself in `_meta`. The 2026-07-28 MCP spec has no protocol sessions, so
/// the agent session is a handle HQ issues and the client echoes; the client's name comes from
/// its `clientInfo`; a W3C `traceparent` supplies the trace id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// One agent's run, as a handle it echoes. Two sessions on one key are told apart by it.
    pub agent_session: Option<String>,
    /// `name/version` as the client wrote it, so self-reported.
    pub client: Option<String>,
    /// The 32 hex characters of a valid `traceparent`.
    pub trace_id: Option<String>,
    /// The 16 hex characters of the caller's own span in that `traceparent`, which a call's
    /// ledger row names as its parent.
    pub parent_span_id: Option<String>,
}

impl Origin {
    /// Read a call's `params._meta`. Anything malformed is left out, not an error.
    pub fn from_meta(meta: Option<&serde_json::Value>) -> Self {
        let Some(meta) = meta else {
            return Self::default();
        };
        let text = |key: &str| meta.get(key).and_then(serde_json::Value::as_str);
        let agent_session = text(SESSION_META_KEY).map(part).filter(|h| {
            h.starts_with(SESSION_HANDLE_PREFIX) && h.len() > SESSION_HANDLE_PREFIX.len()
        });
        let client = meta.get(CLIENT_INFO_META_KEY).and_then(|info| {
            let name: String = client_text(info.get("name")?.as_str()?);
            let version = info
                .get("version")
                .and_then(serde_json::Value::as_str)
                .map(client_text)
                .unwrap_or_default();
            match (name.is_empty(), version.is_empty()) {
                (true, _) => None,
                (false, true) => Some(name),
                (false, false) => Some(format!("{name}/{version}")),
            }
        });
        let traceparent = text(TRACEPARENT_META_KEY).and_then(trace_ids_of);
        Self {
            agent_session,
            client,
            trace_id: traceparent.as_ref().map(|(t, _)| t.clone()),
            parent_span_id: traceparent.map(|(_, s)| s),
        }
    }

    /// A fresh handle for a client that sent none.
    pub fn issue_handle() -> String {
        format!("{SESSION_HANDLE_PREFIX}{}", uuid::Uuid::new_v4().simple())
    }
}

/// A client's name or version: plain printable characters, cut short.
fn client_text(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ' | '+'))
        .take(MAX_CLIENT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The trace id and span id of a W3C `traceparent` (`00-<32 hex>-<16 hex>-<2 hex>`), lower-cased,
/// or `None` when the text is not one or the trace id is all zeros.
fn trace_ids_of(traceparent: &str) -> Option<(String, String)> {
    let mut fields = traceparent.trim().split('-');
    let (version, trace, span, flags) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    let valid = hex(version, 2)
        && hex(trace, 32)
        && hex(span, 16)
        && hex(flags, 2)
        && fields.next().is_none()
        && trace.bytes().any(|b| b != b'0');
    valid.then(|| (trace.to_ascii_lowercase(), span.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_in_has_its_own_shape_and_kind() {
        assert_eq!(env("full"), "env:full");
        assert_eq!(kind_of(&env("dev-open")), Some(Kind::Env));
        assert_eq!(owner_device("aabbccddeeff00112233"), "owner@aabbccddeeff");
        assert_eq!(
            kind_of(&owner_device("aabbccddeeff00112233")),
            Some(Kind::OwnerDevice)
        );
        assert_eq!(agent_key("pr_codex-laptop"), "pr_codex-laptop");
        assert_eq!(kind_of("pr_codex-laptop"), Some(Kind::AgentKey));
        assert_eq!(grant("gr-17"), "grant:gr-17");
        assert_eq!(kind_of(&grant("gr-17")), Some(Kind::Grant));
        assert_eq!(helper("hs-agent"), "helper:hs-agent");
        assert_eq!(kind_of(&helper("hs-agent")), Some(Kind::Helper));
        assert_eq!(kind_of("claude"), None);
    }

    /// A label a person chose, or text a client sent, can never read as another kind of caller.
    #[test]
    fn a_typed_name_cannot_pose_as_another_kind() {
        // Colons and `@` are dropped from every part, so a part cannot carry a prefix of its own.
        assert_eq!(grant("env:full"), "grant:envfull");
        assert_eq!(kind_of(&grant("pr_codex")), Some(Kind::Grant));
        assert_eq!(helper("owner@aabbccddeeff"), "helper:owneraabbccddeeff");
        assert_eq!(kind_of(&helper("grant:x")), Some(Kind::Helper));
        // An agent key is always `pr_` plus a clean name.
        assert_eq!(agent_key("codex laptop!"), "pr_codexlaptop");
    }

    #[test]
    fn a_calls_meta_gives_its_session_client_and_trace() {
        use serde_json::json;
        let meta = json!({
            "hq/agentSession": "as_0123abcd",
            "io.modelcontextprotocol/clientInfo": {"name": "gemini-cli", "version": "0.9.1"},
            "traceparent": "00-0AF7651916CD43DD8448EB211C80319C-b7ad6b7169203331-01"
        });
        let o = Origin::from_meta(Some(&meta));
        assert_eq!(o.agent_session.as_deref(), Some("as_0123abcd"));
        assert_eq!(o.client.as_deref(), Some("gemini-cli/0.9.1"));
        assert_eq!(
            o.trace_id.as_deref(),
            Some("0af7651916cd43dd8448eb211c80319c")
        );
        assert_eq!(Origin::from_meta(None), Origin::default());
    }

    /// Whatever a client puts in `_meta` is cleaned or dropped, never trusted.
    #[test]
    fn a_bad_meta_is_cleaned_or_dropped() {
        use serde_json::json;
        let meta = json!({
            "hq/agentSession": "owner@forged",
            "io.modelcontextprotocol/clientInfo": {"name": "x\n<script>", "version": 7},
            "traceparent": "00-00000000000000000000000000000000-b7ad6b7169203331-01"
        });
        let o = Origin::from_meta(Some(&meta));
        assert_eq!(o.agent_session, None, "a handle always starts as_");
        assert_eq!(o.client.as_deref(), Some("xscript"));
        assert_eq!(o.trace_id, None, "an all-zero trace id is not one");
        for bad in [
            "",
            "00-abc",
            "zz-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
        ] {
            assert_eq!(trace_ids_of(bad), None, "{bad}");
        }
        assert!(Origin::issue_handle().starts_with("as_"));
        assert_ne!(Origin::issue_handle(), Origin::issue_handle());
    }

    #[test]
    fn a_long_part_is_cut() {
        let long = "a".repeat(500);
        assert_eq!(helper(&long).len(), "helper:".len() + MAX_PART_CHARS);
    }
}
