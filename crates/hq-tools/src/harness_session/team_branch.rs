//! A team's integration branch (audit T7, `docs/plans/agent-teams.md`).
//!
//! A feature split across members that each own part of one repository normally ends as one pull
//! request per member. With `integrate: true` on `agent_delegate` the team gets one branch,
//! `hq/<team id>`, checked out in a worktree of its own on the host. Each member's branch starts
//! from it. When a member calls `report_done`, its committed work is added to the integration
//! branch as one commit (`worktree.integrate`), or the member is told which files conflict and
//! stays at work. The lead then publishes the integration branch once, with
//! `harness_session_publish {team: true}`, and the pull request goes through the merge card like
//! any other. A member cannot publish a branch of its own while its team folds into one.
//!
//! Never reached unless the delegation asked for it: a team without an integration branch behaves
//! as it always did.

use super::*;
use crate::agent_host::{AgentHostError, HostBackend, IntegrateOutcome, WorktreeBase};
use hq_db::session_checkouts;
use hq_db::teams;

/// The branch a team folds into, named for the team.
pub fn branch_for(team_id: &str) -> String {
    format!("hq/{team_id}")
}

/// Makes the team's integration worktree on the host (found again when it exists) and records its
/// branch on the team. Returns the branch. `repo_folder` is any folder of the repository on the
/// host; the branch starts at its current commit.
pub fn prepare(
    db: &Arc<Database>,
    host: &dyn HostBackend,
    team_id: &str,
    repo_folder: &str,
) -> Result<String> {
    let name = branch_for(team_id);
    host.worktree_add(
        repo_folder,
        team_id,
        &WorktreeBase::Branch {
            name: name.clone(),
            from: None,
        },
    )
    .map_err(|e| anyhow::anyhow!("the team's integration branch could not be made: {e}"))?;
    let (team, branch) = (team_id.to_string(), name);
    db.with_conn(move |c| teams::set_integration_branch(c, &team, &branch))
}

/// [`prepare`] on the delegator's computer, for the delegation that asked for `integrate`.
pub async fn prepare_on(
    db: &Arc<Database>,
    host_name: &str,
    repo_folder: &str,
    team_id: Option<&str>,
) -> Result<String> {
    let Some(team) = team_id else {
        anyhow::bail!("the team has no record to hold an integration branch");
    };
    let host = crate::agent_host::host(Some(host_name))?;
    let (db, team, folder) = (db.clone(), team.to_string(), repo_folder.to_string());
    crate::agent_host::blocking(move || prepare(&db, &*host, &team, &folder)).await?
}

/// Where a member's branch starts and what it is called: from the integration branch, named for
/// its sub-task unless the delegator named one. A detached checkout cannot be folded in.
pub fn member_base(
    integration: &str,
    asked: Option<WorktreeBase>,
    task_branch: String,
) -> Result<WorktreeBase> {
    match asked {
        None => Ok(WorktreeBase::Branch {
            name: task_branch,
            from: Some(integration.to_string()),
        }),
        Some(WorktreeBase::Branch { name, .. }) => Ok(WorktreeBase::Branch {
            name,
            from: Some(integration.to_string()),
        }),
        Some(WorktreeBase::Detached(_)) => anyhow::bail!(
            "a team that folds into one branch needs its members on branches of their own, not a detached checkout"
        ),
    }
}

/// The base a delegated worker is given: the integration branch's when the team folds, else what
/// was asked for. A detached request was refused before this runs.
pub fn base_for(
    integration: Option<&str>,
    asked: Option<WorktreeBase>,
    task_display_id: &str,
) -> Option<WorktreeBase> {
    match integration {
        Some(branch) => member_base(
            branch,
            asked,
            format!("hq/{}", task_display_id.to_lowercase()),
        )
        .ok(),
        None => asked,
    }
}

/// What a member is told about the branch its work goes into.
pub fn member_tail(integration: &str) -> String {
    format!(
        "\nYour team folds its work into one branch, {integration}. Your own branch starts from it. Commit your work, then call report_done: HQ adds your commits to {integration}. If they conflict with a teammate's, report_done tells you which files; run `git rebase {integration}`, settle them, run your checks and call report_done again. Do not publish a branch of your own: the lead publishes the team's one pull request."
    )
}

/// What the delegator is told about the same.
pub fn lead_note(integration: &str) -> String {
    format!(
        "Members' finished work is folded into {integration} when they call report_done. When all of them are folded in, publish the team's one pull request with harness_session_publish {{team: true, title, body}}."
    )
}

