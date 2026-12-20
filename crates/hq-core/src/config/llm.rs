use serde::{Deserialize, Serialize};

use super::default_true;

// ─── LLM Provider Configuration ─────────────────────────────

/// A configured LLM provider (loaded from config.yaml).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// Provider name (used for logging and routing).
    pub name: String,
    /// OpenAI-compatible API base URL.
    pub api_base: String,
    /// Environment variable that holds the API key.
    pub api_key_env: String,
    /// Models available from this provider.
    #[serde(default)]
    pub models: Vec<String>,
    /// Tier: 0=local (free), 1=free cloud, 2=paid.
    #[serde(default)]
    pub tier: u8,
    /// Whether this provider is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Budget configuration for LLM spending.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetConfig {
    /// Spending cap in USD for one unattended or tool-asked run. Unset (the default) means no
    /// dollar stop: the allowance of the lane the run draws on, the spending limits in Settings
    /// and `runaway_tokens` bound it instead. The owner typing in chat has none either way.
    #[serde(default)]
    pub session_cap_usd: Option<f64>,
    /// Tokens (input plus output, summed over every model call) one unattended or tool-asked run
    /// may use before it stops. A guard against a loop, not a budget: the default is far above any
    /// real job. 0 turns it off.
    #[serde(default = "default_runaway_tokens")]
    pub runaway_tokens: u64,
}

/// Twenty-five million tokens of traffic in one run. A long tool run re-sends its context on every
/// step, so a healthy 200-step job on a large context stays well under it.
pub const DEFAULT_RUNAWAY_TOKENS: u64 = 25_000_000;

fn default_runaway_tokens() -> u64 {
    DEFAULT_RUNAWAY_TOKENS
}

impl BudgetConfig {
    /// The token guard for one unattended or tool-asked run, or `None` when it is off.
    pub fn runaway_token_guard(&self) -> Option<u64> {
        (self.runaway_tokens > 0).then_some(self.runaway_tokens)
    }
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            session_cap_usd: None,
            runaway_tokens: default_runaway_tokens(),
        }
    }
}
