//! The backend chain as the relays show and switch it (`/model`, `/backend`).

use hq_core::config::HqConfig;

/// One entry in the resolved backend chain, for display + switching.
pub struct BackendInfo {
    pub name: String,
    pub kind: String,
    pub model: Option<String>,
    pub is_primary: bool,
}

/// The ordered chain (primary first, then fallbacks) as display records.
/// Unknown names referenced by the chain are included but flagged with no kind.
pub fn chain_listing(config: &HqConfig) -> Vec<BackendInfo> {
    // The configured chain, which `/model` changes; a lent model is shown by the session info.
    config
        .backends
        .chain_order()
        .into_iter()
        .map(|name| {
            let entry = config.backends.backend(&name);
            BackendInfo {
                is_primary: name == config.backends.primary,
                kind: entry
                    .map(|e| format!("{:?}", e.kind))
                    .unwrap_or_else(|| "unknown".to_string()),
                model: entry.and_then(|e| e.model.clone()),
                name,
            }
        })
        .collect()
}

/// Render the backend chain as a `header` line followed by one marked line
/// per entry (◆ primary, ◦ fallback). Shared by `/backend` and `/model`'s
/// bare-listing forms so both surfaces agree on what "the model list" is.
pub fn render_chain_listing(config: &HqConfig, header: &str) -> String {
    let mut lines = vec![header.to_string()];
    for info in chain_listing(config) {
        let marker = if info.is_primary { "◆" } else { "◦" };
        let model = info.model.unwrap_or_else(|| "(default)".to_string());
        lines.push(format!("{marker} `{}` — {model}", info.name));
    }
    lines.join("\n")
}

pub use hq_core::config::model_switch::{ModelResolution, resolve_model_arg, set_primary_backend};

/// Resolve the model a fresh session will actually start on.
///
/// Thin re-export of [`hq_core::config::resolve_session_model`], the shared
/// resolver also used by hq-agent's `SessionConfig` construction, so both
/// surfaces agree on what a session actually runs on. Order: chain primary
/// model → explicit `relay.model` override → `default_model`.
pub fn resolve_session_model(config: &HqConfig) -> String {
    hq_core::config::resolve_session_model(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::{BackendEntry, BackendKind, BackendsConfig};

    fn config_with_chain() -> HqConfig {
        let backends = BackendsConfig {
            primary: "copilot".to_string(),
            fallbacks: vec!["kimi".to_string(), "deepseek".to_string()],
            backends: vec![
                BackendEntry {
                    name: "copilot".to_string(),
                    kind: BackendKind::GithubCopilotCli,
                    endpoint: None,
                    credential_env: None,
                    model: Some("claude-sonnet-5".to_string()),
                    effort: None,
                    wire: Default::default(),
                    enabled: true,
                    unix_socket: None,
                    prompted_tools: false,
                },
                BackendEntry {
                    name: "kimi".to_string(),
                    kind: BackendKind::KimiCode,
                    endpoint: None,
                    credential_env: None,
                    model: Some("k3-256k".to_string()),
                    effort: None,
                    wire: Default::default(),
                    enabled: true,
                    unix_socket: None,
                    prompted_tools: false,
                },
                BackendEntry {
                    name: "deepseek".to_string(),
                    kind: BackendKind::OpenaiCompatible,
                    endpoint: Some("https://api.deepseek.com/v1".to_string()),
                    credential_env: Some("DEEPSEEK_API_KEY".to_string()),
                    model: Some("deepseek-v4-pro".to_string()),
                    effort: None,
                    wire: Default::default(),
                    enabled: true,
                    unix_socket: None,
                    prompted_tools: false,
                },
            ],
            ..Default::default()
        };
        HqConfig {
            backends,
            ..Default::default()
        }
    }

    #[test]
    fn chain_listing_marks_primary() {
        let cfg = config_with_chain();
        let listing = chain_listing(&cfg);
        assert_eq!(listing.len(), 3);
        assert!(listing[0].is_primary);
        assert_eq!(listing[0].name, "copilot");
        assert!(!listing[1].is_primary);
        assert_eq!(listing[1].model.as_deref(), Some("k3-256k"));
    }

    #[test]
    fn chain_primary_model_wins_over_default() {
        let mut cfg = config_with_chain();
        cfg.default_model = "k3-256k".to_string();
        // The chain primary (copilot → claude-sonnet-5) must lead, not the
        // stale legacy default.
        assert_eq!(resolve_session_model(&cfg), "claude-sonnet-5");
    }

    #[test]
    fn relay_alias_and_empty_fall_through_to_default_when_no_chain() {
        let mut cfg = HqConfig {
            default_model: "k3-256k".to_string(),
            ..Default::default()
        };
        cfg.relay.model = Some("relay".to_string()); // routing alias, not a model
        assert_eq!(resolve_session_model(&cfg), "k3-256k");
        cfg.relay.model = Some("k3".to_string()); // real override wins
        assert_eq!(resolve_session_model(&cfg), "k3");
    }

    #[test]
    fn resolve_model_arg_matches_backend_name() {
        let cfg = config_with_chain();
        match resolve_model_arg(&cfg.backends, "deepseek") {
            ModelResolution::Backend(name) => assert_eq!(name, "deepseek"),
            ModelResolution::NoMatch(_) => panic!("expected a backend match"),
        }
    }

    #[test]
    fn resolve_model_arg_matches_model_string_case_insensitive() {
        let cfg = config_with_chain();
        match resolve_model_arg(&cfg.backends, "DEEPSEEK-V4-PRO") {
            ModelResolution::Backend(name) => assert_eq!(name, "deepseek"),
            ModelResolution::NoMatch(_) => panic!("expected a backend match"),
        }
    }

    #[test]
    fn resolve_model_arg_reports_no_match() {
        let cfg = config_with_chain();
        match resolve_model_arg(&cfg.backends, "unknown-model") {
            ModelResolution::NoMatch(raw) => assert_eq!(raw, "unknown-model"),
            ModelResolution::Backend(_) => panic!("expected no match"),
        }
    }

    #[test]
    fn render_chain_listing_marks_primary_and_lists_models() {
        let cfg = config_with_chain();
        let out = render_chain_listing(&cfg, "**Available models:**");
        assert!(out.contains("**Available models:**"));
        assert!(out.contains("◆ `copilot` — claude-sonnet-5"));
        assert!(out.contains("◦ `kimi` — k3-256k"));
        assert!(out.contains("◦ `deepseek` — deepseek-v4-pro"));
    }
}
