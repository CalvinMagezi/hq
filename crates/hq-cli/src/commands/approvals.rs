//! `hq approvals census`: which kinds of call asked you, how often, and what you answered.
//!
//! Read on this machine from the approval records. It prints counts and tool names only, never
//! the arguments of a call or any message, so it is safe to read over `adb` or paste into a note.
//! The point is to settle, with numbers, whether approval spam is mostly calls that could simply
//! run or calls that deserve a person (Phase 0 of the one-assistant plan).

use std::io::Write;

use anyhow::Result;
use clap::Subcommand;
use hq_agent::governance::approval_census::{ApprovalClass, Census, census};
use hq_core::config::HqConfig;
use hq_db::Database;

/// The week the plan asks for.
const DEFAULT_DAYS: i64 = 7;
/// Tools listed under the class table.
const TOP_TOOLS: usize = 10;

#[derive(Subcommand)]
pub enum ApprovalsAction {
    /// Count what asked you in the last days, by kind of call and by your answer
    Census {
        /// How many days back to read (default 7; the records are kept 30)
        #[arg(long)]
        days: Option<i64>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

pub fn run(config: &HqConfig, action: ApprovalsAction) -> Result<()> {
    match action {
        ApprovalsAction::Census { days, json } => {
            let db = Database::open(&config.db_path())?;
            let c = census(&db, days.unwrap_or(DEFAULT_DAYS))?;
            let mut out = std::io::stdout();
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&c)?)?;
            } else {
                render(&c, &mut out)?;
            }
            Ok(())
        }
    }
}

fn percent(rate: Option<f64>) -> String {
    rate.map_or_else(|| "-".to_string(), |r| format!("{:.0}%", r * 100.0))
}

fn render(c: &Census, out: &mut dyn Write) -> Result<()> {
    writeln!(
        out,
        "Approvals asked in the last {} days: {}",
        c.days, c.total
    )?;
    if c.total == 0 {
        writeln!(
            out,
            "Nothing asked. If you expected requests, the records may be older than {} days.",
            c.days
        )?;
        return Ok(());
    }
    writeln!(
        out,
        "\n  {:<64} {:>5} {:>8} {:>8} {:>7} {:>8}",
        "Kind of call", "asked", "approved", "declined", "expired", "yes rate"
    )?;
    let mut classes: Vec<(&ApprovalClass, _)> = c.by_class.iter().collect();
    classes.sort_by_key(|(_, n)| std::cmp::Reverse(n.asked));
    for (class, n) in classes {
        writeln!(
            out,
            "  {:<64} {:>5} {:>8} {:>8} {:>7} {:>8}",
            class.label(),
            n.asked,
            n.approved,
            n.declined,
            n.expired,
            percent(n.approval_rate())
        )?;
    }
    writeln!(out, "\nWhy they asked:")?;
    let recorded = c.total - c.reason_unrecorded;
    if recorded == 0 {
        writeln!(
            out,
            "  The reason was not recorded for these requests (they are older than this feature)."
        )?;
    } else {
        writeln!(
            out,
            "  {} of {} asked only because the chat had read untrusted text; nothing in the tool asks by itself.",
            c.taint_only, recorded
        )?;
        writeln!(
            out,
            "  {} of {} were asked in a chat that had read untrusted text, for any reason.",
            c.in_tainted_chat, recorded
        )?;
        if c.reason_unrecorded > 0 {
            writeln!(
                out,
                "  {} older requests have no recorded reason and are left out of these two.",
                c.reason_unrecorded
            )?;
        }
    }
    writeln!(out, "\nMost asked tools:")?;
    for (tool, n) in c.by_tool.iter().take(TOP_TOOLS) {
        writeln!(out, "  {n:>5}  {tool}")?;
    }
    if let Some(class) = c.biggest {
        let n = &c.by_class[&class];
        writeln!(
            out,
            "\nBiggest source: {} ({} of {}). You said yes to {} of those.",
            class.label().to_lowercase(),
            n.asked,
            c.total,
            percent(n.approval_rate())
        )?;
    }
    writeln!(
        out,
        "\nA kind you nearly always approve is a candidate to run without asking. A kind you decline or\n\
         let expire is working as a guard. If most requests asked only because of taint, the fix is to\n\
         scope taint to what the model can see, not to loosen the tools."
    )?;
    Ok(())
}
