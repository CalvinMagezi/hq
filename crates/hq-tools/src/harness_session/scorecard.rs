//! Read-only `helper_scorecard` tool: per-harness reliability, effectiveness, friction, and cost
//! metrics over a rolling window, plus plain-language `agent_host.routing` suggestions for the
//! owner to review. Never mutates `config.yaml`.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_core::config::{HqConfig, RoutingConfig};
use hq_db::Database;
use hq_db::helper_scorecard::{DEFAULT_WINDOW_DAYS, MAX_WINDOW_DAYS, ScorecardRow};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

use super::choose::{RELIABILITY_MIN_RUNS, demotion_reason};
use super::{Purpose, spec};

/// Config key under `agent_host.routing` for a given session purpose.
fn routing_key(purpose: &str) -> &'static str {
    match purpose {
        "code" => "code",
        "research" => "research",
        "review" => "review",
        _ => "general",
    }
}

/// Concrete, plain-language `agent_host.routing` suggestions derived from `rows` and the owner's
/// current `routing` order. Never mutates config.
pub fn routing_suggestions(rows: &[ScorecardRow], routing: &RoutingConfig) -> Vec<String> {
    let mut by_purpose: BTreeMap<&str, Vec<&ScorecardRow>> = BTreeMap::new();
    for r in rows {
        by_purpose.entry(r.purpose.as_str()).or_default().push(r);
    }

    let mut suggestions = Vec::new();
    for (purpose, group) in by_purpose {
        let key = routing_key(purpose);
        let order = routing.order_for(purpose);
        let rank_of = |harness: &str| -> usize {
            let canon = spec::canonical_name(harness);
            order
                .iter()
                .position(|n| spec::canonical_name(n) == canon)
                .unwrap_or(usize::MAX)
        };

        // Best reliable alternative in this purpose (with enough runs).
        let best_reliable = group
            .iter()
            .copied()
            .filter(|r| r.total_runs >= RELIABILITY_MIN_RUNS && demotion_reason(r).is_none())
            .min_by(|a, b| {
                let a_fail = a.crash_rate.max(a.zero_diff_exit_rate);
                let b_fail = b.crash_rate.max(b.zero_diff_exit_rate);
                a_fail
                    .total_cmp(&b_fail)
                    .then_with(|| b.report_done_rate.total_cmp(&a.report_done_rate))
                    .then_with(|| rank_of(&a.harness).cmp(&rank_of(&b.harness)))
            });

        // 1. Flag unreliable lanes (matching choose.rs bounded demotion thresholds).
        for row in &group {
            let Some(why) = demotion_reason(row) else {
                continue;
            };
            let mut line = if let Some(alt) = best_reliable
                && alt.harness != row.harness
            {
                format!(
                    "For {purpose} work, consider moving {} below {} in agent_host.routing.{key}: {} had {why} ({} had {:.0}% crashes and {:.0}% zero-diff exits across {} runs).",
                    row.harness,
                    alt.harness,
                    row.harness,
                    alt.harness,
                    alt.crash_rate * 100.0,
                    alt.zero_diff_exit_rate * 100.0,
                    alt.total_runs
                )
            } else {
                format!(
                    "For {purpose} work, {} had {why}; review its setup before keeping it near the front of agent_host.routing.{key}.",
                    row.harness
                )
            };
            if row.auth_quota_sandbox_failures > 0 {
                line.push_str(&format!(
                    " Recorded {} auth, quota, or sandbox failure(s) in this window.",
                    row.auth_quota_sandbox_failures
                ));
            }
            suggestions.push(line);
        }

        // 2. If the current top reliable lane is clearly outperformed on report_done_rate by a
        // lower-ranked reliable lane (by at least 20 percentage points, with >=3 runs each), note it.
        let mut reliable_ranked: Vec<&ScorecardRow> = group
            .iter()
            .copied()
            .filter(|r| r.total_runs >= RELIABILITY_MIN_RUNS && demotion_reason(r).is_none())
            .collect();
        reliable_ranked.sort_by_key(|r| rank_of(&r.harness));
        if let Some(top) = reliable_ranked.first().copied()
            && let Some(better) = reliable_ranked
                .iter()
                .skip(1)
                .copied()
                .filter(|r| {
                    r.report_done_rate - top.report_done_rate >= 0.20
                        && r.non_crash_rate >= top.non_crash_rate
                })
                .max_by(|a, b| a.report_done_rate.total_cmp(&b.report_done_rate))
        {
            suggestions.push(format!(
                "For {purpose} work, consider putting {} ahead of {} in agent_host.routing.{key}: {} reported done on {:.0}% of {} runs compared to {:.0}% over {} runs for {}.",
                better.harness,
                top.harness,
                better.harness,
                better.report_done_rate * 100.0,
                better.total_runs,
                top.report_done_rate * 100.0,
                top.total_runs,
                top.harness
            ));
        }
    }

    suggestions
}

