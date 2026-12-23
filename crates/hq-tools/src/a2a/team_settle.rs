//! A team that settles: the lead hears once.
//!
//! A lead opts its team in by delegating with `report: "when_settled"`
//! (`hq_db::teams::REPORT_WHEN_SETTLED`). From then on a worker's finished turn is held instead of
//! relayed to the lead (a screen tail per turn per worker filled the lead's context), and when the
//! last worker has finished or ended the lead gets one message: counts, each worker's own words
//! and the paths it named, and what needs a look. The roll-up note and the owner's card are made
//! by [`super::team_rollup`].
//!
//! Only finished turns are held. A worker that is blocked, asks for a command, exits or stops
//! still tells its lead at once, and a lead that is not running hears nothing held: the finished
//! turn falls to HQ's chat as before.

use anyhow::Result;
use chrono::Utc;
use hq_core::text::counted;
use hq_db::Database;
use hq_db::harness_sessions_registry::settle::{DoneReport, one_line};
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks as t;
use hq_db::teams::{self, Run};

use super::refused::{self, NotRun};

/// What `report_to_parent` returns for a report held for the settle message: not a message id.
pub const HELD: i64 = 0;

/// Longest line quoted from a helper, in characters.
const LINE_CHARS: usize = 220;
/// Most artifacts and unsure lines quoted per worker.
const MAX_ARTIFACTS: usize = 5;
const MAX_UNSURE: usize = 3;

/// How a worker ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Its turn ended, or it said `report_done`.
    Finished,
    /// Its task is blocked: it needs someone.
    Blocked,
    /// It is no longer running and never reported done (stopped, exited, orphaned).
    Ended(String),
}

/// One worker of a team, as the settle message and the roll-up read it. Every word in `summary`,
/// `artifacts` and `unsure` is the helper's own and was not checked.
#[derive(Debug, Clone)]
pub struct MemberResult {
    pub id: String,
    pub label: String,
    pub task: Option<String>,
    pub outcome: Outcome,
    pub summary: Option<String>,
    /// Whether the summary is the helper's `report_done` rather than its last checkpoint.
    pub said_done: bool,
    pub artifacts: Vec<String>,
    pub unsure: Vec<String>,
}

/// The vault note a team's roll-up is written to.
pub fn rollup_path(team_id: &str) -> String {
    format!("{}/rollup.md", teams::vault_folder(team_id))
}

fn plain(text: &str) -> String {
    one_line(&text.replace('`', "'"), LINE_CHARS)
}

/// The workers of a team (not its lead) and how each ended up.
pub fn results(c: &rusqlite::Connection, team: &teams::Row) -> Result<Vec<MemberResult>> {
    let root = team.root_session_id.as_deref().unwrap_or_default();
    let mut out = Vec::new();
    for m in teams::members(c, &team.id)? {
        if m.session_id == root {
            continue;
        }
        let task = match m.task_id.as_deref() {
            Some(id) => t::get_task(c, id)?,
            None => None,
        };
        let report: Option<DoneReport> = registry::settle::done_report(c, &m.session_id)?;
        let checkpoint = match m.task_id.as_deref() {
            Some(id) => t::latest_checkpoint(c, id)?.map(|cp| cp.summary),
            None => None,
        };
        let blocked = task
            .as_ref()
            .is_some_and(|task| task.status == t::STATUS_BLOCKED);
        let outcome = if blocked {
            Outcome::Blocked
        } else if report.is_some() || m.status == registry::STATUS_RUNNING {
            Outcome::Finished
        } else {
            Outcome::Ended(m.status.clone())
        };
        let said_done = report.is_some();
        let (summary, artifacts, unsure) = match report {
            Some(r) => (Some(plain(&r.summary)), r.artifacts, r.unsure),
            None => (checkpoint.as_deref().map(plain), Vec::new(), Vec::new()),
        };
        out.push(MemberResult {
            id: m.session_id,
            label: plain(&m.label),
            task: task.map(|task| task.display_id),
            outcome,
            summary: summary.filter(|s| !s.is_empty()),
            said_done,
            artifacts: artifacts
                .iter()
                .take(MAX_ARTIFACTS)
                .map(|a| plain(a))
                .collect(),
            unsure: unsure.iter().take(MAX_UNSURE).map(|u| plain(u)).collect(),
        });
    }
    Ok(out)
}

