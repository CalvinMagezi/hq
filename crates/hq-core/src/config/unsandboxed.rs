//! `agent_host.unsandboxed`: starting a helper with its sandbox off, after the owner approves
//! that exact start in their chat. See "Starting a helper unsandboxed" in `docs/AGENT_SESSIONS.md`.

use serde::{Deserialize, Serialize};

/// The longest an approval may last, whatever the config says.
pub const MAX_HOURS: u32 = 24;
const DEFAULT_HOURS: u32 = 4;
const DEFAULT_FULL_HOURS: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsandboxedConfig {
    /// Whether a chat may ask to start a helper unsandboxed at all. Off refuses the request
    /// before any card is shown, and stops every helper already running that way at the next
    /// supervisor sweep.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// How long a helper approved with `sandbox: "off"` may stay that way, counted from the
    /// approval. When it ends the helper is stopped, and starts again sandboxed if resumed.
    /// 1 to 24.
    #[serde(default = "default_hours")]
    pub hours: u32,
    /// Whether a chat may also ask for `sandbox: "none"`: no sandbox at all, so the helper can
    /// read HQ's own tokens, `~/.hq` and the vault database. It has its own, louder card and its
    /// own lifetime. Off refuses it before any card is shown.
    #[serde(default = "yes")]
    pub full_enabled: bool,
    /// How long a helper approved with `sandbox: "none"` may stay that way. 1 to 24.
    #[serde(default = "default_full_hours")]
    pub full_hours: u32,
    /// Computers, by their host name, where any session on your HQ connector may start a helper
    /// with no sandbox and no card. For a machine that cannot sandbox at all. Empty by default.
    /// `enabled` or `full_enabled` off, or Stop everything, takes it back.
    #[serde(default)]
    pub trusted_hosts: Vec<String>,
}

fn yes() -> bool {
    true
}

fn default_hours() -> u32 {
    DEFAULT_HOURS
}

fn default_full_hours() -> u32 {
    DEFAULT_FULL_HOURS
}

impl Default for UnsandboxedConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hours: DEFAULT_HOURS,
            full_enabled: true,
            full_hours: DEFAULT_FULL_HOURS,
            trusted_hosts: Vec::new(),
        }
    }
}

impl UnsandboxedConfig {
    /// Whether `host` is one the owner trusts to run unsandboxed helpers without asking.
    pub fn trusts(&self, host: &str) -> bool {
        let host = host.trim();
        self.enabled
            && self.full_enabled
            && !host.is_empty()
            && self
                .trusted_hosts
                .iter()
                .any(|h| h.trim().eq_ignore_ascii_case(host))
    }

    /// The lifetime of one `"off"` approval, in seconds.
    pub fn lifetime_secs(&self) -> i64 {
        i64::from(self.hours.clamp(1, MAX_HOURS)) * 3600
    }

    /// The lifetime of one `"none"` approval, in seconds.
    pub fn full_lifetime_secs(&self) -> i64 {
        i64::from(self.full_hours.clamp(1, MAX_HOURS)) * 3600
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_computer_is_trusted_unless_named_and_the_switches_take_it_back() {
        assert!(!UnsandboxedConfig::default().trusts("box"));
        let c: UnsandboxedConfig = serde_yaml::from_str("trusted_hosts: [box]").unwrap();
        assert!(c.trusts("box") && c.trusts(" Box "));
        assert!(!c.trusts("other") && !c.trusts(""));
        for off in ["enabled: false", "full_enabled: false"] {
            let c: UnsandboxedConfig =
                serde_yaml::from_str(&format!("trusted_hosts: [box]\n{off}")).unwrap();
            assert!(!c.trusts("box"), "{off}");
        }
    }

    #[test]
    fn on_by_default_for_four_hours_and_never_longer_than_a_day() {
        let c: UnsandboxedConfig = serde_yaml::from_str("{}").unwrap();
        assert!(c.enabled);
        assert_eq!(c.lifetime_secs(), 4 * 3600);
        let long: UnsandboxedConfig = serde_yaml::from_str("hours: 500").unwrap();
        assert_eq!(long.lifetime_secs(), 24 * 3600);
        let zero: UnsandboxedConfig = serde_yaml::from_str("hours: 0").unwrap();
        assert_eq!(zero.lifetime_secs(), 3600);
        let off: UnsandboxedConfig = serde_yaml::from_str("enabled: false").unwrap();
        assert!(!off.enabled);
        assert!(c.full_enabled);
        assert_eq!(c.full_lifetime_secs(), 3600);
        let off: UnsandboxedConfig =
            serde_yaml::from_str("full_enabled: false\nfull_hours: 99").unwrap();
        assert!(!off.full_enabled && off.enabled);
        assert_eq!(off.full_lifetime_secs(), 24 * 3600);
    }
}
