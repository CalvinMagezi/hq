//! Ends every HQ process at once, for one that no longer answers.

use std::time::Duration;

use anyhow::Result;
use hq_core::config::HqConfig;

/// Enough to close a database, not to wait for a reply that hangs.
const PATIENCE: Duration = Duration::from_secs(1);

pub async fn run(config: &HqConfig) -> Result<()> {
    super::stop::stop(config, "all", PATIENCE)
}