/// Format scorecard rows and routing suggestions into the structured tool response.
pub fn format_report(
    rows: &[ScorecardRow],
    window_days: u32,
    purpose_filter: Option<&str>,
    routing: &RoutingConfig,
) -> Value {
    let formatted_rows: Vec<Value> = rows
        .iter()
        .map(|r| {
            let reason = demotion_reason(r);
            json!({
                "harness": r.harness,
                "purpose": r.purpose,
                "reliability": {
                    "total_runs": r.total_runs,
                    "crashed_runs": r.crashed_runs,
                    "crash_rate": r.crash_rate,
                    "non_crash_rate": r.non_crash_rate,
                    "zero_diff_exit_runs": r.zero_diff_exit_runs,
                    "zero_diff_exit_rate": r.zero_diff_exit_rate,
                    "auth_quota_sandbox_failures": r.auth_quota_sandbox_failures,
                    "demoted": reason.is_some(),
                    "demotion_reason": reason,
                },
                "effectiveness": {
                    "report_done_count": r.report_done_count,
                    "report_done_rate": r.report_done_rate,
                    "total_commits": r.total_commits,
                    "commits_per_session": r.commits_per_session,
                    "reviewed_tasks": r.reviewed_tasks,
                    "first_pass_review_passes": r.first_pass_review_passes,
                    "first_pass_review_pass_rate": r.first_pass_review_pass_rate,
                },
                "friction_and_cost": {
                    "policy_escalations": r.policy_escalations,
                    "policy_escalations_per_session": r.policy_escalations_per_session,
                    "median_dialog_wait_ms": r.median_dialog_wait_ms,
                    "completed_runs": r.completed_runs,
                    "total_tokens": r.total_tokens,
                    "total_cost_usd": r.total_cost_usd,
                    "tokens_per_completed_task": r.tokens_per_completed_task,
                    "cost_usd_per_completed_task": r.cost_usd_per_completed_task,
                },
            })
        })
        .collect();

    let suggestions = routing_suggestions(rows, routing);
    let note = if rows.is_empty() {
        "Read-only report. No helper runs recorded in this window; nothing was changed."
    } else if suggestions.is_empty() {
        "Read-only report. No routing changes suggested from the current window; nothing was changed."
    } else {
        "Read-only report. Review these suggestions before editing agent_host.routing in config.yaml; nothing was changed."
    };

    json!({
        "window_days": window_days,
        "purpose_filter": purpose_filter,
        "rows": formatted_rows,
        "routing_suggestions": suggestions,
        "note": note,
    })
}

