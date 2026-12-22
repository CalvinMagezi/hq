//! `approvals_census`: what asked the owner in the last days, by source, with what they answered
//! and how long it waited, the commands behind `host_run` asks, and the two load figures (asks
//! per helper-hour, pings per away-hour). Read-only, from tables HQ already keeps on this device.
//!
//! The answer is counts, seconds, tool names, dialog kinds, producer names and stripped command
//! shapes (program and leading subcommand words). It never holds an argument value, a path, a
//! message or a title, so it is safe to show in any chat or to a helper. The class view
//! ("outbound reads", "commands on this machine") is `hq approvals census` on the command line.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::Utc;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

/// The week the walk-away brief measures.
const DEFAULT_DAYS: i64 = 7;

pub struct ApprovalsCensusTool {
    db: Arc<Database>,
}

impl ApprovalsCensusTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for ApprovalsCensusTool {
    fn name(&self) -> &str {
        "approvals_census"
    }

    fn description(&self) -> &str {
        "What asked the owner in the last days: asks by source (exact-call approvals by tool, helper \
         dialogs, sandbox grants, ask_owner, other gates) with answers and wait seconds, the host_run \
         command shapes, the tools connected agents' cards were for, helper policy escalations, and asks per helper-hour and pings per away-hour. \
         Counts and stripped command heads only. Run it before and after a change meant to cut asks."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "days": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": hq_db::approvals_census::MAX_DAYS,
                    "description": "How many days back (default 7; the call records are kept 30)."
                }
            }
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("approvals, asks, how often HQ asks me, approval load, walk away, census")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let db = self.db.clone();
        let days = args["days"].as_i64().unwrap_or(DEFAULT_DAYS);
        tokio::task::spawn_blocking(move || {
            let census = hq_db::approvals_census::census(&db, days, Utc::now())?;
            let line = census.load.counts.line();
            let mut out = serde_json::to_value(&census)?;
            out["summary"] = json!(line);
            Ok(out)
        })
        .await
        .map_err(|e| anyhow::anyhow!("the approvals census did not finish: {e}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn it_answers_an_empty_vault_with_zero_not_an_error() {
        let tool = ApprovalsCensusTool::new(Arc::new(Database::open_memory().unwrap()));
        assert!(tool.is_read_only());
        let out = tool.execute(json!({})).await.unwrap();
        assert_eq!(out["total_asks"], 0);
        assert_eq!(out["days"], 7);
        assert!(out["sources"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_days_are_clamped_and_the_answer_names_no_argument() {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO approval_decisions (item_id, tool, shape, folder_class, verdict, asked_at, decided_at)
                 VALUES ('i', 'host_run', 'cargo build', 'work_folder', 'approved', datetime('now'), datetime('now'))",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let tool = ApprovalsCensusTool::new(db);
        let out = tool.execute(json!({"days": 9999})).await.unwrap();
        assert_eq!(out["days"], hq_db::approvals_census::MAX_DAYS);
        assert_eq!(out["host_run_shapes"][0]["shape"], "cargo build");
        assert!(out["summary"].as_str().unwrap().starts_with("Past "));
    }
}
