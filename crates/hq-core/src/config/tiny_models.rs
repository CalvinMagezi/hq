use serde::{Deserialize, Serialize};

/// Tiny models that run on this machine beside a call HQ already makes, to measure whether they
/// would have given the same answer (`hq tiny report`). They never act and nothing leaves the
/// machine: what is kept is a hash and a few hundred numbers per input, never its text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TinyModelsConfig {
    /// Run the shadow heads. Only runs where the local embedding model is already on disk; it
    /// never fetches anything itself.
    #[serde(default = "default_shadow")]
    pub shadow: bool,

    /// Days a shadow run is kept before it is deleted.
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
}

fn default_shadow() -> bool {
    true
}

fn default_retention_days() -> u32 {
    42
}

impl Default for TinyModelsConfig {
    fn default() -> Self {
        Self {
            shadow: default_shadow(),
            retention_days: default_retention_days(),
        }
    }
}
