//! Night testing (docs/NIGHT_TESTS.md): while the owner sleeps HQ starts helpers on their own
//! computers that attack, use and build a fresh copy of each listed repository, and files what
//! they find. No model of HQ's runs here: what to run, where and what to file is plain code. The
//! helpers report and nothing more: this fixes, pushes and publishes nothing.

mod brief;
mod plan;
mod report;
mod runner;
#[cfg(test)]
mod tests;

pub use plan::Kind;
pub use runner::{Fleet, pass, pass_with};

use anyhow::Result;
use hq_core::config::NightTestsConfig;
use hq_db::Database;
use hq_db::night_tests as store;
use serde_json::{Value, json};

/// What is set and how the newest night went, for the owner who asks.
pub fn overview(db: &Database, cfg: &NightTestsConfig) -> Result<Value> {
    let night = store::latest_night(db)?;
    let last = match &night {
        Some(night) => {
            let runs: Vec<Value> = store::of_night(db, night)?
                .into_iter()
                .map(|r| {
                    json!({
                        "repo": r.repo, "kind": r.kind, "computer": r.host, "agent": r.harness,
                        "state": r.state, "faults": r.faults, "session_id": r.session_id,
                        "note": r.note,
                    })
                })
                .collect();
            json!({ "night": night, "nothing_started_because": store::waiting(db, night)?, "runs": runs })
        }
        None => Value::Null,
    };
    Ok(json!({
        "on": !cfg.repos.is_empty(),
        "repos": cfg.repos,
        "computers": cfg.computers,
        "starts_at_hour": cfg.start_hour,
        "runs_per_night": cfg.runs_per_night,
        "min_allowance_left": cfg.min_allowance_left,
        "last_night": last,
        "turn_on_or_off": "config_edit night_tests.repos (empty list: off)",
    }))
}
