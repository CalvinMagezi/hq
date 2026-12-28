//! What a session says it did: the checks that ran before each push and every repair after one
//! failed, read back from the session's events so a restart loses none of it.

use super::machine::Pushed;
use super::scope::{DiffStats, Scope};
use hq_core::text::counted;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, SessionEvent};
use serde_json::{Value, json};
use std::sync::Arc;

/// Events looked back through; a session records a few dozen.
const EVENTS_READ: usize = 500;

/// Oldest first.
fn events(db: &Arc<Database>, id: &str) -> Vec<SessionEvent> {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, EVENTS_READ))
        .unwrap_or_default()
}

fn detail(e: &SessionEvent) -> Value {
    e.detail
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or_default()
}

/// Records what a publish did: a `commit` event (what the scorecard counts as work done) and the
/// checks the change passed on its way out.
pub(super) fn record_push(
    db: &Arc<Database>,
    id: &str,
    row: &hq_db::edge_sessions::EdgeRow,
    pushed: &Pushed,
    diff: Option<&DiffStats>,
) {
    let declared = Scope::from_json(&row.scope);
    let scope = match (declared.is_empty(), diff) {
        (true, _) => "no scope declared, so no file was held back".to_string(),
        (false, None) => "a scope was declared, but the change could not be compared".to_string(),
        (false, Some(d)) => match declared.out_of_scope(d, &[]).len() {
            0 => "every file inside the declared scope".to_string(),
            n => format!(
                "{} outside the declared scope, approved by HQ",
                counted(n, "file")
            ),
        },
    };
    let text = format!(
        "syntax parsed {} of {} changed; scope: {scope}; tests and formatter not run here, CI runs them",
        pushed.parsed,
        counted(pushed.changed as usize, "file"),
    );
    super::logs::append(id, &format!("checks before the push: {text}"));
    let checks = json!({ "text": text });
    let commit = pushed
        .commit
        .as_ref()
        .map(|sha| json!({ "sha": sha, "branch": row.branch }));
    let id = id.to_string();
    let written = db.with_conn(move |c| {
        if let Some(commit) = &commit {
            registry::record_event(c, &id, "commit", "hq-edge", Some(&commit.to_string()))?;
        }
        registry::record_event(c, &id, "checks", "hq-edge", Some(&checks.to_string()))
    });
    if let Err(e) = written {
        tracing::warn!(error = %e, "could not record what an edge publish did");
    }
}

/// The failing jobs and steps a tail names, in a line.
pub(super) fn failed_checks(tail: &str) -> String {
    let named: Vec<&str> = tail
        .lines()
        .filter_map(|l| l.strip_prefix("Job ")?.strip_suffix(':'))
        .take(4)
        .collect();
    match named.is_empty() {
        true => "CI failed".to_string(),
        false => named.join("; ").chars().take(200).collect(),
    }
}

/// Formatter failures already repaired without the model.
pub(super) fn format_fixes(db: &Arc<Database>, id: &str) -> u32 {
    events(db, id)
        .iter()
        .filter(|e| e.kind == "format_fix")
        .count() as u32
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct History {
    /// The checks the last push passed.
    pub checks: Option<String>,
    /// Each repair and what caused it, oldest first.
    pub repairs: Vec<String>,
}

impl History {
    pub(super) fn read(db: &Arc<Database>, id: &str) -> History {
        let mut out = History::default();
        for e in &events(db, id) {
            let d = detail(e);
            match e.kind.as_str() {
                "checks" => out.checks = d["text"].as_str().map(str::to_string),
                "syntax_rejected" => out
                    .repairs
                    .push("syntax check caught a parse error, coder repaired it".into()),
                "format_fix" => {
                    let files = d["files"].as_array().map_or(0, Vec::len);
                    out.repairs.push(format!(
                        "format check failed, {} fixed from its diff with no model",
                        counted(files, "file")
                    ));
                }
                "fix_attempt" => out.repairs.push(format!(
                    "CI failed ({}), coder repaired it",
                    d["failed"].as_str().unwrap_or("check not named")
                )),
                _ => {}
            }
        }
        out
    }

    /// The lines a task comment carries; empty when nothing was recorded.
    pub(super) fn lines(&self) -> String {
        let mut out = String::new();
        if let Some(checks) = &self.checks {
            out.push_str(&format!("Checks before the push: {checks}\n"));
        }
        if !self.repairs.is_empty() {
            out.push_str(&format!(
                "Repairs ({}): {}\n",
                self.repairs.len(),
                self.repairs.join("; ")
            ));
        }
        out
    }
}
