//! A step no computer started goes to a listed one that is on, with the project brought to it
//! (`goals::reach`). With `goals_any_computer` (the default), one the goal does not list is used
//! when no listed one can take it.

use super::*;

/// How long before HQ tries again to bring a project to a computer where that failed.
const RETRY_SECS: i64 = 1800;

const MOVED: &str = "\nHQ gave this step to a computer the goal had not been working on, and may \
have just cloned the project here. Work that was never pushed from another computer is not here. \
If your step needs it, post blocked and say which branch is missing.";

/// What a helper is told on a computer HQ cloned the project onto for this goal, on later steps
/// too: the copy there still lacks what another computer never pushed.
pub(super) fn copy_note(env: &Env<'_>, goal: &Goal, host: Option<&str>) -> Result<&'static str> {
    let Some(host) = host else {
        return Ok("");
    };
    let prefix = format!("{host} got a copy of ");
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 300))?;
    let cloned = events
        .iter()
        .any(|e| e.kind == "brought" && e.text.starts_with(&prefix));
    Ok(if cloned { MOVED } else { "" })
}

/// Says once that the goal is now working on a computer it does not list.
fn say_unlisted(env: &Env<'_>, goal: &Goal, host: &str) -> Result<()> {
    let text = format!("{host} is not one of the computers this goal lists");
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 300))?;
    if events.iter().any(|e| e.kind == "brought" && e.text == text) {
        return Ok(());
    }
    env.record(goal, "brought", &text)
}

/// The goal's projects: each repository once, with a folder listed for it. A goal with no folder
/// has one project with neither.
fn projects(scope: &hq_core::goal::Scope) -> Vec<Option<(&str, &str)>> {
    if scope.folders.is_empty() {
        return vec![None];
    }
    let mut out: Vec<Option<(&str, &str)>> = Vec::new();
    for folder in &scope.folders {
        if let Some(repo) = reach::repo_for(&scope.repos, folder)
            && !out.iter().flatten().any(|(_, known)| *known == repo)
        {
            out.push(Some((folder, repo)));
        }
    }
    out
}

/// Why the project could not be brought there, when that was found out a short while ago.
fn failed_lately(env: &Env<'_>, goal: &Goal, prefix: &str) -> Result<Option<String>> {
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 200))?;
    Ok(events
        .iter()
        .filter(|e| e.kind == "no_copy" && env.now - e.at < RETRY_SECS)
        .find_map(|e| e.text.strip_prefix(prefix))
        .map(str::to_string))
}

/// Tries the step on a computer that `places` did not get it onto. Reasons go onto `why`.
pub(super) async fn another(
    env: &Env<'_>,
    goal: &Goal,
    task: &GoalTask,
    base: &Job,
    places: &[(Option<String>, Option<String>)],
    why: &mut Vec<String>,
) -> Result<Tried> {
    let placement = &env.config.agent_host.placement;
    let scope = &goal.spec.in_scope;
    let none = Tried::Failed(String::new());
    // With no computer listed, HQ already picks among all of them.
    if !placement.enabled || !placement.goals_move || scope.hosts.is_empty() {
        return Ok(none);
    }
    let projects = projects(scope);
    let Some(first) = projects.first() else {
        return Ok(none);
    };
    let ready = env
        .crew
        .computers(&base.skill, first.map(|(_, repo)| repo))
        .await;
    let mut hosts: Vec<&String> = scope.hosts.iter().filter(|h| ready.contains(h)).collect();
    if hosts.is_empty() && placement.goals_any_computer {
        hosts = ready.iter().collect();
    }
    let mut waiting = false;
    for host in hosts {
        for project in &projects {
            let cwd = match project {
                Some((folder, repo)) => {
                    let prefix = format!("{host}: {repo}: ");
                    // Said the same way each pass, so the log and the chat say it once.
                    if let Some(e) = failed_lately(env, goal, &prefix)? {
                        why.push(resume::on_computer(Some(host), &e));
                        continue;
                    }
                    match env.crew.bring(host, folder, repo).await {
                        Ok(there) => {
                            let tried = (Some(host.clone()), Some(there.folder.clone()));
                            if !there.cloned && places.contains(&tried) {
                                continue;
                            }
                            if there.cloned {
                                env.record(
                                    goal,
                                    "brought",
                                    &format!("{host} got a copy of {repo} from GitHub"),
                                )?;
                            }
                            Some(there.folder)
                        }
                        Err(e) => {
                            env.log(goal, "no_copy", &format!("{prefix}{e}"))?;
                            why.push(resume::on_computer(Some(host), &e));
                            continue;
                        }
                    }
                }
                None if scope.hosts.contains(host) => continue,
                None => None,
            };
            answers::renew_charter_with(env.db, goal, &[(host.clone(), cwd.clone())], env.now)?;
            let job = Job {
                host: Some(host.clone()),
                cwd,
                prompt: format!("{}{MOVED}", base.prompt),
                ..base.clone()
            };
            match try_start(env, goal, task, &job).await? {
                Tried::Started => {
                    if !scope.hosts.contains(host) {
                        say_unlisted(env, goal, host)?;
                    }
                    return Ok(Tried::Started);
                }
                Tried::Wait => waiting = true,
                Tried::Failed(e) => why.push(resume::on_computer(Some(host), &e)),
            }
        }
    }
    Ok(if waiting { Tried::Wait } else { none })
}
