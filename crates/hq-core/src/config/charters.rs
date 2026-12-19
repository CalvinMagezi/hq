use serde::{Deserialize, Serialize};

use crate::charter::{
    DEFAULT_HELPERS, DEFAULT_HOURS, DEFAULT_NO_PROGRESS_TURNS, DEFAULT_OWNER_RESERVE_PERCENT,
    MAX_RESERVE_PERCENT,
};

/// Charters: one yes for a piece of work (`docs/security/CHARTERS.md`). These are the defaults a
/// charter takes when the owner's words name none. Nothing here is a spending governor: limits
/// follow each lane's allowance (`allowance`), and turns have no cap.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartersConfig {
    /// How long a charter lasts when it names no end time, in hours (at most 72).
    #[serde(default = "default_hours")]
    pub default_hours: i64,
    /// Where an overnight charter ends, `HH:MM` in the owner's time zone.
    #[serde(default = "default_overnight_until")]
    pub overnight_until: String,
    /// A soft guide for helpers at once, for the machine's memory, disk and battery.
    #[serde(default = "default_helpers")]
    pub helpers_at_once: i64,
    /// Turns in a row that leave the progress fields unchanged before HQ stops continuing.
    #[serde(default = "default_no_progress")]
    pub no_progress_turns: i64,
    #[serde(default)]
    pub allowance: AllowanceConfig,
}

/// How a charter spends each lane's allowance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllowanceConfig {
    /// Share of each weekly or monthly window kept for the owner's own work, in percent.
    #[serde(default = "default_reserve")]
    pub owner_reserve_percent: f64,
    /// `warn`: a budget window is paced so its projected use at the reset stays under
    /// `quota.warn_percent` minus the reserve. `block`: only `quota.block_percent` limits it.
    #[serde(default)]
    pub pace_to: PaceTo,
    /// Dollars of metered use (API keys) after which HQ moves back to subscription lanes. `None`
    /// (the default): metered lanes are only the last fallback, and the owner is told.
    #[serde(default)]
    pub metered_soft_usd: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaceTo {
    #[default]
    Warn,
    Block,
}

fn default_hours() -> i64 {
    DEFAULT_HOURS
}
fn default_overnight_until() -> String {
    "07:00".to_string()
}
fn default_helpers() -> i64 {
    DEFAULT_HELPERS
}
fn default_no_progress() -> i64 {
    DEFAULT_NO_PROGRESS_TURNS
}
fn default_reserve() -> f64 {
    DEFAULT_OWNER_RESERVE_PERCENT
}

impl Default for AllowanceConfig {
    fn default() -> Self {
        Self {
            owner_reserve_percent: default_reserve(),
            pace_to: PaceTo::default(),
            metered_soft_usd: None,
        }
    }
}

impl Default for ChartersConfig {
    fn default() -> Self {
        Self {
            default_hours: default_hours(),
            overnight_until: default_overnight_until(),
            helpers_at_once: default_helpers(),
            no_progress_turns: default_no_progress(),
            allowance: AllowanceConfig::default(),
        }
    }
}

impl AllowanceConfig {
    /// The reserve after its limits (0 to 50 percent).
    pub fn reserve(&self) -> f64 {
        if self.owner_reserve_percent.is_finite() {
            self.owner_reserve_percent.clamp(0.0, MAX_RESERVE_PERCENT)
        } else {
            DEFAULT_OWNER_RESERVE_PERCENT
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_briefs_and_there_is_no_dollar_cap() {
        let c = ChartersConfig::default();
        assert_eq!(
            (c.default_hours, c.helpers_at_once, c.no_progress_turns),
            (8, 3, 3)
        );
        assert_eq!(c.overnight_until, "07:00");
        assert_eq!(c.allowance.reserve(), 15.0);
        assert_eq!(c.allowance.pace_to, PaceTo::Warn);
        assert_eq!(c.allowance.metered_soft_usd, None);
    }

    #[test]
    fn an_absent_section_and_a_partial_one_fill_in_the_rest() {
        let c: ChartersConfig =
            serde_yaml::from_str("allowance:\n  owner_reserve_percent: 25\n").unwrap();
        assert_eq!(c.allowance.reserve(), 25.0);
        assert_eq!(c.default_hours, 8);
        let none: ChartersConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(none.allowance.pace_to, PaceTo::Warn);
    }

    #[test]
    fn a_silly_reserve_is_held_to_its_limits() {
        let with = |owner_reserve_percent| AllowanceConfig {
            owner_reserve_percent,
            ..AllowanceConfig::default()
        };
        assert_eq!(with(400.0).reserve(), MAX_RESERVE_PERCENT);
        assert_eq!(with(-3.0).reserve(), 0.0);
        assert_eq!(with(f64::NAN).reserve(), DEFAULT_OWNER_RESERVE_PERCENT);
    }
}
