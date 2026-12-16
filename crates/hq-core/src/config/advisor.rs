use serde::{Deserialize, Serialize};

/// The `hq_advise` tool: the main agent asks a model from a different family for a second opinion
/// on a plan or a claim. Every limit here is enforced in code, not in the prompt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvisorConfig {
    /// Offer `hq_advise` to the main agent. Off by default: the tool sends text to another
    /// provider, which the owner opts into like any other outward-facing feature.
    #[serde(default)]
    pub enabled: bool,

    /// Backends `hq_advise` may call, by name from `backends:`. Empty means any enabled backend in
    /// the configured chain. List names here to keep the advisor off a metered or third-party
    /// backend. A backend that runs the turn is still never asked as its own advisor.
    #[serde(default)]
    pub allowed_backends: Vec<String>,

    /// Most advisor calls one agent turn may make; the next one is refused.
    #[serde(default = "default_max_calls_per_turn")]
    pub max_calls_per_turn: u8,

    /// Most characters of `question + context + my_take` sent to the advisor. Longer text is cut
    /// down to fit, longest fields first. A value below [`MIN_INPUT_CHARS`] is read as that
    /// minimum (and logged), so a typo cannot starve the advisor of the question.
    #[serde(default = "default_max_input_chars")]
    pub max_input_chars: usize,

    /// Dollars the advisor may spend per UTC day: the usage ledger (origin `advisor`) plus what
    /// this process has spent or has in flight and not yet written there. A call whose worst-case
    /// price would pass the cap is not made, and a metered model with no known price is never
    /// used under a cap. Backends that cost nothing per call (local or flat-rate) stay available;
    /// the call is declined when there is none. `None` sets no cap.
    #[serde(default)]
    pub daily_budget_usd: Option<f64>,
}

/// The least `max_input_chars` is ever read as.
pub const MIN_INPUT_CHARS: usize = 100;

fn default_max_calls_per_turn() -> u8 {
    2
}

fn default_max_input_chars() -> usize {
    10_000
}

impl Default for AdvisorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_backends: Vec::new(),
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
    fn defaults_are_off_with_two_calls_and_no_dollar_cap() {
        let cfg: AdvisorConfig = serde_yaml::from_str("{}").unwrap();
        assert!(!cfg.enabled);
        assert!(cfg.allowed_backends.is_empty());
        assert_eq!(cfg.max_calls_per_turn, 2);
        assert_eq!(cfg.max_input_chars, 10_000);
        assert_eq!(cfg.daily_budget_usd, None);
    }

    #[test]
    fn every_limit_can_be_set() {
        let cfg: AdvisorConfig = serde_yaml::from_str(
            "enabled: true\nallowed_backends: [local, alt]\nmax_calls_per_turn: 1\nmax_input_chars: 500\ndaily_budget_usd: 0.25",
        )
        .unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.allowed_backends, ["local", "alt"]);
        assert_eq!(cfg.max_calls_per_turn, 1);
        assert_eq!(cfg.max_input_chars, 500);
        assert_eq!(cfg.daily_budget_usd, Some(0.25));
    }
}
