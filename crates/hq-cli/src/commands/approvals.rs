//! `hq approvals`: inspect local owner-approval records (`census` and `stats`).
//!
//! Read on this machine from the approval records. It prints counts, wait times, tool names,
//! and stripped command shapes only, never argument values, paths, flag values, or message text.

use std::io::Write;

use anyhow::Result;
use clap::Subcommand;
use hq_agent::governance::approval_census::{ApprovalClass, Census, census};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::approval_decisions::{StatsReport, top_shapes};
use hq_db::approvals_census::SourceCensus;

/// The week the plan asks for.
const DEFAULT_DAYS: i64 = 7;
/// Tools listed under the class table, and default top shapes for `stats`.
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
    /// Show the command shapes that cost the most waiting, with verdict counts
    Stats {
        /// How many days back to read (default 7)
        #[arg(long)]
        days: Option<i64>,
        /// Maximum number of shapes to show (default 10)
        #[arg(long)]
        limit: Option<usize>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

pub fn run(config: &HqConfig, action: ApprovalsAction) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let mut out = std::io::stdout();
    match action {
        ApprovalsAction::Census { days, json } => {
            let days = days.unwrap_or(DEFAULT_DAYS);
            let c = census(&db, days)?;
            let by_source = hq_db::approvals_census::census(&db, days, chrono::Utc::now())?;
            if json {
                // The class view keeps its keys; the source view and the load sit beside it.
                let mut value = serde_json::to_value(&c)?;
                value["by_source"] = serde_json::to_value(&by_source)?;
                writeln!(out, "{}", serde_json::to_string_pretty(&value)?)?;
            } else {
                render(&c, &mut out)?;
                render_sources(&by_source, &mut out)?;
            }
            Ok(())
        }
        ApprovalsAction::Stats { days, limit, json } => {
            let report = top_shapes(
                &db,
                days.unwrap_or(DEFAULT_DAYS),
                limit.unwrap_or(TOP_TOOLS),
            )?;
            if json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
            } else {
                render_stats(&report, &mut out)?;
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

/// The same window by what asked, and the two load figures the briefs quote.
fn render_sources(c: &SourceCensus, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "\nBy source ({} asks):", c.total_asks)?;
    if c.sources.is_empty() {
        writeln!(out, "  Nothing asked in this window.")?;
    }
    for s in &c.sources {
        writeln!(
            out,
            "  {:>5}  {:<14} {:<28} answered {:>3}, waiting {:>3}, wait {}",
            s.asked,
            s.source,
            s.detail,
            s.answered,
            s.waiting,
            format_wait(s.wait_secs)
        )?;
    }
    if !c.host_run_shapes.is_empty() {
        writeln!(out, "\nCommands behind host_run asks:")?;
        for s in &c.host_run_shapes {
            writeln!(
                out,
                "  {:>5}  {:<28} {:<14} yes {}, no {}, expired {}",
                s.asked, s.shape, s.folder_class, s.approved, s.declined, s.expired
            )?;
        }
    }
    if !c.connector_tools.is_empty() {
        let list: Vec<String> = c
            .connector_tools
            .iter()
            .map(|(tool, n)| format!("{n} {tool}"))
            .collect();
        writeln!(
            out,
            "\nWhat connected agents asked to run: {}",
            list.join(", ")
        )?;
    }
    if !c.escalations.is_empty() {
        let list: Vec<String> = c
            .escalations
            .iter()
            .map(|(k, n)| format!("{n} {k}"))
            .collect();
        writeln!(out, "\nHelper policy escalations: {}", list.join(", "))?;
    }
    match c.load.counts.line() {
        Some(line) => writeln!(out, "\n{line}")?,
        None => writeln!(out, "\nNo asks or pings to measure.")?,
    }
    Ok(())
}

fn format_wait(secs: i64) -> String {
    let secs = secs.max(0);
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let rem = secs % 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m {rem}s")
    } else {
        format!("{rem}s")
    }
}

fn render_stats(report: &StatsReport, out: &mut dyn Write) -> Result<()> {
    writeln!(
        out,
        "Approval decisions in the last {} days: {} (total wait: {})",
        report.days,
        report.total_decisions,
        format_wait(report.total_wait_secs)
    )?;
    if report.total_decisions == 0 || report.shapes.is_empty() {
        writeln!(
            out,
            "No approval decisions recorded in the last {} days.",
            report.days
        )?;
        return Ok(());
    }
    writeln!(
        out,
        "\n  {:<36} {:>10} {:>6} {:>8} {:>8} {:>7}",
        "Shape", "wait", "total", "approved", "declined", "expired"
    )?;
    for row in &report.shapes {
        writeln!(
            out,
            "  {:<36} {:>10} {:>6} {:>8} {:>8} {:>7}",
            row.label(),
            format_wait(row.total_wait_secs),
            row.total,
            row.approved,
            row.declined,
            row.expired,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::approval_decisions::ShapeStats;

    #[test]
    fn stats_render_prints_top_shapes_and_verdict_counts() {
        let report = StatsReport {
            days: 7,
            total_decisions: 4,
            total_wait_secs: 425,
            shapes: vec![
                ShapeStats {
                    tool: "host_run".into(),
                    shape: "git push".into(),
                    total: 3,
                    approved: 2,
                    declined: 1,
                    expired: 0,
                    total_wait_secs: 365,
                },
                ShapeStats {
                    tool: "write_file".into(),
                    shape: String::new(),
                    total: 1,
                    approved: 0,
                    declined: 0,
                    expired: 1,
                    total_wait_secs: 60,
                },
            ],
        };
        let mut buf = Vec::new();
        render_stats(&report, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("Approval decisions in the last 7 days: 4 (total wait: 7m 5s)"));
        assert!(text.contains("host_run: git push"));
        assert!(text.contains("6m 5s"));
        assert!(text.contains("write_file"));
        assert!(text.contains("1m 0s"));
    }

    #[test]
    fn source_render_lists_sources_commands_and_the_load_line() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO approval_decisions (item_id, tool, shape, folder_class, verdict, seconds_waited, asked_at, decided_at)
                 VALUES ('i', 'host_run', 'cargo build', 'work_folder', 'approved', 75, datetime('now'), datetime('now'))",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let census = hq_db::approvals_census::census(&db, 7, chrono::Utc::now()).unwrap();
        let mut buf = Vec::new();
        render_sources(&census, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("By source (1 asks):"), "{text}");
        assert!(
            text.contains("host_run") && text.contains("1m 15s"),
            "{text}"
        );
        assert!(
            text.contains("Commands behind host_run asks:") && text.contains("cargo build"),
            "{text}"
        );
        assert!(text.contains("Past 168 h: 1 ask"), "{text}");
    }

    #[test]
    fn stats_render_handles_empty_window() {
        let report = StatsReport {
            days: 7,
            total_decisions: 0,
            total_wait_secs: 0,
            shapes: Vec::new(),
        };
        let mut buf = Vec::new();
        render_stats(&report, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("No approval decisions recorded in the last 7 days."));
    }
}
