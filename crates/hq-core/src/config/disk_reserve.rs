use serde::{Deserialize, Serialize};

use crate::disk_reserve::{DEFAULT_SIZE_MB, SIZE_MB_RANGE};

/// The safety reserve beside the database (`vault.db-reserve`): a small file HQ deletes when the
/// disk runs low, so chats and notes keep saving. On by default. Switched off, or on a disk under
/// 2 GiB, the file is removed. See `crate::disk_reserve`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskReserveConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    /// Size of the reserve in MB, kept between 4 and 512.
    #[serde(default = "default_size_mb")]
    pub size_mb: u64,
}

fn default_enabled() -> bool {
    true
}

fn default_size_mb() -> u64 {
    DEFAULT_SIZE_MB
}

impl DiskReserveConfig {
    /// The size the reserve is made at, after the limits.
    pub fn effective_size_mb(&self) -> u64 {
        self.size_mb.clamp(SIZE_MB_RANGE.0, SIZE_MB_RANGE.1)
    }
}

impl Default for DiskReserveConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            size_mb: default_size_mb(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_by_default_at_32_mb_and_an_absent_section_means_the_same() {
        let c = DiskReserveConfig::default();
        assert!(c.enabled);
        assert_eq!(c.effective_size_mb(), 32);
        let parsed: DiskReserveConfig = serde_yaml::from_str("{}").unwrap();
        assert!(parsed.enabled);
        assert_eq!(parsed.size_mb, 32);
    }

    #[test]
    fn a_silly_size_is_kept_inside_the_limits() {
        let tiny: DiskReserveConfig = serde_yaml::from_str("size_mb: 0").unwrap();
        assert_eq!(tiny.effective_size_mb(), 4);
        let huge: DiskReserveConfig = serde_yaml::from_str("size_mb: 99999").unwrap();
        assert_eq!(huge.effective_size_mb(), 512);
    }
}
