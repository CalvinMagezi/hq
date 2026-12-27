//! Night testing (`hq_tools::night_tests`): helpers on the owner's computers test the listed
//! projects. The config is read on every look, so switching it on or off needs no restart.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use std::sync::Arc;

pub async fn run_night_tests(db: &Database) -> Result<()> {
    let cfg = HqConfig::load_cached()?;
    hq_tools::night_tests::pass(&Arc::new(db.clone()), &cfg).await
}