fn outcome_word(o: &Outcome) -> String {
    match o {
        Outcome::Finished => "finished".to_string(),
        Outcome::Blocked => "blocked".to_string(),
        Outcome::Ended(status) => format!("ended without a report ({status})"),
    }
}

/// How many workers ended each way, as "3 finished, 1 blocked".
pub fn counts(results: &[MemberResult], runs: &[Run]) -> String {
    let n = |f: &dyn Fn(&Outcome) -> bool| results.iter().filter(|r| f(&r.outcome)).count();
    let mut parts = vec![format!(
        "{} finished",
        n(&|o| matches!(o, Outcome::Finished))
    )];
    let blocked = n(&|o| matches!(o, Outcome::Blocked));
    if blocked > 0 {
        parts.push(format!("{blocked} blocked"));
    }
    let ended = n(&|o| matches!(o, Outcome::Ended(_)));
    if ended > 0 {
        parts.push(format!("{ended} ended without a report"));
    }
    if !runs.is_empty() {
        parts.push(format!("{} in-process", runs.len()));
    }
    parts.join(", ")
}

/// Lines a worker needs the owner or lead to look at: blocked, ended without a report, or unsure.
pub fn needs_a_look(results: &[MemberResult]) -> Vec<String> {
    let mut out = Vec::new();
    for r in results {
        let who = format!("{} ({})", r.label, r.id);
        match &r.outcome {
            Outcome::Blocked => out.push(format!("{who} is blocked")),
            Outcome::Ended(s) => out.push(format!("{who} ended ({s}) without saying it was done")),
            Outcome::Finished if !r.said_done => out.push(format!(
                "{who} did not say it was done; its last checkpoint is quoted"
            )),
            Outcome::Finished => {}
        }
        for u in &r.unsure {
            out.push(format!("{who} was not sure: {u}"));
        }
    }
    out
}

/// One worker as a line of the lead's message.
fn member_line(r: &MemberResult) -> String {
    let task = r
        .task
        .as_deref()
        .map_or(String::new(), |d| format!(", task {d}"));
    let said = match (&r.summary, r.said_done) {
        (Some(s), true) => format!(" It said: \"{s}\""),
        (Some(s), false) => format!(" Its last checkpoint: \"{s}\""),
        (None, _) => String::new(),
    };
    let out = if r.artifacts.is_empty() {
        String::new()
    } else {
        format!(" Output it named: {}.", r.artifacts.join(", "))
    };
    format!(
        "- {} (session {}{task}): {}.{said}{out}",
        r.label,
        r.id,
        outcome_word(&r.outcome)
    )
}

/// What the lead hears when its team has settled.
pub fn lead_message(
    team: &teams::Row,
    results: &[MemberResult],
    runs: &[Run],
    not_run: &[NotRun],
    close_mins: Option<i64>,
) -> String {
    let mut lines = vec![format!(
        "Your team {} has settled: no worker is working. {} ({}).",
        team.id,
        counts(results, runs),
        counted(results.len(), "worker")
    )];
    lines.push(
        "This is the one message about it: the workers' finished turns were held, so nothing else is coming. What each says is its own account, not checked by HQ."
            .to_string(),
    );
    lines.extend(results.iter().map(member_line));
    for run in runs {
        lines.push(format!(
            "- in-process {} ({}): {}. subagent_run_result {} reads it.",
            plain(&run.role),
            plain(&run.goal),
            plain(&run.exec_status),
            run.run_id
        ));
    }
    if !not_run.is_empty() {
        lines.push(format!(
            "{} you asked for did not run, so the team is not finished:",
            counted(not_run.len(), "part")
        ));
        lines.extend(refused::lines(not_run).iter().map(|l| format!("- {l}")));
    }
    let look = needs_a_look(results);
    if !look.is_empty() {
        lines.push("Needs a look:".to_string());
        lines.extend(look.iter().map(|l| format!("- {l}")));
    }
    lines.push(format!(
        "HQ writes the roll-up at {} from these reports and puts it in the owner's Inbox for one tap. Check the work against the done criteria before you say it is done; send a worker more work, or keep it open with harness_session_keep, if it is not.",
        rollup_path(&team.id)
    ));
    if let Some(m) = close_mins {
        lines.push(format!(
            "Finished workers are closed {m} minutes after this unless you send them work; harness_session_resume brings one back with its output kept."
        ));
    }
    lines.join("\n")
}

