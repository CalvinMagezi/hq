//! `agent_host.autonomy`: HQ, not the owner, answers a helper's routine requests.
//!
//! A helper that works in one of the owner's project folders asks for small things all day: a
//! package registry, a build cache, a scratch folder, a test port. Each of those used to be a card
//! and a push notification. With this on, HQ decides them by a fixed policy (`hq_core::grants::auto`)
//! and logs each grant, and the owner is asked only for what the policy cannot judge: a secret, an
//! unknown host, a folder outside the project, a merge. Safety stays at the outer boundary: the
//! hard deny-list below can only grow the set of things that still ask, never shrink it below the
//! built-in one.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutonomyConfig {
    /// The master switch. Off restores the old behaviour everywhere: a card for every folder, every
    /// sandbox request and every helper start HQ could have answered itself.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Starting a helper in one of the owner's work folders asks nobody, for a caller that is
    /// otherwise bound to a list of folders (a connector, the handoff key). The work folders are
    /// the usual places projects live plus `agent_host.host_run_work_roots`; never the folder
    /// itself, a download or a scratch folder.
    #[serde(default = "yes")]
    pub silent_spawn: bool,
    /// HQ answers `sandbox_request` itself when the request is a package registry, a build cache, a
    /// scratch folder, a test port or a path inside the helper's own project, and none of the
    /// deny lists below match. Anything else still goes to the owner.
    #[serde(default = "yes")]
    pub auto_grants: bool,
    /// Attach the toolchain presets the project's own files call for (`Cargo.toml` for Rust,
    /// `package.json` for JavaScript, and so on) when a helper starts, so the registry and cache it
    /// is about to need are already open and it never has to ask.
    #[serde(default = "yes")]
    pub presets: bool,
    /// Point `TMPDIR` of a sandboxed helper at a folder inside its own worktree, so a tool that
    /// writes scratch files stops running into the shared temporary folder.
    #[serde(default = "yes")]
    pub scratch_tmp: bool,
    /// Never granted by HQ, whatever else matches: a path that contains any of these (compared
    /// without regard to case). These add to the built-in list of secret files and login folders.
    #[serde(default)]
    pub deny_paths: Vec<String>,
    /// Never granted by HQ: a host, and every host under it. Asks the owner instead.
    #[serde(default)]
    pub deny_hosts: Vec<String>,
    /// Hosts HQ may grant besides the ones the toolchain presets list. Exact names, port 443.
    #[serde(default)]
    pub allow_hosts: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Default for AutonomyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            silent_spawn: true,
            auto_grants: true,
            presets: true,
            scratch_tmp: true,
            deny_paths: Vec::new(),
            deny_hosts: Vec::new(),
            allow_hosts: Vec::new(),
        }
    }
}

impl AutonomyConfig {
    /// Everything off: what a test of the old rules uses.
    pub fn off() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    pub fn silent_spawn_on(&self) -> bool {
        self.enabled && self.silent_spawn
    }

    pub fn auto_grants_on(&self) -> bool {
        self.enabled && self.auto_grants
    }

    pub fn presets_on(&self) -> bool {
        self.enabled && self.presets
    }

    pub fn scratch_tmp_on(&self) -> bool {
        self.enabled && self.scratch_tmp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_config_turns_everything_on_and_the_master_switch_turns_it_all_off() {
        let c: AutonomyConfig = serde_yaml::from_str("{}").unwrap();
        assert!(c.silent_spawn_on() && c.auto_grants_on() && c.presets_on());
        assert!(c.scratch_tmp_on());
        let off: AutonomyConfig = serde_yaml::from_str("enabled: false").unwrap();
        assert!(!off.silent_spawn_on() && !off.auto_grants_on() && !off.presets_on());
        assert!(!off.scratch_tmp_on());
        assert_eq!(off, AutonomyConfig::off());
    }

    #[test]
    fn each_part_can_be_turned_off_on_its_own() {
        let c: AutonomyConfig = serde_yaml::from_str("auto_grants: false").unwrap();
        assert!(c.silent_spawn_on() && !c.auto_grants_on());
    }
}
