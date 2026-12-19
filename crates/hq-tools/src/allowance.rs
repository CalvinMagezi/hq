//! `allowance`: the one read-only answer to "how much is left".
//!
//! Four tools used to answer pieces of it under four names (`lane_quotas`, `copilot_credits`,
//! `budget_status`, and the lane lines inside `host_overview`), and a model had to guess which to
//! call. This tool has views instead. `lanes` (the default) is each coding-agent lane's allowance
//! on each computer; `copilot` is the Copilot credit balance HQ's own model runs on. The old tool
//! names still answer for one release through `hq_tool_api::aliases`, which sets the view.
//!
//! The dollar view (`spend`, what the old `budget_status` showed) is not advertised: HQ budgets
//! lane allowances, not dollars. It stays reachable only for the old name, until that goes.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use serde_json::{Value, json};

use crate::budget_status::BudgetStatusTool;
use crate::lane_quotas::LaneQuotasTool;
use crate::model_control::CopilotCreditsTool;
use hq_tool_api::registry::HqTool;

/// Every view the tool advertises. `spend` is accepted too, for the old `budget_status` name.
const VIEWS: &[&str] = &["lanes", "copilot"];

pub struct AllowanceTool {
    lanes: LaneQuotasTool,
    copilot: CopilotCreditsTool,
    spend: BudgetStatusTool,
}

impl AllowanceTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            lanes: LaneQuotasTool::new(db.clone()),
            copilot: CopilotCreditsTool,
            spend: BudgetStatusTool::new(db),
        }
    }
}

/// The view a call asks for, `lanes` when it names none.
fn view_of(args: &Value) -> Result<&str> {
    match args.get("view").and_then(Value::as_str).unwrap_or("lanes") {
        v @ ("lanes" | "copilot" | "spend") => Ok(v),
        other => bail!("unknown view '{other}': use one of {}", VIEWS.join(", ")),
    }
}

#[async_trait]
impl HqTool for AllowanceTool {
    fn name(&self) -> &str {
        "allowance"
    }

    fn description(&self) -> &str {
        "How much allowance is left. view \"lanes\" (default): each coding-agent lane's allowance \
         (Claude, Codex, Copilot, agy, Cursor and any private gateway) per computer, with each \
         window's used percent, when it resets and whether use is on pace to pass the warn or \
         block line; a reading from a computer that cannot be reached comes back stale with its \
         age, and a lane that cannot be read is unknown, never zero. view \"copilot\": the Copilot \
         credit balance HQ's own model runs on, with the burn rate and projected exhaustion. \
         Read-only. Check it before choosing a lane for new work."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "view": { "type": "string", "enum": VIEWS, "default": "lanes", "description": "What to read: lanes (default) or copilot." },
                "host": { "type": "string", "description": "lanes: one computer from host_list. Omit for all." },
                "lane": { "type": "string", "description": "lanes: one lane (claude, codex, copilot, agy, cursor, or a profile name). Omit for all." },
                "refresh": { "type": "boolean", "description": "Read live instead of using a reading taken within the sampling interval. For copilot the default is true." }
            }
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("allowance left, lane quota, credits, how much is left")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let view = view_of(&args)?.to_string();
        let mut out = match view.as_str() {
            "lanes" => self.lanes.execute(args).await?,
            "copilot" => self.copilot.execute(args).await?,
            _ => self.spend.execute(args).await?,
        };
        if let Some(map) = out.as_object_mut() {
            map.insert("view".into(), json!(view));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_with_no_view_reads_the_lanes() {
        assert_eq!(view_of(&json!({})).unwrap(), "lanes");
        assert_eq!(view_of(&json!({ "view": "copilot" })).unwrap(), "copilot");
    }

    #[test]
    fn the_dollar_view_is_reachable_but_not_advertised() {
        assert_eq!(view_of(&json!({ "view": "spend" })).unwrap(), "spend");
        assert!(!VIEWS.contains(&"spend"));
    }

    #[test]
    fn an_unknown_view_names_the_ones_that_exist() {
        let err = view_of(&json!({ "view": "dollars" }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("lanes") && err.contains("copilot"), "{err}");
    }

    #[test]
    fn the_schema_lists_only_the_views_a_model_should_pick() {
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = AllowanceTool::new(db);
        let schema = tool.parameters();
        assert_eq!(
            schema["properties"]["view"]["enum"],
            json!(["lanes", "copilot"])
        );
        assert!(tool.is_read_only());
    }
}
