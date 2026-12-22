//! `task_verify`: a different agent checks work another agent handed over, and either finishes it
//! or sends it back with what to fix. The one who did the work cannot be that agent: the
//! verdict is refused for anyone who held a lease on the task, moved it along, or shares the
//! session of one who did. Built on the verdict record every other verification uses
//! (`hq_db::tasks::record_verdict`, `send_back`), so a verdict made here reads the same as
//! one HQ's own verifier makes, and shows up in the same audit.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::sync::Arc;

use super::json::*;
use super::tools_lease::{lease_actor, proved_actor};
use super::verify::contract_of;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

/// Longest evidence line kept per check, and longest feedback.
const EVIDENCE_CHARS: usize = 600;
const FEEDBACK_CHARS: usize = 2000;

pub(super) struct TaskVerifyTool {
    pub(super) db: Arc<Database>,
}

struct Check {
    result: String,
    evidence: String,
}

fn clean(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn checks_arg(args: &Value) -> Result<Vec<Check>> {
    let Some(items) = args.get("checks").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(items) = items.as_array() else {
        bail!("checks must be a list of {{result, evidence}} in the order of the Acceptance list");
    };
    items
        .iter()
        .enumerate()
        .map(|(n, item)| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
            let result = text("result").trim().to_ascii_lowercase();
            if result != t::VERDICT_PASS && result != t::VERDICT_FAIL {
                bail!("check {} needs result pass or fail", n + 1);
            }
            Ok(Check {
                result,
                evidence: clean(text("evidence"), EVIDENCE_CHARS),
            })
        })
        .collect()
}

/// How independent the verifier is of the sessions that worked the task, by what HQ can see: a
/// different harness is stronger than a different session of the same one.
fn independence_of(workers: &[t::WorkSession], harness: &str) -> &'static str {
    let harness = harness.trim().to_ascii_lowercase();
    let theirs: Vec<String> = workers
        .iter()
        .map(|w| w.harness.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    if !harness.is_empty() && !theirs.is_empty() && !theirs.contains(&harness) {
        "different_harness"
    } else {
        "different_session"
    }
}

