//! Which config keys a pack may default, and which it never may.

/// Dotted keys a pack may set under `defaults` (schema 1).
pub const DEFAULT_KEYS: &[&str] = &[
    "default_model",
    "chat_turn_timeout_secs",
    "mobile.data_saver",
    "governance.background_review",
];

/// A key whose first segment is one of these is never settable, even if the allowlist is widened.
pub const DENIED_ROOTS: &[&str] = &[
    "profile",
    "lite",
    "vault_path",
    "pack",
    "providers",
    "backends",
    "remote_mcp",
    "github_write",
    "skills",
    "self_update",
    "backup",
    "relay",
    "mcp_connector",
    "bridge",
    "agent_host",
    "companies",
    "http_referer",
    "searxng_url",
    "web_search_peer",
    "task_peer",
    "url",
    "local_only",
];

/// A first segment starting with one of these is denied (every `web_*` key).
pub const DENIED_ROOT_PREFIXES: &[&str] = &["web_"];

/// A key containing one of these anywhere is denied.
pub const DENIED_FRAGMENTS: &[&str] = &["api_key", "token", "secret", "password", "key_file"];

/// The only key under `governance` a pack may set.
const GOVERNANCE_ALLOWED: &str = "governance.background_review";

/// Whether a dotted key is on the deny list. Case-insensitive, so `Token` cannot slip past.
pub fn is_denied_default(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if DENIED_FRAGMENTS.iter().any(|f| lower.contains(f)) {
        return true;
    }
    let root = lower.split('.').next().unwrap_or("");
    if DENIED_ROOTS.contains(&root) || DENIED_ROOT_PREFIXES.iter().any(|p| root.starts_with(p)) {
        return true;
    }
    root == "governance" && lower != GOVERNANCE_ALLOWED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_never_meets_the_deny_list() {
        for key in DEFAULT_KEYS {
            assert!(!is_denied_default(key), "{key} is both allowed and denied");
        }
    }

    #[test]
    fn denial_is_case_insensitive_and_covers_governance() {
        assert!(is_denied_default("Governance.bash.sandbox"));
        assert!(is_denied_default("web_port"));
        assert!(is_denied_default("providers.x.API_KEY"));
        assert!(!is_denied_default("governance.background_review"));
    }
}