/// Whether `child`'s finished turn is held for its team's settle message, and if this was the last
/// worker, the message is sent now. False means "relay as usual": not a finished turn, not a team
/// that asked to hear once, not a worker of the team's own lead, or a lead that is not running.
pub fn hold_finished_turn(db: &Database, child: &HarnessSessionRow, event: &str) -> Result<bool> {
    if !event.starts_with("finished") {
        return Ok(false);
    }
    let (Some(parent), true) = (child.parent_session_id.clone(), child.mission_id.is_some()) else {
        return Ok(false);
    };
    let child_id = child.id.clone();
    let team = db.with_conn(move |c| {
        let Some(team_id) = teams::of_session(c, &child_id)? else {
            return Ok(None);
        };
        let Some(team) = teams::get(c, &team_id)? else {
            return Ok(None);
        };
        let lead_running =
            registry::get(c, &parent)?.is_some_and(|lead| lead.status == registry::STATUS_RUNNING);
        let ours = team.report_mode.as_deref() == Some(teams::REPORT_WHEN_SETTLED)
            && team.root_session_id.as_deref() == Some(parent.as_str())
            && team.closed_at.is_none()
            && lead_running;
        if !ours {
            return Ok(None);
        }
        // A worker that finishes a turn after the team settled has worked again: settle anew.
        teams::reopen(c, &team_id)?;
        Ok(Some(team_id))
    })?;
    match team {
        Some(team_id) => {
            settle_now(db, &team_id, Some(&child.id))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Settles the team if no worker is working: marks it once, sends the lead its message. `finishing`
/// is a worker that has just finished and may not show as idle yet. True when this call settled it.
pub fn settle_now(db: &Database, team_id: &str, finishing: Option<&str>) -> Result<bool> {
    let (team_id, finishing) = (team_id.to_string(), finishing.map(str::to_string));
    let close_secs = crate::harness_session::agent_host_config().settle().2;
    db.with_conn(move |c| {
        let Some(team) = teams::get(c, &team_id)? else {
            return Ok(false);
        };
        if team.report_mode.as_deref() != Some(teams::REPORT_WHEN_SETTLED)
            || teams::working_workers(c, &team_id, finishing.as_deref())? > 0
            || !teams::mark_settled(c, &team_id, Utc::now().timestamp())?
        {
            return Ok(false);
        }
        let workers = results(c, &team)?;
        let runs = teams::runs_in_team(c, &team_id)?;
        let Some(lead) = team.root_session_id.clone() else {
            return Ok(true);
        };
        let lead_running =
            registry::get(c, &lead)?.is_some_and(|row| row.status == registry::STATUS_RUNNING);
        // The message rides the thread of the worker that settled last; with none named, the
        // newest worker that has a task.
        let from = finishing
            .as_deref()
            .and_then(|f| workers.iter().find(|w| w.id == f))
            .or_else(|| workers.iter().rev().find(|w| w.task.is_some()));
        let Some(from) = from.filter(|_| lead_running) else {
            return Ok(true);
        };
        let Some(task) = registry::get(c, &from.id)?.and_then(|row| row.mission_id) else {
            return Ok(true);
        };
        let close_mins = (close_secs > 0).then_some((close_secs + 59) / 60);
        let not_run = refused::not_run(c, &team, &workers)?;
        let body = lead_message(&team, &workers, &runs, &not_run, close_mins);
        let depth = registry::relay_depth(c, &from.id)? + 1;
        t::add_relay_message(c, &task, &from.id, &lead, &body, depth)?;
        Ok(true)
    })
}
