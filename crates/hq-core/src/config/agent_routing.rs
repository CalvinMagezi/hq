//! Which coding agent HQ starts when the caller does not name one (`agent_host.routing`).
//!
//! A chat or a session that omits `harness` (or passes `auto`) gets the first agent in the
//! owner's list for the work's purpose that is installed, not at its quota line and not at its
//! live cap. Naming a harness always wins. The lists are ordered preferences, not promises about
//! what each vendor is good at: the owner knows their own subscriptions and sets them.

use serde::{Deserialize, Serialize};

/// Agents tried for code work, best first, when the owner lists none.
const DEFAULT_CODE: &[&str] = &[
    "claude-code",
    "codex",
    "cursor",
    "opencode",
    "github-copilot",
    "antigravity",
    "pi",
];

/// Agents tried for reading, searching, review and monitoring when the owner lists none: the
/// lighter lanes first, so the lane that writes code is not also the one that reads for hours.
const DEFAULT_LIGHT: &[&str] = &[
    "pi",
    "antigravity",
    "opencode",
    "github-copilot",
    "cursor",
    "codex",
    "claude-code",
];

/// Lane order per purpose. An empty list means the built-in order for that purpose.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingConfig {
    /// `purpose: code`.
    #[serde(default)]
    pub code: Vec<String>,
    /// `purpose: research`.
    #[serde(default)]
    pub research: Vec<String>,
    /// `purpose: review`. A reviewer also avoids the agents whose work it reviews when it can.
    #[serde(default)]
    pub review: Vec<String>,
    /// `purpose: monitor` and `purpose: general`.
    #[serde(default)]
    pub general: Vec<String>,
    /// Running sessions of one agent after which the next agent in the list is preferred, so a
    /// fan-out spreads over the fleet instead of piling onto the first lane. 0 never spreads.
    /// Default 3, clamped to 0..=50.
    #[serde(default = "default_spread_after")]
    pub spread_after: u32,
}

fn default_spread_after() -> u32 {
    3
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            code: Vec::new(),
            research: Vec::new(),
            review: Vec::new(),
            general: Vec::new(),
            spread_after: default_spread_after(),
        }
    }
}

impl RoutingConfig {
    /// The agents to try for `purpose` (`code`, `research`, `review`, `monitor`, `general`), in
    /// order, without repeats.
    pub fn order_for(&self, purpose: &str) -> Vec<String> {
        let (own, builtin) = match purpose {
            "code" => (&self.code, DEFAULT_CODE),
            "research" => (&self.research, DEFAULT_LIGHT),
            "review" => (&self.review, DEFAULT_LIGHT),
            _ => (&self.general, DEFAULT_LIGHT),
        };
        let listed: Vec<String> = own
            .iter()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        let mut names = if listed.is_empty() {
            builtin.iter().map(|s| s.to_string()).collect()
        } else {
            listed
        };
        let mut seen = std::collections::HashSet::new();
        names.retain(|n| seen.insert(n.clone()));
        names
    }

    /// Whether the owner listed no agents for `purpose`, so the built-in order (a guess, not a
    /// choice) is the one in use.
    pub fn is_built_in(&self, purpose: &str) -> bool {
        let own = match purpose {
            "code" => &self.code,
            "research" => &self.research,
            "review" => &self.review,
            _ => &self.general,
        };
        own.iter().all(|n| n.trim().is_empty())
    }

    pub fn spread(&self) -> usize {
        self.spread_after.min(50) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_lists_use_the_built_in_order_and_listed_ones_win() {
        let cfg: RoutingConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.order_for("code")[0], "claude-code");
        assert_eq!(cfg.order_for("research")[0], "pi");
        assert_eq!(cfg.spread(), 3);
        let own: RoutingConfig =
            serde_yaml::from_str("code: [codex, ' ', codex, pi]\nspread_after: 900").unwrap();
        assert_eq!(own.order_for("code"), ["codex", "pi"]);
        assert_eq!(own.spread(), 50);
        assert_eq!(own.order_for("review")[0], "pi");
        assert!(!own.is_built_in("code"));
        assert!(own.is_built_in("research"));
        assert!(RoutingConfig::default().is_built_in("general"));
    }
}
