//! The numbers "How we will know" in docs/plans/remote-driven-teams.md asks for, read from a
//! task's or a team's event log: how long dialogs waited, how many the owner had to answer and
//! how many a policy or Drive settled, how long hosts were silent, and how much work got done.
//! Counts and times only: no dialog text, so reading them taints nothing.

use super::events::{Reader, Scope, sessions_in};
use super::*;
use async_trait::async_trait;
use hq_tool_api::registry::HqTool;
use std::collections::BTreeMap;

/// Most events one report reads.
const MAX_EVENTS: usize = 100_000;

fn detail(e: &hq_db::session_events::StreamEvent) -> Value {
    e.detail
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or(Value::Null)
}

fn percentile(sorted: &[i64], p: usize) -> Option<i64> {
    if sorted.is_empty() {
        return None;
    }
    Some(sorted[(sorted.len() * p / 100).min(sorted.len() - 1)])
}

/// The report for every session `scope` names that `reader` may see.
pub fn report(db: &Arc<Database>, scope: &Scope, reader: &Reader) -> Result<Value> {
    let sessions = sessions_in(db, scope, reader)?;
    let ids = sessions.clone();
    let events = db.with_conn(move |c| hq_db::session_events::after(c, 0, &ids, MAX_EVENTS))?;
    let kind = |k: &str| events.iter().filter(|e| e.kind == k).count();

    let mut waits: Vec<i64> = events
        .iter()
        .filter(|e| e.kind == "unblocked")
        .filter_map(|e| detail(e)["blocked_ms"].as_i64())
        .collect();
    waits.sort_unstable();

    let mut by_owner = 0;
    let mut automatic: BTreeMap<String, usize> = BTreeMap::new();
    for e in events.iter().filter(|e| e.kind == "answered") {
        let d = detail(e);
        if d["registered"] != true {
            continue;
        }
        match d["by"].as_str().unwrap_or("unknown") {
            "owner" => by_owner += 1,
            other => *automatic.entry(other.to_string()).or_default() += 1,
        }
    }

    let outcome = |o: &str| {
        events
            .iter()
            .filter(|e| e.kind == "policy_decision" && detail(e)["outcome"] == o)
            .count()
    };

    // A host's outage is written on each of its sessions: count it once per host and time.
    let mut outages: BTreeMap<(String, String), i64> = BTreeMap::new();
    for e in events.iter().filter(|e| e.kind == "host_back") {
        let d = detail(e);
        let host = d["host"].as_str().unwrap_or("?").to_string();
        outages
            .entry((host, e.created_at.clone()))
            .or_insert(d["minutes"].as_i64().unwrap_or(0));
    }
    let unreachable: std::collections::BTreeSet<(String, String)> = events
        .iter()
        .filter(|e| e.kind == "host_unreachable")
        .map(|e| {
            (
                detail(e)["host"].as_str().unwrap_or("?").to_string(),
                e.created_at.clone(),
            )
        })
        .collect();

    Ok(json!({
        "sessions": sessions.len(),
        "events": events.len(),
        "dialogs": {
            "blocked": kind("blocked") + kind("question"),
            "questions": kind("question"),
            "answered_by_owner": by_owner,
            "answered_automatically": automatic,
        },
        "waits": {
            "count": waits.len(),
            "median_ms": percentile(&waits, 50),
            "p90_ms": percentile(&waits, 90),
            "max_ms": waits.last(),
            "total_minutes": waits.iter().sum::<i64>() / 60_000,
        },
        "policy": {
            "allowed": outcome("allowed"),
            "denied": outcome("denied"),
            "escalated": outcome("escalated"),
            "escalated_breakdown": escalation_breakdown(&events),
        },
        "hosts": {
            "outages": unreachable.len(),
            "silent_minutes": outages.values().sum::<i64>(),
        },
        "work": {
            "finished_turns": kind("finished"),
            "commits": kind("commit"),
            "exits": kind("exited"),
        },
    }))
}

/// How much of the registry is old, for the owner's own chat only: a helper or a connector sees
/// its team, and these are the whole registry's counts. A count, never a deletion.
fn retention(db: &Arc<Database>, reader: &Reader, days: Option<u32>) -> Result<Value> {
    let Some(days) = days else {
        return Ok(Value::Null);
    };
    if reader.caller.is_some() || reader.connector {
        return Ok(json!({ "note": "retention counts are for the owner's chat only" }));
    }
    let r = db.with_conn(move |c| hq_db::session_retention::report(c, days))?;
    Ok(json!({
        "dry_run": true,
        "report": r,
        "note": "Nothing was deleted. Removing old rows waits for the owner's explicit yes."
    }))
}

/// Most reasons the escalation breakdown lists.
const MAX_REASONS: usize = 20;

