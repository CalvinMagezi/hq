//! Keeping a goal moving when something stopped it: a helper stuck at a prompt or gone, a card
//! that left the inbox unanswered, a computer or an agent that cannot be used.

use super::*;
use hq_core::goal::Scope;

/// How long a helper may wait at a prompt before its step goes to another one.
pub(super) const PROMPT_WAIT_SECS: i64 = 1800;
/// How long helpers may fail to start before the owner is told.
const START_FAIL_SECS: i64 = 1800;
/// How often the same start failure is written down.
const START_LOG_SECS: i64 = 3600;
/// How long a held goal with no card waits before it asks again.
const ASK_AGAIN_SECS: i64 = 6 * 3600;
/// How long an agent that stopped before working is passed over for this goal.
pub(super) const AVOID_SECS: i64 = 6 * 3600;

/// The words in a code step that say which program its build or tests run.
const TOOLCHAINS: &[(&str, &[&str])] = &[
    (
        "cargo",
        &[
            "cargo",
            "cargo.toml",
            "clippy",
            "crate",
            "crates",
            "nextest",
            "rust",
        ],
    ),
    (
        "node",
        &["node.js", "nodejs", "npm", "package.json", "pnpm"],
    ),
    ("bun", &["bun"]),
    ("docker", &["docker", "dockerfile"]),
];

fn toolchains_named(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let words: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("must not touch:"))
        .flat_map(|line| line.split(|c: char| !(c.is_alphanumeric() || c == '.')))
        .map(|word| word.trim_matches('.'))
        .collect();
    TOOLCHAINS
        .iter()
        .filter(|(_, names)| names.iter().any(|name| words.contains(name)))
        .map(|(program, _)| (*program).to_string())
        .collect()
}

/// The programs a step's helper needs on its computer. Only code steps build or test, and a
/// step that names no toolchain asks for none.
pub(super) fn needs(env: &Env<'_>, task: &GoalTask) -> Result<Vec<String>> {
    if task.skill != "code" {
        return Ok(Vec::new());
    }
    let description = env
        .db
        .with_conn(|c| t::get_task(c, &task.task_id))?
        .map(|full| full.description)
        .unwrap_or_default();
    Ok(toolchains_named(&format!("{}\n{description}", task.title)))
}

/// Takes a step away from its helper: the step is blocked with the reason, so `unblock` gives it
/// another way.
pub(super) fn block(env: &Env<'_>, task: &GoalTask, session: &str, why: &str) -> Result<()> {
    env.db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            if !session.is_empty() {
                t::close_for_session(c, session, t::END_SESSION_ENDED)?;
            }
            let patch = t::TaskPatch {
                status: Some(t::STATUS_BLOCKED.to_string()),
                blocked_reason: Some(Some(why.to_string())),
                ..t::TaskPatch::default()
            };
            let ctx = t::WriteCtx {
                actor: Some(file::PLANNER),
                ..t::WriteCtx::default()
            };
            t::update_task_as(c, &task.task_id, &patch, Some(t::STATUS_IN_PROGRESS), &ctx)?;
            Ok(())
        })
    })
}

/// A step left in progress by a helper that is gone, with nothing else holding it. The end of a
/// session is an event, and an event can be lost to a restart.
pub(super) fn take_back(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let helpers = env.db.with_conn(|c| goals::helpers(c, &goal.id))?;
    for task in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none() && t.status == t::STATUS_IN_PROGRESS)
    {
        if helpers.iter().any(|h| h.task_id == task.task_id) {
            continue;
        }
        let left = env.db.with_conn(|c| {
            Ok(!goals::helper_harnesses(c, &task.task_id)?.is_empty()
                && t::live_lease(c, &task.task_id, LEASE_SECS)?.is_none())
        })?;
        if left {
            block(
                env,
                task,
                "",
                "its helper is gone and nothing else is working on it",
            )?;
        }
    }
    Ok(())
}

