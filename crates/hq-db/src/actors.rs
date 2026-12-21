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
    fn a_long_part_is_cut() {
        let long = "a".repeat(500);
        assert_eq!(helper(&long).len(), "helper:".len() + MAX_PART_CHARS);
    }
}