/// A word of a command, as far as a breakdown may repeat it: the agent wrote it, so only a short
/// plain program or subcommand name is kept.
fn plain_word(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 24
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

/// Programs whose second word names what they do (`git push`, `cargo nextest`).
const TOOLS_WITH_SUBCOMMANDS: &[&str] = &[
    "git",
    "cargo",
    "gh",
    "go",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "docker",
    "kubectl",
    "terraform",
    "az",
    "make",
    "brew",
    "pip",
    "pip3",
    "uv",
    "rustup",
    "systemctl",
    "launchctl",
];

/// Why a policy left a dialog to the owner, in a few fixed words. The policy's own reasons are
/// matched; the one that names a command keeps its first two words when they are plain, so the
/// breakdown says "cargo nextest" and never a line the agent wrote.
fn escalation_reason(reason: &str) -> String {
    if let Some(named) = reason.strip_prefix("the policy does not name ") {
        let mut words = named.split_whitespace();
        let first = words.next().filter(|w| plain_word(w));
        let Some(first) = first else {
            return "does not name a command it can read".to_string();
        };
        // A subcommand is kept only after a tool that has them: any other second word is an
        // argument, which says nothing about the kind of command.
        let second = words
            .next()
            .filter(|w| TOOLS_WITH_SUBCOMMANDS.contains(&first) && plain_word(w));
        return match second {
            Some(second) => format!("does not name {first} {second}"),
            None => format!("does not name {first}"),
        };
    }
    for (needle, label) in [
        (
            "outside the session's folder",
            "path outside the session's folder",
        ),
        ("inline code", "inline code (sh -c, python -c, eval)"),
        ("cannot see", "hidden code (substitution or heredoc)"),
        ("another user", "runs as another user"),
        (
            "too long to read whole",
            "command cut short on screen (over 32 KB or its top scrolled off)",
        ),
        ("too long to judge", "command over 16 KB"),
        ("no one-time yes", "no one-time yes to pick"),
        ("could not answer", "answer did not take"),
        ("stayed open", "answer did not take"),
        ("could not be read", "command could not be read"),
    ] {
        if reason.contains(needle) {
            return label.to_string();
        }
    }
    "other".to_string()
}

/// The escalations by dialog kind and reason, most common first: what the owner is being asked
/// for, so a safe kind can be allowed or a risky one left alone knowingly. Counts and fixed
/// words, plus up to two plain command words (see `plain_word`).
fn escalation_breakdown(events: &[hq_db::session_events::StreamEvent]) -> Value {
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_reason: BTreeMap<(String, String), usize> = BTreeMap::new();
    for e in events.iter().filter(|e| e.kind == "policy_decision") {
        let d = detail(e);
        if d["outcome"] != "escalated" {
            continue;
        }
        let kind = d["kind"]
            .as_str()
            .filter(|k| matches!(*k, "command" | "edit" | "path"))
            .unwrap_or("unknown");
        *by_kind.entry(kind.to_string()).or_default() += 1;
        let why = escalation_reason(d["rule"].as_str().unwrap_or_default());
        *by_reason.entry((kind.to_string(), why)).or_default() += 1;
    }
    let mut ranked: Vec<((String, String), usize)> = by_reason.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let rest: usize = ranked.iter().skip(MAX_REASONS).map(|(_, n)| n).sum();
    let top: Vec<Value> = ranked
        .into_iter()
        .take(MAX_REASONS)
        .map(|((kind, why), count)| json!({ "kind": kind, "why": why, "count": count }))
        .collect();
    json!({ "by_kind": by_kind, "by_reason": top, "other_reasons": rest })
}

pub struct HarnessSessionStatsTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for HarnessSessionStatsTool {
    fn name(&self) -> &str {
        "harness_session_stats"
    }
    fn description(&self) -> &str {
        "How a team or a task's sessions went, from their event log: dialogs (how many, how many the owner answered, how many a command policy or Drive settled), how long dialogs waited (median, 90th percentile, longest, total), the policy's allows, denies and escalations (with the escalations broken down by dialog kind and reason, the list to read before widening a policy), host outages and silent minutes, and finished turns, commits and exits. With retention_days it also counts, for the owner's chat only, how much of the registry is that old (a dry run: nothing is deleted). Name session_ids, a task_id or a team, or none for every session you may see. Numbers only."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "session_ids": { "type": "array", "items": { "type": "string" } },
                "task_id": { "type": "string" },
                "team": { "type": "string", "description": "A root session id: every session in its team" },
                "retention_days": { "type": "integer", "description": "Also count how much of the whole registry is older than this many days (at least 7): ended sessions and their events. A count only, nothing is deleted; for the owner's chat only." }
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
        let scope = Scope::from_args(&args)?;
        let reader = Reader::of(&args);
        let retention_days = args
            .get("retention_days")
            .and_then(Value::as_u64)
            .map(|d| d.min(3650) as u32);
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = report(&db, &scope, &reader)?;
            out["retention"] = retention(&db, &reader, retention_days)?;
            Ok(out)
        })
        .await?
    }
}
