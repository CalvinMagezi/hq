//! `agent_host.update`: whether this machine's host may be asked, from HQ on another machine (the
//! phone), to update itself from a signed release, and where from. See "Updating a host from
//! chat" in `docs/AGENT_HOST.md`.

use serde::{Deserialize, Serialize};

/// The project's own release source, the one `install.sh` and `hq update` read.
pub const DEFAULT_REPO: &str = "CalvinMagezi/hq";
pub const DEFAULT_CHANNEL: &str = "main";
const DEFAULT_CONFIRM_SECS: u64 = 300;
const MIN_CONFIRM_SECS: u64 = 60;
const MAX_CONFIRM_SECS: u64 = 1800;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostUpdateConfig {
    /// Whether this host answers `host.update_apply` at all. Off: HQ is told the host cannot
    /// update itself, and nothing is downloaded. Whoever asks, it only ever moves forward to the
    /// release its channel offers, signed with the project key.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The release channel this host follows: `main` or `stable`.
    #[serde(default = "default_channel")]
    pub channel: String,
    /// `<owner>/<repo>` on GitHub that publishes the releases. Unset uses the project's own.
    #[serde(default)]
    pub repo: Option<String>,
    /// Seconds a new build is given to be confirmed by HQ before the old one is put back.
    /// 60 to 1800.
    #[serde(default = "default_confirm_secs")]
    pub confirm_secs: u64,
    /// Whether HQ on this machine keeps the hosts it reaches on your other computers up to date by
    /// itself: one that is about a day behind, or too old for something HQ asked of it, moves to
    /// the release its own channel offers, only while no helper and no command runs there. Off: HQ
    /// tells you a computer is behind and asks on a card before it updates one.
    #[serde(default = "yes")]
    pub keep_others_current: bool,
}

fn yes() -> bool {
    true
}

fn default_channel() -> String {
    DEFAULT_CHANNEL.into()
}

fn default_confirm_secs() -> u64 {
    DEFAULT_CONFIRM_SECS
}

impl Default for HostUpdateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            channel: default_channel(),
            repo: None,
            confirm_secs: DEFAULT_CONFIRM_SECS,
            keep_others_current: true,
        }
    }
}

impl HostUpdateConfig {
    pub fn repo(&self) -> &str {
        self.repo
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or(DEFAULT_REPO)
    }

    pub fn confirm_window_secs(&self) -> u64 {
        self.confirm_secs.clamp(MIN_CONFIRM_SECS, MAX_CONFIRM_SECS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_by_default_from_the_projects_own_main_channel() {
        let c: HostUpdateConfig = serde_yaml::from_str("{}").unwrap();
        assert!(c.enabled && c.keep_others_current);
        assert_eq!(c.channel, "main");
        assert_eq!(c.repo(), DEFAULT_REPO);
        assert_eq!(c.confirm_window_secs(), 300);
    }

    #[test]
    fn the_window_stays_within_bounds_and_a_blank_repo_is_the_default() {
        let c: HostUpdateConfig =
            serde_yaml::from_str("confirm_secs: 5\nrepo: '  '\nchannel: stable").unwrap();
        assert_eq!(c.confirm_window_secs(), 60);
        assert_eq!(c.repo(), DEFAULT_REPO);
        assert_eq!(c.channel, "stable");
        let long: HostUpdateConfig =
            serde_yaml::from_str("confirm_secs: 99999\nrepo: a/b").unwrap();
        assert_eq!(long.confirm_window_secs(), 1800);
        assert_eq!(long.repo(), "a/b");
    }
}