#[async_trait]
impl HqTool for TaskVerifyTool {
    fn name(&self) -> &str {
        "task_verify"
    }
    fn description(&self) -> &str {
        "Check another agent's finished work: verdict pass completes it, send_back returns it with \
         feedback. The task must be ready_for_review, and you must not have worked on it or share a \
         session with who did. With an Acceptance list, give one check per criterion in order: \
         {result: pass|fail, evidence}. Look at the work yourself first. Tier 2 work stays for the owner. \
         Find work with work_board."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Internal id or display id (id and task_id both work)" },
                "verdict": { "type": "string", "enum": ["pass", "send_back"] },
                "summary": { "type": "string", "description": "What you checked and found, for the record. Required for pass." },
                "checks": {
                    "type": "array",
                    "description": "One entry per Acceptance criterion, in order: {result: pass|fail, evidence}",
                    "items": { "type": "object" }
                },
                "feedback": { "type": "string", "description": "send_back: what is wrong and what to fix, for the worker" },
                "actor": { "type": "string", "description": "Your name. Optional for a key HQ can name." },
                "harness": { "type": "string", "description": "The tool you run in, for example codex or gemini-cli" },
                "session_ref": { "type": "string", "description": "Your own session id, if you have one" }
            },
            "required": ["task_id", "verdict"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some(
            "verify another agent's work, review and complete a task, send a task back with feedback, independent check",
        )
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let task_id = task_ref(&args)?;
        let verdict = arg_str(&args, "verdict");
        if verdict != "pass" && verdict != "send_back" {
            bail!("verdict must be pass or send_back");
        }
        let summary = clean(&arg_str(&args, "summary"), FEEDBACK_CHARS);
        let feedback = clean(&arg_str(&args, "feedback"), FEEDBACK_CHARS);
        let checks = checks_arg(&args)?;
        if verdict == "pass" && summary.is_empty() {
            bail!("a pass needs a summary of what you checked");
        }
        if verdict == "send_back" && feedback.is_empty() {
            bail!("send_back needs feedback: what is wrong and what the worker should fix");
        }
        let mut named = arg_str(&args, "actor");
        if named.trim().is_empty() {
            named = proved_actor(&args).unwrap_or_default();
        }
        if named.trim().is_empty() {
            bail!("actor is required: name yourself, for example your agent name");
        }
        let verifier = lease_actor(&args, &named)?;
        let harness = arg_str(&args, "harness");
        let handles: Vec<String> = [
            arg_str(&args, "session_ref"),
            arg_str(&args, hq_db::actors::SESSION_ARG),
            super::tools_lease::native_session(&args).unwrap_or_default(),
        ]
        .into_iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
        let caller = crate::harness_session::caller_session(&args).map(str::to_string);

        self.db
            .call_waiting(hq_db::pool::INTERACTIVE_WAIT, move |c| {
                let task = t::get_task(c, &task_id)?
                    .ok_or_else(|| anyhow::anyhow!("no task '{task_id}'"))?;
                crate::a2a::check_task_access(c, caller.as_deref(), &task.id)?;
                t::in_write_tx(c, |c| {
                    verify_in_tx(
                        c, &task.id, &verifier, &harness, &handles, &verdict, &summary, &feedback,
                        &checks,
                    )
                })
            })
            .await
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_in_tx(
    c: &rusqlite::Connection,
    task_id: &str,
    verifier: &str,
    harness: &str,
    handles: &[String],
    verdict: &str,
    summary: &str,
    feedback: &str,
    checks: &[Check],
) -> Result<Value> {
    let task = t::get_task(c, task_id)?.ok_or_else(|| anyhow::anyhow!("task vanished"))?;
    if task.status != t::STATUS_READY_FOR_REVIEW {
        bail!(
            "{} is {}, not ready_for_review: there is nothing to verify until its worker hands it over",
            task.display_id,
            task.status
        );
    }
    let cfg = t::verification_policy(c)?;
    let tier = t::task_tier(c, &task, &cfg)?;
    let leases = t::list_work_sessions(c, &task.id, 50)?;
    // The same session under another name is still the same worker.
    let shares_session = leases.iter().any(|w| {
        handles.iter().any(|h| {
            (!w.external_session_ref.is_empty() && w.external_session_ref == *h)
                || w.harness_session_id.as_deref() == Some(h.as_str())
        })
    });
    if shares_session {
        bail!(
            "you share a session with one who worked {}; a different agent has to verify it",
            task.display_id
        );
    }
    let independence = independence_of(&leases, harness);

    let contract = contract_of(&task.description);
    let mut observations = vec![json!({
        "id": "s",
        "source": format!("agent:{verifier}"),
        "fact": if summary.is_empty() { feedback } else { summary },
    })];
    let mut criteria = Vec::new();
    if !contract.criteria.is_empty() {
        if checks.len() != contract.criteria.len() {
            bail!(
                "{} lists {} acceptance criteria; give one check for each, in this order: {}",
                task.display_id,
                contract.criteria.len(),
                contract
                    .criteria
                    .iter()
                    .enumerate()
                    .map(|(n, c)| format!("{}. {c}", n + 1))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
        for (n, (criterion, check)) in contract.criteria.iter().zip(checks).enumerate() {
            if verdict == "pass" && check.result != t::VERDICT_PASS {
                bail!(
                    "criterion {} ({criterion}) failed; use verdict send_back with feedback",
                    n + 1
                );
            }
            if verdict == "pass" && check.evidence.is_empty() {
                bail!("criterion {} needs the evidence you saw", n + 1);
            }
            let id = format!("c{}", n + 1);
            observations.push(json!({
                "id": id,
                "source": format!("agent:{verifier}"),
                "fact": check.evidence,
            }));
            criteria.push(json!({
                "text": criterion,
                "result": check.result,
                "observation_ids": [id],
            }));
        }
    }
    let observations = Value::Array(observations);
    let criteria = Value::Array(criteria);
    let passing = verdict == "pass";
    // A tier 2 task is never finished by an agent: the verdict is recorded and the owner decides.
    let applies = passing && tier < t::MAX_TIER;
    let recorded = t::record_verdict(
        c,
        &t::NewVerdict {
            task_id: &task.id,
            artifact: "none",
            contract_hash: &contract.hash,
            tier,
            verdict: if passing {
                t::VERDICT_PASS
            } else {
                t::VERDICT_FAIL
            },
            level: t::LEVEL_PEER,
            verifier,
            independence,
            observations: &observations,
            criteria: &criteria,
            reasons: if passing { summary } else { feedback },
            applied: applies,
            canary: false,
            submission: None,
            waiting_for: if passing {
                (!applies).then_some(t::WAIT_OWNER)
            } else {
                Some(t::WAIT_WORKER)
            },
            verifier_config: "peer-agent",
        },
    )?;

    if !passing {
        let reworked = t::send_back(c, &task.id, verifier, feedback, cfg.max_attempts)?;
        let (returned, escalated) = match reworked {
            t::Reworked::Returned { rejections } => (rejections, false),
            t::Reworked::Escalated { rejections } => (rejections, true),
        };
        let task = t::get_task(c, &task.id)?.ok_or_else(|| anyhow::anyhow!("task vanished"))?;
        return Ok(json!({
            "sent_back": true,
            "escalated_to_owner": escalated,
            "returns": returned,
            "verdict_id": recorded.id,
            "task": task_json(&task),
        }));
    }

    if !applies {
        t::add_comment(
            c,
            &task.id,
            verifier,
            &format!(
                "Verified by {verifier} (independent agent): {summary}\nThis is a tier {tier} task, so it stays ready_for_review for the owner to finish."
            ),
            None,
        )?;
        return Ok(json!({
            "completed": false,
            "waiting_for": "owner",
            "reason": format!("tier {tier} work is finished by the owner; your verdict is recorded"),
            "verdict_id": recorded.id,
            "task": task_json(&task),
        }));
    }
    let ctx = t::WriteCtx {
        actor: Some(verifier),
        verdict_id: Some(&recorded.id),
        ..Default::default()
    };
    let patch = t::TaskPatch {
        status: Some(t::STATUS_COMPLETE.to_string()),
        ..Default::default()
    };
    let done = t::update_task_as(c, &task.id, &patch, Some(t::STATUS_READY_FOR_REVIEW), &ctx)?;
    t::add_comment(
        c,
        &task.id,
        verifier,
        &format!("Verified by {verifier} (independent agent, {independence}): {summary}"),
        None,
    )?;
    Ok(json!({
        "completed": true,
        "independence": independence,
        "verdict_id": recorded.id,
        "task": task_json(&done),
    }))
}
