use serde::{Deserialize, Serialize};

/// The `hq_advise` tool: the main agent asks a model from a different family for a second opinion
/// on a plan or a claim. Every limit here is enforced in code, not in the prompt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvisorConfig {
    /// Offer `hq_advise` to the main agent.
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    /// Most advisor calls one agent turn may make; the next one is refused.
    #[serde(default = "default_max_calls_per_turn")]
    pub max_calls_per_turn: u8,

    /// Most characters of `question + context + my_take` sent to the advisor. Longer text is cut
    /// down to fit, longest fields first.
    #[serde(default = "default_max_input_chars")]
    pub max_input_chars: usize,

    /// Dollars the advisor may spend per UTC day, read from the usage ledger (origin `advisor`).
    /// Once reached, only backends that cost nothing per call (local or flat-rate) are used, and
    /// the call is declined when there is none. `None` sets no cap.
    #[serde(default)]
    pub daily_budget_usd: Option<f64>,
}

fn default_enabled() -> bool {
    true
}

fn default_max_calls_per_turn() -> u8 {
    2
}

fn default_max_input_chars() -> usize {
    10_000
}

impl Default for AdvisorConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            max_calls_per_turn: default_max_calls_per_turn(),
            max_input_chars: default_max_input_chars(),
            daily_budget_usd: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_on_with_two_calls_and_no_dollar_cap() {
        let cfg: AdvisorConfig = serde_yaml::from_str("{}").unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.max_calls_per_turn, 2);
        assert_eq!(cfg.max_input_chars, 10_000);
        assert_eq!(cfg.daily_budget_usd, None);
    }

    #[test]
    fn every_limit_can_be_set() {
        let cfg: AdvisorConfig = serde_yaml::from_str(
            "enabled: false\nmax_calls_per_turn: 1\nmax_input_chars: 500\ndaily_budget_usd: 0.25",
        )
        .unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.max_calls_per_turn, 1);
        assert_eq!(cfg.max_input_chars, 500);
        assert_eq!(cfg.daily_budget_usd, Some(0.25));
    }
}
