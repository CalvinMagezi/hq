//! The approval census (Phase 0 of the one-assistant plan): which kinds of call ask the owner,
//! how often, and what the owner answers. Counts only, read on this device from the approval
//! records; no message text and no model. `hq approvals census` prints it.
//!
//! The census exists to settle one question before anything is built: is approval spam mostly
//! calls that could simply run (reads), or calls that deserve a person (outward and
//! irreversible ones)?

use hq_tool_api::traits::{self, Trait};
use std::collections::BTreeMap;

use hq_db::owner_approvals::{Outcome, Request, Why};
use serde::Serialize;
use serde_json::Value;

use super::{Zone, fetch_site, zone_of};

/// What kind of thing a call does, for the owner's question "which of these did I need to see".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalClass {
    /// A read that goes to another site (a page fetch, a search).
    OutboundRead,
    /// A read inside HQ or the owner's accounts that asked only because the chat had read
    /// something untrusted earlier, never because the tool itself changes anything.
    InHqRead,
    /// A shell command or a file edit on the owner's machine.
    LocalChange,
    /// Something sent, spent, published or deleted: outward or hard to undo.
    Outward,
    /// A change to HQ itself: settings, skills, updates, watches.
    HqSettings,
}

impl ApprovalClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::OutboundRead => "Outbound reads (fetch, search)",
            Self::InHqRead => "Reads inside HQ that asked only because of earlier untrusted text",
            Self::LocalChange => "Commands and file edits on this machine",
            Self::Outward => "Outward or irreversible (send, publish, delete)",
            Self::HqSettings => "Changes to HQ itself",
        }
    }
}

/// The class of a call by its tool and arguments.
pub fn classify(tool: &str, args: &Value) -> ApprovalClass {
    // One card for several calls counts as its heaviest step, not as the tool that carries them.
    if tool == hq_tools::run_steps::TOOL
        && let Ok(steps) = hq_tools::run_steps::parse(args)
        && let Some(class) = steps.iter().map(|s| classify(&s.tool, &s.args)).max()
    {
        return class;
    }
    if traits::has(tool, Trait::Outward) {
        return ApprovalClass::Outward;
    }
    match zone_of(tool) {
        Zone::C => ApprovalClass::HqSettings,
        Zone::B => ApprovalClass::LocalChange,
        // Not a tool that asks by itself: it asked because the chat had read untrusted text.
        Zone::A if fetch_site(tool, args).is_some() => ApprovalClass::OutboundRead,
        Zone::A => ApprovalClass::InHqRead,
    }
}

/// How one class went.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ClassCounts {
    pub asked: usize,
    pub approved: usize,
    pub declined: usize,
    pub expired: usize,
    pub waiting: usize,
    /// Asked only because the chat had read untrusted text; nothing in the tool itself asks.
    pub taint_only: usize,
}

