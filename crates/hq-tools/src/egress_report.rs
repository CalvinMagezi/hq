//! `egress_report` and `hq egress`: what left this machine, to whom, and what was held back.
//!
//! Two records answer it. The spend ledger already has every model call by provider. The agent
//! ledger has each note handed over or kept back (`egress_gate`).

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::config::EgressConfig;
use hq_db::usage_ledger::{GroupBy, grouped_usage};
use hq_db::{Connection, Database, ledger};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

/// How far back a report looks when it names no start.
const DEFAULT_SINCE: &str = "7d";
/// The most notes a report lists by name.
const MAX_LISTED: usize = 50;
/// How many folder levels the summary groups by.
const FOLDER_DEPTH: usize = 3;

const NOT_COVERED: &str = "Covers HQ's note tools and pinned notes. Not covered: the shell and \
    helpers reading files on their own computer, words already in the chat, remembered facts, web \
    searches and messages. Background note indexing and tagging skip ruled folders, and what they \
    send from other folders is not listed here.";

/// The folder a note is summed under: its first levels, `(top)` for a note at the root.
fn folder_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    if dirs.is_empty() {
        "(top)".to_string()
    } else {
        dirs[..dirs.len().min(FOLDER_DEPTH)].join("/")
    }
}

/// The report since `since` (`7d`, `24h` or a time). With `folder`, the notes under it are listed.
pub fn report(
    conn: &Connection,
    rules: &EgressConfig,
    since: Option<&str>,
    folder: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Value> {
    let since = ledger::parse_time(since.unwrap_or(DEFAULT_SINCE), now)?;
    let since_secs = DateTime::parse_from_rfc3339(&since)?.timestamp();
    let calls: Vec<Value> = grouped_usage(conn, since_secs, GroupBy::Provider)?
        .into_iter()
        .map(|r| {
            json!({
                "provider": r.key,
                "calls": r.calls,
                "input_tokens": r.input_tokens,
                "output_tokens": r.output_tokens,
            })
        })
        .collect();

    let rows = ledger::egress_since(conn, &since)?;
    // Per destination and folder: notes sent, and notes held back.
    let mut folders: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();
    for row in &rows {
        let count = folders
            .entry((row.to.clone(), folder_of(&row.path)))
            .or_default();
        if row.withheld {
            count.1 += 1;
        } else {
            count.0 += 1;
        }
    }
    let folders: Vec<Value> = folders
        .into_iter()
        .map(|((to, folder), (sent, held_back))| {
            json!({ "to": to, "folder": folder, "notes_sent": sent, "notes_held_back": held_back })
        })
        .collect();

    let mut out = json!({
        "since": since,
        "rules": rules.rules,
        "model_calls": calls,
        "notes_by_folder": folders,
        "not_covered": NOT_COVERED,
    });
    if let Some(folder) = folder.map(str::trim).filter(|f| !f.is_empty()) {
        let wanted = folder.trim_matches('/').to_lowercase();
        let under = |path: &str| {
            let path = path.to_lowercase();
            let prefix = format!("{wanted}/");
            path.starts_with(&prefix) || path.starts_with(&format!("notebooks/{prefix}"))
        };
        let matched: Vec<_> = rows.iter().filter(|r| under(&r.path)).collect();
        out["notes_matched"] = json!(matched.len());
        out["notes"] = matched
            .iter()
            .take(MAX_LISTED)
            .map(|r| {
                json!({
                    "note": r.path,
                    "to": r.to,
                    "held_back": r.withheld,
                    "last": r.last_at,
                })
            })
            .collect();
    }
    Ok(out)
}

pub struct EgressReportTool {
    db: Arc<Database>,
}

impl EgressReportTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for EgressReportTool {
    fn name(&self) -> &str {
        "egress_report"
    }

    fn description(&self) -> &str {
        "What left this machine: model calls per provider, how many notes from each folder went to \
         which provider or outside agent, how many the owner's folder rules held back, and the \
         rules. Give `folder` to list the notes under it. Default: the last 7 days. To limit a \
         folder, change `egress.rules` with config_edit."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "since": { "type": "string", "description": "24h, 7d or a time (default 7d)" },
                "folder": { "type": "string", "description": "List the notes under this folder" }
            }
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "what left my machine, which provider saw my notes, privacy, data sent to models, folder rules",
        )
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let rules = crate::egress_gate::current_rules();
            let text = |k: &str| args.get(k).and_then(Value::as_str);
            db.with_conn(|c| report(c, &rules, text("since"), text("folder"), Utc::now()))
        })
        .await
        .map_err(|e| anyhow::anyhow!("the report did not finish: {e}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_summed_by_destination_and_folder_and_listed_on_request() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("vault.db")).unwrap();
        db.with_conn(|c| {
            for (path, withheld) in [
                ("Notebooks/Projects/Shop/a.md", false),
                ("Notebooks/Projects/Shop/b.md", false),
                ("Notebooks/Finances/cash.md", true),
            ] {
                ledger::append_egress(
                    c,
                    &ledger::Egress {
                        actor: "hq",
                        trace_id: "t",
                        tool: "vault_read",
                        to: "openrouter",
                        path,
                        withheld,
                    },
                )?;
            }
            let rules = EgressConfig {
                rules: vec!["Finances = local".into()],
            };
            let out = report(c, &rules, None, Some("Finances"), Utc::now())?;
            assert_eq!(out["rules"][0], "Finances = local");
            assert_eq!(
                out["notes_by_folder"][1]["folder"],
                "Notebooks/Projects/Shop"
            );
            assert_eq!(out["notes_by_folder"][1]["notes_sent"], 2);
            assert_eq!(out["notes_by_folder"][0]["notes_held_back"], 1);
            assert_eq!(out["notes_matched"], 1);
            assert_eq!(out["notes"][0]["held_back"], true);
            Ok(())
        })
        .unwrap();
    }
}