/// The team a member folds into: it has an integration branch and the session is not its root.
fn integrating_team(db: &Arc<Database>, session_id: &str) -> Option<(String, String)> {
    let id = session_id.to_string();
    db.with_conn(move |c| {
        let Some(team) = teams::of_session(c, &id)? else {
            return Ok(None);
        };
        Ok(teams::get(c, &team)?
            .filter(|t| t.root_session_id.as_deref() != Some(id.as_str()))
            .and_then(|t| t.integration_branch.map(|b| (t.id, b))))
    })
    .ok()
    .flatten()
}

/// Refuses a branch of a member's own to be published while its team folds into one: that would
/// be a pull request per member again.
pub fn refuse_member_publish(db: &Arc<Database>, session_id: &str) -> Result<()> {
    if let Some((_, branch)) = integrating_team(db, session_id) {
        anyhow::bail!(
            "your team folds its work into {branch} when you call report_done, and the lead publishes it as one pull request; do not publish a branch of your own"
        );
    }
    Ok(())
}

/// What `report_done` does about folding.
#[derive(Debug, PartialEq)]
pub enum Fold {
    /// Not a member of a team that folds, or nothing of its own to fold: report as usual.
    NotApplicable,
    /// Reported as usual, with `line` added to the note and `detail` to the answer.
    Folded { line: String, detail: Value },
    /// Not reported yet: the answer says what to do first, and the member keeps working.
    Held(Value),
}

/// Adds a member's committed work to its team's integration branch, if its team has one.
pub fn fold_member(db: &Arc<Database>, row: &HarnessSessionRow) -> Fold {
    let Some((team, branch)) = integrating_team(db, &row.id) else {
        return Fold::NotApplicable;
    };
    match crate::agent_host::host(Some(&row.host)) {
        Ok(host) => fold_member_on(db, &*host, row, &team, &branch),
        Err(e) => degraded(
            db,
            row,
            &branch,
            &format!("its computer is not reachable: {e}"),
        ),
    }
}

fn fold_member_on(
    db: &Arc<Database>,
    host: &dyn HostBackend,
    row: &HarnessSessionRow,
    team: &str,
    branch: &str,
) -> Fold {
    let id = row.id.clone();
    let checkout = db
        .with_conn(move |c| session_checkouts::get(c, &id))
        .ok()
        .flatten()
        .filter(|c| c.removed_at.is_none());
    let Some((path, own, repo)) = checkout.and_then(|c| Some((c.worktree?, c.branch?, c.repo?)))
    else {
        // A member with no branch of its own (research, a review) has nothing to fold.
        return Fold::NotApplicable;
    };
    let status = match host.worktree_status(&path, Some(branch)) {
        Ok(s) => s,
        Err(e) => return degraded(db, row, branch, &e.to_string()),
    };
    if status.changed > 0 {
        return Fold::Held(json!({
            "recorded": "not_done",
            "why": format!("{} path(s) in your worktree have changes nobody committed", status.changed),
            "next": format!("Commit your work on {own}, then call report_done again: HQ adds your commits to {branch} when it is committed."),
        }));
    }
    if status.ahead == Some(0) {
        return Fold::Folded {
            line: format!("No commits of its own to add to {branch}."),
            detail: json!({ "integration": { "branch": branch, "result": "nothing_to_fold" } }),
        };
    }
    let into = match host.worktree_add(
        &repo,
        team,
        &WorktreeBase::Branch {
            name: branch.to_string(),
            from: None,
        },
    ) {
        Ok(w) => w.path,
        Err(e) => return degraded(db, row, branch, &e.to_string()),
    };
    let outcome = match host.worktree_integrate(&into, &own) {
        Ok(o) => o,
        Err(e) if is_old_host(&e) => {
            return degraded(
                db,
                row,
                branch,
                "its computer's host is older than this feature",
            );
        }
        Err(e) => return degraded(db, row, branch, &e.to_string()),
    };
    record(db, row, branch, &outcome);
    match outcome {
        IntegrateOutcome::Merged {
            commit,
            files,
            commits,
        } => Fold::Folded {
            line: format!(
                "Folded into {branch} as {} ({commits} commit(s), {files} file(s)).",
                short(&commit)
            ),
            detail: json!({ "integration": { "branch": branch, "result": "merged", "commit": commit, "files": files, "commits": commits } }),
        },
        IntegrateOutcome::Already => Fold::Folded {
            line: format!("Already on {branch}."),
            detail: json!({ "integration": { "branch": branch, "result": "already" } }),
        },
        IntegrateOutcome::Conflict { files } => Fold::Held(json!({
            "recorded": "not_done",
            "why": format!("your work conflicts with {branch} in: {}", files.join(", ")),
            "conflicting_files": files,
            "next": format!("In your worktree run `git rebase {branch}`, settle those files, run your checks and commit, then call report_done again. Do not end your turn."),
        })),
    }
}

