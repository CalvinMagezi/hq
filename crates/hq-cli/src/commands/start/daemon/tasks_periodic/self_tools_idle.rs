//! `self-tools-idle`: once a day, turns off every self-made tool nobody has used for
//! `hq_core::config::IDLE_DAYS` days. A tool that was never switched back on cannot run until the
//! owner says yes on a card (`my_tool enable`), so a forgotten tool stops being something HQ
//! could run. It says nothing at the time: the weekly adoption digest lists what turned off.
//! The sweep never edits the config file and never deletes code. Local records only, no model.

use anyhow::Result;
use hq_core::config::IDLE_DAYS;
use hq_db::Database;
use tracing::info;

const DAY: i64 = 24 * 3600;

/// Switches off the tools idle for `days` as of `now` (seconds). Returns the names.
pub fn sweep(db: &Database, now: i64, days: i64) -> Result<Vec<String>> {
    hq_db::self_tools::turn_off_idle(db, now - days * DAY, now)
}

pub async fn run_self_tools_idle(db: &Database) -> Result<()> {
    let off = sweep(db, chrono::Utc::now().timestamp(), IDLE_DAYS)?;
    if !off.is_empty() {
        info!(
            count = off.len(),
            "self-tools-idle: switched off tools unused for {IDLE_DAYS} days"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_unused_for_the_window_turns_off_and_a_used_one_does_not() {
        let db = Database::open_memory().unwrap();
        let day = |n: i64| n * DAY;
        hq_db::self_tools::start_state(&db, "forgotten", day(1)).unwrap();
        hq_db::self_tools::start_state(&db, "weekly", day(1)).unwrap();
        hq_db::self_tools::record_run(&db, "weekly", day(20), true).unwrap();
        hq_db::self_tools::start_state(&db, "fresh", day(18)).unwrap();

        // Day 20: only the tool nobody ran since day 1 is past 14 days.
        let off = sweep(&db, day(20), IDLE_DAYS).unwrap();
        assert_eq!(off, vec!["forgotten".to_string()]);
        // Once off it is not swept again, and the digest can still name it.
        assert!(sweep(&db, day(21), IDLE_DAYS).unwrap().is_empty());
        assert_eq!(
            hq_db::self_tools::idled(&db).unwrap(),
            vec!["forgotten".to_string()]
        );
    }
}
