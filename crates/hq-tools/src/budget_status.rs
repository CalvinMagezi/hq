//! Lets the agent see its own budget, burn rate and what drives the spend, so it can choose to
//! spend less. Read-only.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::HqConfig;
use hq_db::Database;
use serde_json::{Value, json};

use crate::usage_forecast::{breakdown, forecast_report};
use hq_tool_api::registry::{HqTool, ToolPolicy};

/// Bounds for the optional breakdown, so one call cannot ask for an unbounded scan or list.
const MAX_BREAKDOWN_DAYS: i64 = 90;
const MAX_BREAKDOWN_ROWS: usize = 50;
const DEFAULT_BREAKDOWN_ROWS: usize = 20;
/// Said once a breakdown holds Copilot dollars: they are not a bill.
const ESTIMATES_NOTE: &str = "usd_estimated is what Copilot calls would cost at list price (Copilot bills credits, not dollars), so treat it as an estimate. The real meter is the Copilot credit balance.";

/// The dollar view of `allowance`. It is not registered on its own: `allowance` holds it, and only
/// the old `budget_status` name asks for it (see `hq_tool_api::aliases`).
pub struct BudgetStatusTool {
    db: Arc<Database>,
}

impl BudgetStatusTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for BudgetStatusTool {
    fn name(&self) -> &str {
        "budget_status"
    }

    fn description(&self) -> &str {
        "Show the spending budgets, how much of each is used, the current burn rate, the projected \
         month-end spend, and which models and kinds of work drive it. Use it before starting \
         expensive work or when asked about cost."
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("spend, budget, cost, burn rate, headroom, tokens used")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "breakdown_days": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_BREAKDOWN_DAYS,
                    "description": "Also return spend by every model and origin over this many days (the report's drivers cover only the last 7 days, top 3)."
                },
                "breakdown_limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_BREAKDOWN_ROWS,
                    "description": "Rows per group in the breakdown (default 20)."
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let db = self.db.clone();
        let breakdown_days = args["breakdown_days"]
            .as_i64()
            .map(|d| d.clamp(1, MAX_BREAKDOWN_DAYS));
        let breakdown_limit = args["breakdown_limit"]
            .as_u64()
            .map_or(DEFAULT_BREAKDOWN_ROWS, |n| {
                (n as usize).clamp(1, MAX_BREAKDOWN_ROWS)
            });
        tokio::task::spawn_blocking(move || {
            let budgets = HqConfig::load_cached().map(|c| c.budgets).unwrap_or_default();
            let now = chrono::Utc::now().timestamp();
            let statuses = budgets
                .enforceable()
                .into_iter()
                .map(|b| db.with_conn(|c| hq_db::usage_ledger::budget_status(c, b, now)))
                .collect::<Result<Vec<_>>>()?;
            let mut estimated = false;
            let by_window = breakdown_days
                .map(|days| {
                    let groups = breakdown(&db, now, days, breakdown_limit)?;
                    estimated = groups
                        .models
                        .iter()
                        .chain(&groups.origins)
                        .any(|r| r.usd_estimated > 0.0);
                    // Counts and token totals per chat turn, no content: first call against
                    // follow-ups, and the first call by how long the chat had been quiet.
                    let turns = db.with_conn(|c| {
                        hq_db::turn_shape::chat_turn_shapes(c, now - days * 86_400)
                    })?;
                    // Counts and bytes only, never which tools.
                    let reads = db.with_conn(|c| crate::read_runs::since(c, now - days * 86_400))?;
                    // Model calls spent on finding tools, and how often a hint spared one.
                    let found = db.with_conn(|c| {
                        hq_db::tool_routing::summary_since(c, now - days * 86_400)
                    })?;
                    let tool_finding = json!({
                        "searches": found.searches(),
                        "hints_shown": found.hints_shown,
                        "hints_followed": found.hints_followed,
                    });
                    Ok::<_, anyhow::Error>(json!({
                        "days": days,
                        "groups": groups,
                        "turns": turns,
                        "reads": reads,
                        "tool_finding": tool_finding,
                    }))
                })
                .transpose()?;
            Ok(json!({
                "budgets": statuses,
                "breakdown": by_window,
                "report": forecast_report(&db, &budgets, now)?,
                "note": if budgets.budgets.is_empty() { "No budgets are configured, so nothing is limited." } else { "" },
                "estimates_note": if estimated { ESTIMATES_NOTE } else { "" },
            }))
        })
        .await?
    }
}
