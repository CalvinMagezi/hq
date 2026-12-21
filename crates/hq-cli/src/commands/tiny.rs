//! `hq tiny report`: how often each tiny shadow head would have matched the call it watches.
//!
//! Reads the runs kept on this machine (`tiny_shadow_runs`). Nothing is sent anywhere and no head
//! acts on anything; this only prints the numbers.

use anyhow::{Context, Result};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::Database;

#[derive(Subcommand)]
pub enum TinyAction {
    /// Agreement per call site over the last days, and whether each site meets its bar
    Report {
        /// How many days back to read
        #[arg(long, default_value = "14")]
        days: u32,
        /// Only this site, e.g. memory_turn
        #[arg(long)]
        site: Option<String>,
    },
}

pub fn run(config: &HqConfig, action: TinyAction) -> Result<()> {
    match action {
        TinyAction::Report { days, site } => {
            let path = config.db_path();
            let db = Database::open(&path).context("opening the HQ database")?;
            print!(
                "{}",
                hq_memory::tiny::report::report(&db, days, site.as_deref())
            );
            Ok(())
        }
    }
}
