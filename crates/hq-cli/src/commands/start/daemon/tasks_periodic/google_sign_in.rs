//! Asks Google four times a day whether it still takes the owner's sign-ins
//! (`hq_tools::google::ended`), so HQ's look at itself can say one ended before it is needed.
//! Nothing in the account is read. Off with `daemon.google_sign_in_check: false`.

use anyhow::Result;
use hq_core::config::HqConfig;

pub async fn run_google_sign_in_check(config: &HqConfig) -> Result<()> {
    if !config.daemon.google_sign_in_check {
        return Ok(());
    }
    let Ok(lockbox) = hq_lockbox::installed() else {
        return Ok(());
    };
    hq_tools::google::ended::check(&lockbox).await
}
