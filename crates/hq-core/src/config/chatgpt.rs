//! The ChatGPT plan's settings, and which backends a turn may use.
//!
//! OpenAI's terms let an app use someone's plan for work they did not just ask for only when they
//! agreed to that, so the owner says so when they connect and can take it back. With it off, the
//! plan answers only turns somebody is waiting on.

use serde::{Deserialize, Serialize};

use super::{BackendKind, BackendsConfig, HqConfig, default_true};

/// Sign-in files HQ keeps beside `config.yaml` (the ChatGPT plan's and Copilot's). They hold
/// tokens, so every sandbox and file rule walls them off with the config.
pub const SIGN_IN_FILES: &[&str] = &["chatgpt-plan.json", "copilot-token"];

/// Whether a file beside the config is one of [`SIGN_IN_FILES`], a copy of one, or the temporary
/// file it is written through.
pub fn is_sign_in_file_name(name: &str) -> bool {
    SIGN_IN_FILES.iter().any(|f| name.contains(f))
}

/// Whether a file beside the config holds keys or tokens: an env file or a sign-in file.
pub fn holds_secrets_beside_config(name: &str) -> bool {
    name.ends_with(".env") || is_sign_in_file_name(name)
}

/// `chatgpt:` in `config.yaml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatgptConfig {
    /// Also use the plan for work HQ does on its own: routines, tidy-ups, briefs, titles.
    #[serde(default = "default_true")]
    pub background: bool,
}

impl Default for ChatgptConfig {
    fn default() -> Self {
        Self { background: true }
    }
}

/// Whether the backend chain holds an enabled ChatGPT plan.
pub fn chatgpt_active(config: &HqConfig) -> bool {
    config
        .backends
        .backends
        .iter()
        .any(|b| b.enabled && b.kind == BackendKind::ChatgptPlan)
}

impl HqConfig {
    /// Whether work nobody is waiting on has to stay off the ChatGPT plan.
    pub fn plan_kept_from_unattended(&self, unattended: bool) -> bool {
        unattended && !self.chatgpt.background && chatgpt_active(self)
    }

    /// The backends for a turn: [`Self::backends_in_force`], without the ChatGPT plan when nobody
    /// is waiting and the owner did not agree to background use. The first backend left answers
    /// when the plan was the primary.
    pub fn backends_for(&self, unattended: bool) -> BackendsConfig {
        let mut backends = self.backends_in_force();
        if !self.plan_kept_from_unattended(unattended) {
            return backends;
        }
        backends
            .backends
            .retain(|b| b.kind != BackendKind::ChatgptPlan);
        let has = |name: &str| {
            backends
                .backends
                .iter()
                .any(|b| b.name == name && b.enabled)
        };
        let primary = if has(&backends.primary) {
            backends.primary.clone()
        } else {
            backends
                .fallbacks
                .iter()
                .find(|n| has(n))
                .cloned()
                .or_else(|| {
                    backends
                        .backends
                        .iter()
                        .find(|b| b.enabled)
                        .map(|b| b.name.clone())
                })
                .unwrap_or_default()
        };
        backends.fallbacks.retain(|n| *n != primary && has(n));
        if !has(&backends.background) {
            backends.background.clear();
        }
        backends.primary = primary;
        backends
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(background: bool) -> HqConfig {
        let yaml = String::from(
            "primary: plan\nfallbacks: [other]\nbackends:\n  - name: plan\n    kind: chatgpt-plan\n    \
             model: gpt-6-luna\n    endpoint: https://example.com/v1\n  - name: other\n    \
             kind: openrouter\n    model: x/y\n",
        );
        HqConfig {
            backends: serde_yaml::from_str(&yaml).unwrap(),
            chatgpt: ChatgptConfig { background },
            ..HqConfig::default()
        }
    }

    #[test]
    fn a_plan_answers_from_openai_whatever_the_file_says() {
        let config = config(true);
        assert_eq!(
            config.backends.backends[0].resolved_endpoint().as_deref(),
            Some("https://api.openai.com/v1")
        );
    }

    #[test]
    fn without_agreement_unattended_work_skips_the_plan() {
        let config = config(false);
        let unattended = config.backends_for(true);
        assert_eq!(unattended.primary, "other");
        assert!(unattended.fallbacks.is_empty());
        assert_eq!(unattended.backends.len(), 1);
        assert_eq!(config.backends_for(false).primary, "plan");
    }

    #[test]
    fn with_agreement_every_turn_may_use_it() {
        assert_eq!(config(true).backends_for(true).primary, "plan");
        assert!(ChatgptConfig::default().background);
    }
}