impl ClassCounts {
    /// Of the requests the owner answered, the share they approved. `None` when none were answered.
    pub fn approval_rate(&self) -> Option<f64> {
        let answered = self.approved + self.declined;
        (answered > 0).then(|| self.approved as f64 / answered as f64)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Census {
    pub days: i64,
    pub total: usize,
    /// Requests that asked only because of taint (recorded since the reason was kept).
    pub taint_only: usize,
    /// Requests asked in a chat that had read untrusted text, whatever else made them ask.
    pub in_tainted_chat: usize,
    /// Requests from before the reason was recorded, so neither count above can include them.
    pub reason_unrecorded: usize,
    pub by_class: BTreeMap<ApprovalClass, ClassCounts>,
    /// Requests per tool, most asked first.
    pub by_tool: Vec<(String, usize)>,
    /// The class with the most requests, when there were any.
    pub biggest: Option<ApprovalClass>,
}

/// Counts `requests` by class, outcome and tool.
pub fn tally(days: i64, requests: &[Request]) -> Census {
    let mut by_class: BTreeMap<ApprovalClass, ClassCounts> = BTreeMap::new();
    let mut tools: BTreeMap<&str, usize> = BTreeMap::new();
    for r in requests {
        let c = by_class.entry(classify(&r.tool, &r.args)).or_default();
        c.asked += 1;
        if r.why == Why::Taint {
            c.taint_only += 1;
        }
        match r.outcome {
            Outcome::Approved => c.approved += 1,
            Outcome::Declined => c.declined += 1,
            Outcome::Expired => c.expired += 1,
            Outcome::Waiting => c.waiting += 1,
        }
        *tools.entry(r.tool.as_str()).or_default() += 1;
    }
    let mut by_tool: Vec<(String, usize)> =
        tools.into_iter().map(|(t, n)| (t.to_string(), n)).collect();
    by_tool.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let biggest = by_class
        .iter()
        .max_by_key(|(class, c)| (c.asked, std::cmp::Reverse(**class)))
        .map(|(class, _)| *class);
    Census {
        days,
        total: requests.len(),
        taint_only: requests.iter().filter(|r| r.why == Why::Taint).count(),
        in_tainted_chat: requests.iter().filter(|r| r.tainted).count(),
        reason_unrecorded: requests.iter().filter(|r| r.why == Why::Unknown).count(),
        by_class,
        by_tool,
        biggest,
    }
}

/// The census for the last `days` days.
pub fn census(db: &hq_db::Database, days: i64) -> anyhow::Result<Census> {
    let days = days.max(1);
    Ok(tally(days, &hq_db::owner_approvals::since(db, days)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req(tool: &str, args: Value, outcome: Outcome) -> Request {
        Request {
            tool: tool.into(),
            args,
            asked_at: "2026-11-30 10:00:00".into(),
            outcome,
            why: Why::Unknown,
            tainted: false,
        }
    }

    #[test]
    fn calls_fall_into_the_class_a_person_would_name() {
        let none = json!({});
        assert_eq!(classify("git_pr", &none), ApprovalClass::Outward);
        assert_eq!(classify("task_delete", &none), ApprovalClass::Outward);
        assert_eq!(classify("bash", &none), ApprovalClass::LocalChange);
        assert_eq!(classify("edit_file", &none), ApprovalClass::LocalChange);
        assert_eq!(classify("watch_create", &none), ApprovalClass::HqSettings);
        assert_eq!(
            classify("web_fetch", &json!({"url": "https://example.com/a"})),
            ApprovalClass::OutboundRead
        );
        assert_eq!(classify("vault_read", &none), ApprovalClass::InHqRead);
        let batch = json!({"steps": [
            {"tool": "list_dir", "args": {"path": "."}},
            {"tool": "bash", "args": {"command": "make"}},
        ]});
        assert_eq!(classify("run_steps", &batch), ApprovalClass::LocalChange);
    }

    #[test]
    fn the_tally_counts_each_outcome_and_names_the_biggest_class() {
        let fetch = json!({"url": "https://example.com/a"});
        let rows = vec![
            req("web_fetch", fetch.clone(), Outcome::Approved),
            req("web_fetch", fetch.clone(), Outcome::Approved),
            req("web_fetch", fetch, Outcome::Expired),
            req("bash", json!({}), Outcome::Declined),
            req("git_pr", json!({}), Outcome::Approved),
        ];
        let c = tally(7, &rows);
        assert_eq!(c.total, 5);
        assert_eq!(c.biggest, Some(ApprovalClass::OutboundRead));
        let reads = &c.by_class[&ApprovalClass::OutboundRead];
        assert_eq!((reads.asked, reads.approved, reads.expired), (3, 2, 1));
        assert_eq!(reads.approval_rate(), Some(1.0));
        assert_eq!(
            c.by_class[&ApprovalClass::LocalChange].approval_rate(),
            Some(0.0)
        );
        assert_eq!(c.by_tool[0], ("web_fetch".to_string(), 3));
    }

    #[test]
    fn taint_counts_use_the_recorded_reason_not_the_tool_name() {
        let ask = |tool: &str, why: Why, tainted: bool| Request {
            why,
            tainted,
            ..req(
                tool,
                json!({"url": "https://example.com/a"}),
                Outcome::Approved,
            )
        };
        let rows = vec![
            ask("bash", Why::Policy, true),
            ask("web_fetch", Why::Taint, true),
            ask("web_fetch", Why::Taint, true),
            ask("vault_read", Why::Unknown, false),
        ];
        let c = tally(7, &rows);
        assert_eq!(c.taint_only, 2);
        assert_eq!(c.in_tainted_chat, 3);
        assert_eq!(c.reason_unrecorded, 1);
        assert_eq!(c.by_class[&ApprovalClass::OutboundRead].taint_only, 2);
        assert_eq!(c.by_class[&ApprovalClass::LocalChange].taint_only, 0);
    }

    #[test]
    fn an_empty_week_has_no_biggest_class() {
        let c = tally(7, &[]);
        assert_eq!(c.total, 0);
        assert!(c.biggest.is_none());
        assert!(ClassCounts::default().approval_rate().is_none());
    }
}