/// A step sent back too often gets no more helpers. Left as free it would sit for good, and
/// everything waiting on it too, so it is shown as stuck and the owner is asked.
pub(super) fn exhausted(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let spent: Vec<&GoalTask> = tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none() && t.status == t::STATUS_TO_DO)
        .filter(|t| t.send_backs >= MAX_SEND_BACKS)
        .collect();
    if spent.is_empty() {
        return Ok(());
    }
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 300))?;
    for task in spent {
        let mine = format!("{}: ", task.display_id);
        let last = events
            .iter()
            .filter(|e| e.kind == "sent_back")
            .find_map(|e| e.text.strip_prefix(&mine));
        let mut why = format!("HQ sent it back {} times", task.send_backs);
        if let Some(last) = last {
            why.push_str(&format!(", last because {last}"));
        }
        env.db.with_conn(|c| {
            let patch = t::TaskPatch {
                status: Some(t::STATUS_BLOCKED.to_string()),
                blocked_reason: Some(Some(why.clone())),
                ..t::TaskPatch::default()
            };
            let ctx = t::WriteCtx {
                actor: Some(file::PLANNER),
                ..t::WriteCtx::default()
            };
            t::update_task_as(c, &task.task_id, &patch, Some(t::STATUS_TO_DO), &ctx)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// A goal holding new work waits on a card. A card that was cleared without an answer would hold
/// it for good, so HQ asks again.
pub(super) fn ask_again(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let (card, said) = match goal.hold_new.as_deref() {
        Some("no progress") => ("blocked", "stuck"),
        Some("review") => ("review", "review"),
        _ => return Ok(()),
    };
    if has_open_card(env.db, &goal.id, card, env.now)?
        || env
            .event(goal, said)?
            .is_some_and(|e| env.now - e.at < ASK_AGAIN_SECS)
    {
        return Ok(());
    }
    if card == "review" {
        return ask_review(env, goal);
    }
    next::ask_stuck(
        env,
        goal,
        plan::Stuck {
            what: "The goal is still on hold because nothing was moving".into(),
            tried: "asking once already; that card was closed without an answer".into(),
            choices: plan::other_way(),
            meanwhile: "No new steps start until you answer.".into(),
            ..plan::Stuck::default()
        },
    )
}

/// The computers and folders to try for a helper, best first: each computer with the folder listed
/// in the same place, then every other pairing, so one computer being away does not stop the work.
pub(super) fn places(scope: &Scope) -> Vec<(Option<String>, Option<String>)> {
    if scope.hosts.is_empty() {
        return vec![(None, scope.folders.first().cloned())];
    }
    let mut out: Vec<(Option<String>, Option<String>)> = Vec::new();
    for (i, host) in scope.hosts.iter().enumerate() {
        let folder = scope.folders.get(i).or(scope.folders.first());
        out.push((Some(host.clone()), folder.cloned()));
    }
    for host in &scope.hosts {
        for folder in &scope.folders {
            let place = (Some(host.clone()), Some(folder.clone()));
            if !out.contains(&place) {
                out.push(place);
            }
        }
    }
    out
}

/// How much of one computer's reason is kept.
const REASON_CHARS: usize = 200;

/// Why a helper did not start on one computer, as "computer: reason".
pub(super) fn on_computer(host: Option<&str>, why: &str) -> String {
    let why: String = why.chars().take(REASON_CHARS).collect();
    match host {
        Some(host) => format!("{host}: {why}"),
        None => why,
    }
}

/// The agent named in a reason that says it stopped before doing any work.
pub(super) fn stopped_before_work(text: &str) -> Option<&str> {
    [t::LANE_BLOCKED_AT_LAUNCH, t::LANE_ERROR_SCREEN]
        .iter()
        .find_map(|phrase| text.split_once(&format!(") {phrase}")))
        .and_then(|(head, _)| head.rsplit_once('('))
        .map(|(_, harness)| harness)
}

/// The agents a new helper on this step should pass over while another can do it: those that had
/// the step before, and those that lately stopped before starting work on this goal.
pub(super) fn avoid(env: &Env<'_>, goal: &Goal, task_id: &str) -> Result<Vec<String>> {
    let mut out = env.db.with_conn(|c| goals::helper_harnesses(c, task_id))?;
    for e in env.db.with_conn(|c| goals::events(c, &goal.id, 200))? {
        if env.now - e.at >= AVOID_SECS {
            continue;
        }
        let stuck = match e.kind.as_str() {
            "agent_stuck" => watch::agent_of(&e.text),
            "another_way" | "blocked_again" => stopped_before_work(&e.text),
            _ => None,
        };
        if let Some(harness) = stuck
            && !out.iter().any(|h| h == harness)
        {
            out.push(harness.to_string());
        }
    }
    Ok(out)
}

/// Writes down that no helper could start for a step, and tells the owner once it has gone on
/// with nothing running. HQ keeps trying either way.
pub(super) fn not_started(env: &Env<'_>, goal: &Goal, task: &GoalTask, why: &str) -> Result<()> {
    let text = format!("{}: {why}", task.display_id);
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 200))?;
    let said = events
        .iter()
        .find(|e| e.kind == "not_started" && e.text == text);
    if said.is_none_or(|e| env.now - e.at >= START_LOG_SECS) {
        env.log(goal, "not_started", &text)?;
    }
    let since = events
        .iter()
        .take_while(|e| e.kind != "working")
        .filter(|e| e.kind == "not_started")
        .map(|e| e.at)
        .min();
    let idle = env
        .db
        .with_conn(|c| goals::helpers(c, &goal.id))?
        .is_empty();
    let asked = events
        .iter()
        .any(|e| e.kind == "stuck" && env.now - e.at < ASK_AGAIN_SECS);
    if !idle || asked || since.is_none_or(|at| env.now - at < START_FAIL_SECS) {
        return Ok(());
    }
    next::ask_stuck(
        env,
        goal,
        plan::Stuck {
            what: "HQ has not been able to start a helper for half an hour".into(),
            tried: why.to_string(),
            choices: vec![card::Choice {
                question: String::new(),
                options: vec!["Try again now".into(), "Narrow it to what works".into()],
            }],
            meanwhile: "HQ keeps trying every minute.".into(),
            ..plan::Stuck::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_is_tried_with_its_own_folder_first_then_every_pairing() {
        let scope = Scope {
            hosts: vec!["air".into(), "laptop".into()],
            folders: vec!["/a".into(), "/b".into()],
            ..Scope::default()
        };
        let places = places(&scope);
        let at = |h: &str, f: &str| (Some(h.to_string()), Some(f.to_string()));
        assert_eq!(
            places,
            [
                at("air", "/a"),
                at("laptop", "/b"),
                at("air", "/b"),
                at("laptop", "/a"),
            ]
        );
    }

    #[test]
    fn a_step_asks_for_the_toolchain_it_names_and_no_other() {
        assert_eq!(toolchains_named("Port it to Rust."), ["cargo"]);
        assert_eq!(
            toolchains_named("- npm run build passes\n- Cargo.toml lists it"),
            ["cargo", "node"]
        );
        assert!(toolchains_named("Walk each node of the tree and trust it").is_empty());
        assert!(toolchains_named("Must not touch: the Rust server").is_empty());
    }

    #[test]
    fn only_a_reason_saying_nothing_ran_names_an_agent_to_pass_over() {
        let launch = format!(
            "T-1: session `hs-x` (opencode) {} before its prompt was typed",
            t::LANE_BLOCKED_AT_LAUNCH
        );
        assert_eq!(stopped_before_work(&launch), Some("opencode"));
        assert_eq!(stopped_before_work("T-1: the key (prod) is missing"), None);
    }
}
