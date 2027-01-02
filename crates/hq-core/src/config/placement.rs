use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Which computer a helper starts on when the start names none (`agent_host.placement`).
///
/// With one computer paired this changes nothing. With several, a start that names no `host` is
/// scored against each one's last typed facts (`host.facts`): a computer that cannot take the work
/// is passed over (out of disk, memory under critical pressure, low battery off a charger, not
/// answering, no usable agent), and among the rest the best fit wins. A start that fits nowhere
/// waits like any start that finds no free agent. Naming a `host` is always obeyed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacementConfig {
    /// Score starts that name no computer. Off, they go to `default_host` as they always did.
    #[serde(default = "super::default_true")]
    pub enabled: bool,

    /// Free disk a computer needs to take a new helper, in GB. A helper's worktree and a first
    /// build use a few; the machine's own 10 GB health target is a different, higher line. Heavy
    /// work needs twice this. Default 5.
    #[serde(default = "default_min_free_gib")]
    pub min_free_gib: f64,

    /// Where a repository's work goes, by the folder's name (the last part of its path) or
    /// `owner/name`: `{"kibiina": "mac-pro"}`. A named computer gets a bonus, and for a start in a
    /// folder it is the only other computer taken to hold that folder.
    #[serde(default)]
    pub repo_hosts: BTreeMap<String, String>,

    /// A goal's step that no computer started gets the goal's repository cloned onto a listed
    /// computer that is on and lacks it. Off, the step waits. Default on.
    #[serde(default = "super::default_true")]
    pub goals_move: bool,

    /// With `goals_move`: when none of the computers a goal lists can take a step, HQ may also use
    /// one it does not list, and adds it to what the goal's helpers may touch. Default on. Off, a
    /// goal keeps to the computers it was approved with.
    #[serde(default = "super::default_true")]
    pub goals_any_computer: bool,
}

fn default_min_free_gib() -> f64 {
    5.0
}

impl Default for PlacementConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_free_gib: default_min_free_gib(),
            repo_hosts: BTreeMap::new(),
            goals_move: true,
            goals_any_computer: true,
        }
    }
}

impl PlacementConfig {
    /// The disk need, clamped to something sane whatever the file says.
    pub fn need_gib(&self) -> f64 {
        if self.min_free_gib.is_finite() {
            self.min_free_gib.clamp(0.0, 500.0)
        } else {
            default_min_free_gib()
        }
    }
}
