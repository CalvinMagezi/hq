//! `hq vault freshness [--json] [--limit N]`: the dry run of the marks HQ attaches when it reads
//! a note (`hq_memory::note_freshness`). It walks the notes, counts how many carry each kind of
//! reason to check, and lists a few of each so the owner can judge whether the marks are right.
//! Nothing is written, no model is called, and the same vault gives the same answer on the same day.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_memory::note_freshness::{ScanReport, scan_vault};

const DEFAULT_EXAMPLES: usize = 5;

fn what(kind: &str) -> &'static str {
    match kind {
        "superseded" => "say they are superseded (a property or a banner)",
        "generated" => "were made by a model or an import",
        "dated" => "are dated in their name and that day is over a month ago",
        "lapsed_dates" => "name dates after their last edit that have passed",
        "newer_in_series" => "have a newer note with the same name beside them",
        "old" => "were last edited over 120 days ago",
        _ => "",
    }
}

fn limit_from(args: &[String]) -> usize {
    args.iter()
        .position(|a| a == "--limit")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse().ok())
        .unwrap_or(DEFAULT_EXAMPLES)
}

/// The text `hq vault freshness` prints.
pub fn render(report: &ScanReport) -> String {
    let mut out = format!(
        "{} notes checked, {} with at least one reason to check them before relying on them.\n",
        report.notes, report.flagged
    );
    if report.unreadable > 0 {
        out.push_str(&format!("{} could not be read.\n", report.unreadable));
    }
    for (kind, n) in &report.by_kind {
        if *n == 0 {
            continue;
        }
        out.push_str(&format!("\n{n} {}\n", what(kind)));
        if let Some((_, paths)) = report.examples.iter().find(|(k, _)| k == kind) {
            for p in paths {
                out.push_str(&format!("  {p}\n"));
            }
        }
    }
    out.push_str("\nNothing was changed. HQ works these out when it reads a note and never writes them into it.\n");
    out
}

pub fn run(config: &HqConfig, args: &[String], json: bool) -> Result<()> {
    let report = scan_vault(
        &config.vault_path,
        chrono::Utc::now().date_naive(),
        limit_from(args),
    );
    if json {
        let value = serde_json::json!({
            "notes": report.notes,
            "flagged": report.flagged,
            "unreadable": report.unreadable,
            "by_kind": report.by_kind.iter().map(|(k, n)| serde_json::json!({"kind": k, "count": n})).collect::<Vec<_>>(),
            "examples": report.examples.iter().map(|(k, p)| serde_json::json!({"kind": k, "paths": p})).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print!("{}", render(&report));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_printout_names_each_kind_with_examples_and_says_nothing_changed() {
        let report = ScanReport {
            notes: 10,
            flagged: 2,
            by_kind: vec![("superseded", 1), ("old", 0), ("dated", 1)],
            examples: vec![
                ("superseded", vec!["Notebooks/a.md".into()]),
                ("dated", vec!["Notebooks/b-2026-01-01.md".into()]),
            ],
            unreadable: 0,
        };
        let text = render(&report);
        assert!(text.contains("10 notes checked, 2 with"));
        assert!(text.contains("1 say they are superseded"));
        assert!(text.contains("Notebooks/b-2026-01-01.md"));
        assert!(
            !text.contains("last edited over 120"),
            "zero kinds are not listed"
        );
        assert!(text.contains("Nothing was changed"));
    }

    #[test]
    fn the_limit_flag_is_read() {
        assert_eq!(limit_from(&["--limit".into(), "2".into()]), 2);
        assert_eq!(limit_from(&[]), DEFAULT_EXAMPLES);
    }
}
