//! `hq rules list|remove <id>`: the rules HQ learned from your approvals (a push of one branch to
//! one repository after you approved it three times). Only the owner runs this; no tool writes or
//! lists rules. A rule is made on the approval card with "always allow", never here.
//! Policy: `docs/security/APPROVAL_RULES.md`.

use anyhow::{Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::{Database, approval_rules};

#[derive(Subcommand)]
pub enum RulesAction {
    /// Show the rules in force: project, what it allows, uses, when it lapses
    List,
    /// Remove a rule by its number, so HQ asks again
    Remove { id: i64 },
}

pub fn run(config: &HqConfig, action: RulesAction) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let now = chrono::Utc::now().timestamp();
    match action {
        RulesAction::List => {
            let rules = approval_rules::list(&db, now)?;
            if rules.is_empty() {
                println!(
                    "No rules. HQ offers one on the card after you approve the same push three times."
                );
            }
            for r in rules {
                let days = (r.expires_at - now).max(0) / 86_400;
                println!(
                    "{}  {}  {} to {}  used {} time(s), lapses in {days} day(s) if unused",
                    r.id, r.project, r.shape, r.destination, r.uses
                );
            }
        }
        RulesAction::Remove { id } => {
            if !approval_rules::revoke(&db, id, now)? {
                bail!("no rule {id} in force");
            }
            println!("Removed rule {id}. HQ asks again.");
        }
    }
    Ok(())
}
