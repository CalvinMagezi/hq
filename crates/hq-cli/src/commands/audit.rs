//! `hq audit [--days N]`: counts only over local tool and model usage records.
//!
//! The output names tools, origins, days and counts. It never prints arguments, message text,
//! stored error messages or paths, and it runs only as a local command (never as a tool in any
//! prompt).

use std::collections::BTreeSet;
use std::io::Write;
use std::sync::Arc;

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::tool_usage_audit::{AuditReport, audit_report};
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices, build_tools};
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};

/// How many days the audit reads when `--days` is not given.
pub const DEFAULT_DAYS: i64 = 30;

/// `hq audit [--days N] [--json]`.
pub fn run(config: &HqConfig, days: Option<i64>, json: bool) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let days = days.unwrap_or(DEFAULT_DAYS).max(1);
    let now = chrono::Utc::now().timestamp();
    let known = catalogue_tool_names(config, &db);
    let report = db.with_conn(|c| audit_report(c, now, days, &known))?;
    let mut out = std::io::stdout();
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        render_report(&report, &mut out)?;
    }
    Ok(())
}

/// Every tool name the catalogue builds for either surface.
fn catalogue_tool_names(config: &HqConfig, db: &Database) -> Vec<String> {
    let vault_path = config.vault_path.clone();
    let db = Arc::new(db.clone());
    let mut names = BTreeSet::new();
    if let Ok(vault) = hq_vault::VaultClient::new(vault_path.clone()) {
        let services = ToolServices::mcp(
            Arc::new(vault),
            db.clone(),
            hq_core::skills_dir(&vault_path),
            vault_path.join("Agents"),
            Some(config),
        );
        for tool in build_tools(&services) {
            names.insert(tool.name().to_string());
        }
    }
    let services = ToolServices::chat(
        &vault_path,
        Some(db),
        config,
        ChatTurn {
            identity: None,
            provenance: hq_core::self_management::Provenance::OwnerTyped,
            allowed: Vec::new(),
        },
        "audit",
        FileState {
            cache: FileStateCache::default(),
            history: FileHistory::default(),
        },
    );
    for tool in build_tools(&services) {
        names.insert(tool.name().to_string());
    }
    names.into_iter().collect()
}

/// Render the report as plain text counts only.
pub fn render_report(report: &AuditReport, out: &mut dyn Write) -> Result<()> {
    let total_calls: i64 = report.by_tool.iter().map(|t| t.calls).sum();
    let total_failures: i64 = report.by_tool.iter().map(|t| t.failures).sum();
    writeln!(
        out,
        "Tool and model usage audit, last {} days\n",
        report.days
    )?;
    writeln!(out, "Tool calls: {total_calls}, failures: {total_failures}")?;

    writeln!(out, "\nCalls and failures per tool:")?;
    if report.by_tool.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        writeln!(out, "  {:<36} {:>8} {:>8}", "tool", "calls", "failures")?;
        for row in &report.by_tool {
            writeln!(
                out,
                "  {:<36} {:>8} {:>8}",
                row.tool, row.calls, row.failures
            )?;
        }
    }

    writeln!(out, "\nCalls by origin:")?;
    if report.by_origin.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        writeln!(out, "  {:<24} {:>8}", "origin", "calls")?;
        for row in &report.by_origin {
            writeln!(out, "  {:<24} {:>8}", row.origin, row.calls)?;
        }
    }

    writeln!(out, "\nTools never called ({}):", report.never_called.len())?;
    if report.never_called.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        for name in &report.never_called {
            writeln!(out, "  {name}")?;
        }
    }

    writeln!(out, "\nModel calls by day:")?;
    if report.model_calls_by_day.is_empty() {
        writeln!(out, "  (none)")?;
    } else {
        writeln!(out, "  {:<12} {:>8}", "day", "calls")?;
        for row in &report.model_calls_by_day {
            writeln!(out, "  {:<12} {:>8}", row.day, row.calls)?;
        }
    }
    writeln!(out)?;
    writeln!(
        out,
        "Counts only, read on this machine. Nothing was sent anywhere."
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::tool_usage_audit::{DayCount, OriginCount, ToolCount};

    #[test]
    fn the_audit_prints_counts_only_never_arguments_messages_or_paths() {
        let report = AuditReport {
            days: 7,
            by_tool: vec![ToolCount {
                tool: "vault_read".into(),
                calls: 3,
                failures: 1,
            }],
            never_called: vec!["git_commit".into()],
            by_origin: vec![OriginCount {
                origin: "native_chat".into(),
                calls: 3,
            }],
            model_calls_by_day: vec![DayCount {
                day: "2026-12-22".into(),
                calls: 2,
            }],
        };
        let mut out = Vec::new();
        render_report(&report, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("vault_read"));
        assert!(text.contains("git_commit"));
        assert!(text.contains("native_chat"));
        assert!(text.contains("2026-12-22"));
        assert!(text.contains("Counts only"));
        assert!(!text.contains("/home/"));
        assert!(!text.contains("secret message"));
    }

    #[test]
    fn the_catalogue_names_cover_both_surfaces_from_a_temporary_vault() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = HqConfig {
            vault_path: dir.path().join("vault"),
            ..HqConfig::default()
        };
        let db = Database::open(&config.db_path())?;
        let names = catalogue_tool_names(&config, &db);
        assert!(names.iter().any(|n| n == "vault_search"), "{names:?}");
        assert!(names.iter().any(|n| n == "hq_presence"), "{names:?}");
        assert!(names.len() > 30, "{}", names.len());
        Ok(())
    }

    #[test]
    fn a_temporary_database_report_is_counts_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = HqConfig {
            vault_path: dir.path().join("vault"),
            ..HqConfig::default()
        };
        let db = Database::open(&config.db_path())?;
        let now = chrono::Utc::now().timestamp();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO tool_usage
                    (tool_name, agent_name, session_id, timestamp, success, origin,
                     error_msg, error_class)
                 VALUES ('vault_read', 'hq', 's', ?1, 0, 'native_chat',
                         'permission denied: /Users/private/note.md', 'denied')",
                [now],
            )?;
            let report = audit_report(c, now, 7, &["vault_read".into(), "never_tool".into()])?;
            let mut out = Vec::new();
            render_report(&report, &mut out)?;
            let text = String::from_utf8(out)?;
            assert!(text.contains("vault_read"));
            assert!(text.contains("never_tool"));
            assert!(!text.contains("/Users/private"));
            assert!(!text.contains("permission denied"));
            Ok(())
        })
    }
}
