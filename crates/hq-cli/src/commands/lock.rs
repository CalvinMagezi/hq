//! `hq lock`: the app lock from the machine HQ runs on. `status` says whether a PIN is set and
//! whether a wait after wrong PINs is running; `clear` removes a forgotten PIN. Clearing needs no
//! PIN on purpose: whoever can run `hq` here can already read the vault, so the lock protects the
//! apps, not this machine.

use anyhow::Result;
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::Database;

#[derive(Subcommand)]
pub enum LockAction {
    /// Whether an app lock PIN is set
    Status,
    /// Remove the app lock PIN (for a forgotten PIN). Private chats leave search until a new one is set
    Clear,
}

pub fn run(config: &HqConfig, action: LockAction) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    match action {
        LockAction::Status => {
            let s = db.with_conn(|c| hq_db::app_lock::status(c, chrono::Utc::now()))?;
            match (s.set, s.wait_secs) {
                (false, _) => println!("No app lock PIN is set. Private chats are not searched."),
                (true, 0) => println!("An app lock PIN is set."),
                (true, w) => println!(
                    "An app lock PIN is set. Wrong PINs were typed: the next try is checked in {w} s."
                ),
            }
        }
        LockAction::Clear => {
            if db.with_conn(hq_db::app_lock::clear)? {
                println!(
                    "The app lock PIN is removed. Restart HQ to end any unlocked app now; set a new PIN in Settings."
                );
            } else {
                println!("No app lock PIN was set.");
            }
        }
    }
    Ok(())
}
