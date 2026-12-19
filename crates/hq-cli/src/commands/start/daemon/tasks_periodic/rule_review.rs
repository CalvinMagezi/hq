//! `rule-review`: the week-one review of rules made from a streak of approvals
//! (`docs/security/APPROVAL_RULES.md`). Once an hour it asks the owner, with one inbox item, whether
//! to keep each rule that is a week old for good or reset it, and resets a rule whose question
//! nobody answered in time. No model, no network, nothing leaves the device.

use anyhow::Result;
use hq_db::Database;
use tracing::info;

pub async fn run_rule_review(db: &Database) -> Result<()> {
    let pass = hq_db::approval_rules::run_pass(db, chrono::Utc::now().timestamp())?;
    if pass.asked > 0 || pass.reset > 0 {
        info!(
            asked = pass.asked,
            reset = pass.reset,
            "rule-review: pass done"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_pass_with_no_rules_writes_nothing() {
        let db = Database::open_memory().unwrap();
        run_rule_review(&db).await.unwrap();
        let n: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM value_items", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 0);
    }
}