/// The builder lanes' record on the owner's own work: first-push CI green and red on approved
/// work, reviews that sent it back, and the bounded score routing uses as a tie-break.
fn builds_json(rows: &[hq_db::builder_outcomes::LaneBuilds]) -> Value {
    Value::Array(
        rows.iter()
            .map(|l| {
                json!({
                    "harness": l.harness,
                    "first_ci_green": l.green,
                    "first_ci_red": l.red,
                    "sent_back_by_review": l.rework,
                    "score": l.score,
                    "counts_in_routing": l.green + l.red + l.rework >= hq_db::review_outcomes::MIN_SAMPLES,
                })
            })
            .collect(),
    )
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

pub struct HelperScorecardTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for HelperScorecardTool {
    fn name(&self) -> &str {
        "helper_scorecard"
    }

    fn description(&self) -> &str {
        "Read-only rolling scorecard of coding and general helpers grouped by harness and purpose: reliability (runs, non-crash rate, zero-diff exit rate, auth/quota/sandbox failures), effectiveness (report_done rate, commits per session, first-pass review pass rate), friction and cost (policy escalations per session, median dialog wait, tokens and cost per completed task), plus plain-language agent_host.routing suggestions for the owner to review, and `builds`: how each builder lane fared on the owner's own work (first-push CI result, reviews that sent it back) with the score routing uses as a tie-break. Never edits config.yaml."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("Scorecard of how reliable past agent runs were, with routing suggestions")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "days": {
                    "type": "integer",
                    "description": "Rolling window in days (default 30, clamped to 1..=3650)."
                },
                "purpose": {
                    "type": "string",
                    "enum": ["code", "research", "review", "monitor", "general"],
                    "description": "Optional purpose filter."
                }
            }
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let days = args
            .get("days")
            .and_then(Value::as_u64)
            .map(|d| d.clamp(1, u64::from(MAX_WINDOW_DAYS)) as u32)
            .unwrap_or(DEFAULT_WINDOW_DAYS);

        let purpose = match args.get("purpose").and_then(Value::as_str).map(str::trim) {
            None | Some("") => None,
            Some(p) => Some(Purpose::parse(p)?.as_str().to_string()),
        };

        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let rows =
                db.with_conn(|c| hq_db::helper_scorecard::rollup(c, days, purpose.as_deref()))?;
            let routing = match HqConfig::load_cached() {
                Ok(c) => c.agent_host.routing,
                Err(e) => {
                    tracing::warn!(error = %e, "config did not load, routing suggestions use the built-in order");
                    Default::default()
                }
            };
            let mut report = format_report(&rows, days, purpose.as_deref(), &routing);
            if purpose.as_deref().is_none_or(|p| p == "code") {
                let builds = db
                    .with_conn(|c| hq_db::builder_outcomes::rollup(c, now_secs(), days))
                    .unwrap_or_default();
                report["builds"] = builds_json(&builds);
            }
            Ok(report)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builds_list_says_whether_a_lane_has_enough_outcomes_to_count() {
        let rows = [hq_db::builder_outcomes::LaneBuilds {
            harness: "codex".into(),
            green: 2,
            red: 0,
            rework: 0,
            score: 0,
        }];
        let v = builds_json(&rows);
        assert_eq!(v[0]["harness"], "codex");
        assert_eq!(v[0]["counts_in_routing"], false);
    }

    fn row(
        harness: &str,
        purpose: &str,
        total_runs: u64,
        crash_rate: f64,
        zero_diff_exit_rate: f64,
        report_done_rate: f64,
        auth_quota_sandbox_failures: u64,
    ) -> ScorecardRow {
        ScorecardRow {
            harness: harness.into(),
            purpose: purpose.into(),
            total_runs,
            crashed_runs: (total_runs as f64 * crash_rate).round() as u64,
            crash_rate,
            non_crash_rate: 1.0 - crash_rate,
            zero_diff_exit_runs: (total_runs as f64 * zero_diff_exit_rate).round() as u64,
            zero_diff_exit_rate,
            auth_quota_sandbox_failures,
            report_done_count: (total_runs as f64 * report_done_rate).round() as u64,
            report_done_rate,
            total_commits: total_runs,
            commits_per_session: 1.0,
            reviewed_tasks: 2,
            first_pass_review_passes: 2,
            first_pass_review_pass_rate: Some(1.0),
            policy_escalations: 1,
            policy_escalations_per_session: 1.0 / total_runs.max(1) as f64,
            median_dialog_wait_ms: Some(1500),
            completed_runs: total_runs,
            total_tokens: 10_000,
            total_cost_usd: 0.25,
            tokens_per_completed_task: Some(10_000.0 / total_runs.max(1) as f64),
            cost_usd_per_completed_task: Some(0.25 / total_runs.max(1) as f64),
        }
    }

    #[test]
    fn formats_metrics_and_suggests_demoting_unreliable_lane() {
        let rows = vec![
            row("claude-code", "code", 5, 0.60, 0.20, 0.40, 2),
            row("codex", "code", 6, 0.0, 0.0, 1.0, 0),
        ];
        let routing = RoutingConfig::default();
        let report = format_report(&rows, 30, None, &routing);

        assert_eq!(report["window_days"], 30);
        assert_eq!(report["rows"].as_array().unwrap().len(), 2);
        assert_eq!(report["rows"][0]["reliability"]["demoted"], true);
        assert_eq!(report["rows"][1]["reliability"]["demoted"], false);

        let suggestions = report["routing_suggestions"].as_array().unwrap();
        assert_eq!(suggestions.len(), 1);
        let text = suggestions[0].as_str().unwrap();
        assert!(text.contains("agent_host.routing.code"), "{text}");
        assert!(text.contains("claude-code"), "{text}");
        assert!(text.contains("codex"), "{text}");
        assert!(
            text.contains("2 auth, quota, or sandbox failure(s)"),
            "{text}"
        );
        assert!(
            report["note"]
                .as_str()
                .unwrap()
                .contains("nothing was changed")
        );
    }

    #[test]
    fn suggests_promoting_reliable_lane_with_much_higher_completion_rate() {
        let rows = vec![
            row("claude-code", "code", 5, 0.0, 0.0, 0.40, 0),
            row("codex", "code", 5, 0.0, 0.0, 0.80, 0),
        ];
        let routing = RoutingConfig::default();
        let suggestions = routing_suggestions(&rows, &routing);
        assert_eq!(suggestions.len(), 1);
        assert!(suggestions[0].contains("putting codex ahead of claude-code"));
        assert!(suggestions[0].contains("agent_host.routing.code"));
    }

    #[test]
    fn empty_report_gives_clear_read_only_note_and_no_suggestions() {
        let report = format_report(&[], 14, Some("review"), &RoutingConfig::default());
        assert_eq!(report["window_days"], 14);
        assert_eq!(report["purpose_filter"], "review");
        assert!(report["rows"].as_array().unwrap().is_empty());
        assert!(report["routing_suggestions"].as_array().unwrap().is_empty());
        assert!(
            report["note"]
                .as_str()
                .unwrap()
                .contains("Read-only report")
        );
    }

    #[tokio::test]
    async fn tool_is_read_only_and_rejects_unknown_purpose() {
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = HelperScorecardTool { db };
        assert_eq!(tool.name(), "helper_scorecard");
        assert!(tool.is_read_only());
        assert_eq!(tool.category(), "harness");

        let ok = tool.execute(json!({})).await.unwrap();
        assert_eq!(ok["window_days"], 30);
        assert!(ok["rows"].as_array().unwrap().is_empty());

        let err = tool.execute(json!({ "purpose": "bogus" })).await;
        assert!(err.is_err());
    }
}