fn short(sha: &str) -> String {
    sha.chars().take(10).collect()
}

fn is_old_host(e: &AgentHostError) -> bool {
    e.unknown_field().is_some()
        || matches!(
            e.code(),
            Some("unknown_method" | "gate_denied" | "host_too_old" | "unsupported")
        )
}

/// The member is reported done all the same, with a line saying its work is not on the team's
/// branch: a host that cannot fold must not strand a finished helper. The lead folds it by hand.
fn degraded(db: &Arc<Database>, row: &HarnessSessionRow, branch: &str, why: &str) -> Fold {
    let (id, detail) = (
        row.id.clone(),
        json!({ "branch": branch, "why": why }).to_string(),
    );
    let _ = db.with_conn(move |c| {
        registry::record_event(c, &id, "integration_skipped", "hq", Some(&detail))
    });
    Fold::Folded {
        line: format!(
            "NOT folded into {branch}: {why}. Its branch holds the work; the lead adds it."
        ),
        detail: json!({ "integration": { "branch": branch, "result": "not_folded", "why": why } }),
    }
}

fn record(db: &Arc<Database>, row: &HarnessSessionRow, branch: &str, outcome: &IntegrateOutcome) {
    let (kind, detail) = match outcome {
        IntegrateOutcome::Merged {
            commit,
            files,
            commits,
        } => (
            "integrated",
            json!({ "branch": branch, "commit": commit, "files": files, "commits": commits }),
        ),
        IntegrateOutcome::Already => ("integrated", json!({ "branch": branch, "already": true })),
        IntegrateOutcome::Conflict { files } => (
            "integration_conflict",
            json!({ "branch": branch, "files": files }),
        ),
    };
    let (id, detail) = (row.id.clone(), detail.to_string());
    let _ = db.with_conn(move |c| registry::record_event(c, &id, kind, "hq", Some(&detail)));
}

/// What `harness_session_publish {team: true}` publishes: the integration worktree of the team
/// `session_id` leads, made again on the host if it is gone.
pub struct Target {
    pub host: String,
    pub path: String,
    pub branch: String,
    pub task: Option<String>,
}

/// The team led by `session_id` and its integration branch. Only the team's root can publish it.
pub fn lead_of(
    db: &Arc<Database>,
    session_id: &str,
) -> Result<(HarnessSessionRow, String, String)> {
    let id = session_id.to_string();
    let found = db.with_conn(move |c| {
        let Some(row) = registry::get(c, &id)? else {
            return Ok(None);
        };
        let Some(team) = teams::of_session(c, &id)?.and_then(|t| teams::get(c, &t).ok().flatten())
        else {
            return Ok(Some((row, None)));
        };
        Ok(Some((row, Some(team))))
    })?;
    let Some((row, team)) = found else {
        anyhow::bail!("session {session_id} is not known to HQ");
    };
    let Some(team) = team.filter(|t| t.root_session_id.as_deref() == Some(session_id)) else {
        anyhow::bail!(
            "only the lead of a team publishes its branch; this session does not lead one"
        );
    };
    let Some(branch) = team.integration_branch else {
        anyhow::bail!(
            "this team has no integration branch: start its members with integrate: true on agent_delegate"
        );
    };
    Ok((row, team.id, branch))
}

/// The integration worktree to publish, from the lead's host.
pub fn target(
    row: &HarnessSessionRow,
    team: &str,
    branch: &str,
    host: &dyn HostBackend,
) -> Result<Target> {
    let wt = host
        .worktree_add(
            &row.cwd,
            team,
            &WorktreeBase::Branch {
                name: branch.to_string(),
                from: None,
            },
        )
        .map_err(|e| anyhow::anyhow!("the team's integration worktree could not be found: {e}"))?;
    Ok(Target {
        host: row.host.clone(),
        path: wt.path,
        branch: branch.to_string(),
        task: row.mission_id.clone(),
    })
}

#[cfg(test)]
mod tests;
