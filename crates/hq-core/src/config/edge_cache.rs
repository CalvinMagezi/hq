use serde::{Deserialize, Serialize};

/// The default cap of the `hq-edge` repository cache, in megabytes.
pub const DEFAULT_MAX_MB: u64 = 100;

/// The local repository cache of the native `hq-edge` harness: shallow bare mirrors kept between
/// runs so a repeat run fetches only what changed. Least recently used mirrors go first once the
/// total passes the cap, and the checkouts of finished sessions are removed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeCacheConfig {
    /// Total size the cache may keep, in megabytes. 0 keeps nothing between runs.
    #[serde(default = "default_max_mb")]
    pub max_mb: u64,

    /// Where the mirrors live. Nothing means `edge-cache/` under the HQ data directory.
    #[serde(default)]
    pub dir: Option<String>,
}

fn default_max_mb() -> u64 {
    DEFAULT_MAX_MB
}

impl EdgeCacheConfig {
    pub fn max_bytes(&self) -> u64 {
        self.max_mb.saturating_mul(1024 * 1024)
    }
}

impl Default for EdgeCacheConfig {
    fn default() -> Self {
        Self {
            max_mb: DEFAULT_MAX_MB,
            dir: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_defaults_to_a_hundred_megabytes_and_can_be_set() {
        assert_eq!(EdgeCacheConfig::default().max_bytes(), 100 * 1024 * 1024);
        let small: EdgeCacheConfig = serde_yaml::from_str("max_mb: 20").unwrap();
        assert_eq!(small.max_bytes(), 20 * 1024 * 1024);
        let empty: EdgeCacheConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(empty.max_mb, 100);
        assert!(empty.dir.is_none());
    }
}
