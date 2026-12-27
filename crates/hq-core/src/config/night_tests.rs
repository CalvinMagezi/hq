use serde::{Deserialize, Serialize};

/// Night testing (docs/NIGHT_TESTS.md): HQ starts helpers by itself at night to attack and use the
/// listed projects on fresh copies, and files what they find. Off while `repos` is empty. Only the
/// owner's approval card, or the owner's own edit of the file, turns it on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NightTestsConfig {
    /// GitHub repositories to test, `<owner>/<repo>`.
    #[serde(default)]
    pub repos: Vec<String>,
    /// Computers, by host name, that may run them. Empty: every connected computer.
    #[serde(default)]
    pub computers: Vec<String>,
    /// Hour, on the owner's clock, from which runs start. They start for five hours.
    #[serde(default = "default_start_hour")]
    pub start_hour: u8,
    /// Most runs that reach an end in one night.
    #[serde(default = "default_runs_per_night")]
    pub runs_per_night: u32,
    /// A coding agent is used only while at least this percentage of its allowance is left.
    #[serde(default = "default_min_allowance_left")]
    pub min_allowance_left: u8,
}

fn default_start_hour() -> u8 {
    1
}

fn default_runs_per_night() -> u32 {
    3
}

fn default_min_allowance_left() -> u8 {
    40
}

impl Default for NightTestsConfig {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            computers: Vec::new(),
            start_hour: default_start_hour(),
            runs_per_night: default_runs_per_night(),
            min_allowance_left: default_min_allowance_left(),
        }
    }
}
