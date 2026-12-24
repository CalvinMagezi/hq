//! `hq stop-everything`: the terminal twin of the Stop everything button.

use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_web::stop_everything::{leave_inbox_line, run as take_back};

pub async fn run(config: &HqConfig) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    // It asks computers to stop their helpers, so it runs off the async runtime.
    let report = tokio::task::spawn_blocking(move || {
        let report = take_back(&db);
        leave_inbox_line(&db, &report);
        report
    })
    .await?;
    println!("{}", report.summary());
    println!(
        "A reply HQ is writing right now is stopped from the app: Stop everything, or Stop in the chat."
    );
    if !report.complete() {
        bail!("some of it was not done; run it again once the computer answers");
    }
    Ok(())
}
