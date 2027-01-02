//! What was handed in, whether it holds, and whether the goal is met.

use super::*;
use crate::goals::checks::Worktree;

/// What was posted about a task since it was last sent back.
pub(super) fn claims<'a>(task: &GoalTask, posts: &'a [PostRow]) -> Vec<&'a PostRow> {
    let since = task
        .evidence
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    posts
        .iter()
        .filter(|p| p.id > since && p.post.task.as_deref() == Some(task.display_id.as_str()))
        .collect()
}

pub(super) fn evidence_of(posts: &[&PostRow]) -> Vec<Evidence> {
    let mut out: Vec<Evidence> = Vec::new();
    for p in posts {
        let source = p
            .post
            .source
            .as_deref()
            .filter(|s| is_web_url(s))
            .map(|s| Evidence::Link { url: s.into() });
        for ev in p.post.evidence.iter().cloned().chain(source) {
            if !out.contains(&ev) {
                out.push(ev);
            }
        }
    }
    out
}

/// The address of a linked pull request, which a task keeps as `owner/repo#number`.
fn pull_url(reference: &str) -> Option<String> {
    if is_web_url(reference) {
        return Some(reference.to_string());
    }
    let (repo, number) = reference.split_once('#')?;
    (repo.contains('/') && number.parse::<u64>().is_ok())
        .then(|| format!("https://github.com/{repo}/pull/{number}"))
}

pub(super) fn check_job(
    env: &Env<'_>,
    goal: &Goal,
    task: &GoalTask,
    posts: &[&PostRow],
) -> Result<CheckJob> {
    let full = env.db.with_conn(|c| t::get_task(c, &task.task_id))?;
    let worker = env
        .db
        .with_conn(|c| t::list_work_sessions(c, &task.task_id, 1))?
        .into_iter()
        .next()
        .map(|s| s.harness)
        .filter(|h| !h.is_empty())
        .map(|h| family_of(&h))
        .unwrap_or_default();
    // A pull request linked on the step is evidence too, whether or not a post repeats it.
    let mut evidence = evidence_of(posts);
    for link in env.db.with_conn(|c| t::list_task_links(c, &task.task_id))? {
        if link.kind != t::LINK_PR {
            continue;
        }
        if let Some(url) = pull_url(&link.reference) {
            let ev = Evidence::Link { url };
            if !evidence.contains(&ev) {
                evidence.push(ev);
            }
        }
    }
    let mut description = full.map(|t| t.description).unwrap_or_default();
    let mut criteria = Vec::new();
    if let Some(line) = goal.spec.done.get((task.line - 1).max(0) as usize) {
        criteria.push(format!("It truly moves this done line: {}", line.text));
    }
    criteria.extend(contract_of(&description).criteria);
    let said = owner_said(env.db, goal)?;
    if !said.is_empty() {
        // After the criteria are read off the description, so these never become more of them.
        description
            .push_str("\n\nThe owner's own words about this goal, for reading the criteria:");
        for line in said {
            description.push_str(&format!("\n> {line}"));
        }
    }
    Ok(CheckJob {
        worker,
        display_id: task.display_id.clone(),
        title: task.title.clone(),
        description,
        criteria,
        claims: posts
            .iter()
            .map(|p| format!("{} said: {}", p.author, p.post.body))
            .collect(),
        evidence,
        record: record(env, goal, task)?,
        hosts: goal.spec.in_scope.hosts.clone(),
        repos: goal.spec.in_scope.repos.clone(),
    })
}

/// Most steps of one done line named in the record a check reads.
const RECORD_STEPS: usize = 20;

/// Which agents HQ started on this step and on the others of its done line. HQ wrote it down
/// itself, so it can show that whoever looked at a piece of work is not whoever made it.
fn record(env: &Env<'_>, goal: &Goal, task: &GoalTask) -> Result<Vec<String>> {
    let mut tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    tasks.retain(|t| {
        t.line == task.line && (t.task_id == task.task_id || !t.dropped || t.verified_at.is_some())
    });
    // The step being checked first, so a long line never leaves it out.
    tasks.sort_by_key(|t| t.task_id != task.task_id);
    let mut out = Vec::new();
    for t in tasks.iter().take(RECORD_STEPS) {
        let agents = env
            .db
            .with_conn(|c| goals::helper_harnesses(c, &t.task_id))?;
        let agents: Vec<String> = agents.into_iter().filter(|a| !a.is_empty()).collect();
        if agents.is_empty() {
            continue;
        }
        let this = if t.task_id == task.task_id {
            ", the step being checked"
        } else {
            ""
        };
        out.push(format!(
            "{} ({}{this}): HQ started {} on it",
            t.display_id,
            t.title,
            agents.join(" and ")
        ));
    }
    Ok(out)
}

/// The worktrees HQ made for the helpers on a code step.
fn worktrees(env: &Env<'_>, task: &GoalTask) -> Result<Vec<Worktree>> {
    let folders = env
        .db
        .with_conn(|c| goals::helper_folders(c, &task.task_id))?;
    Ok(folders
        .into_iter()
        .filter(|f| f.contains("/worktrees/"))
        .map(|path| Worktree {
            path,
            branch: branch_of(&task.display_id),
        })
        .collect())
}

/// Checks each step handed in: first that its evidence exists, then by a model that did not do it.
pub(super) async fn check_tasks(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let posts = env
        .db
        .with_conn(|c| goals::posts(c, &goal.id, POSTS_READ))?;
    for task in tasks.iter().filter(|t| {
        !t.dropped
            && t.verified_at.is_none()
            && (t.status == t::STATUS_READY_FOR_REVIEW || t.status == t::STATUS_COMPLETE)
    }) {
        let tried = task.evidence.get("tried").and_then(Value::as_i64);
        if tried.is_some_and(|at| env.now - at < REVIEW_RETRY_SECS) {
            continue;
        }
        let claims = claims(task, &posts);
        let job = check_job(env, goal, task, &claims)?;
        let made = worktrees(env, task)?;
        let tested =
            checks::all_evidence(env.probe, env.vault, &goal.spec, &made, &job.evidence).await;
        let verdict = match tested {
            Ok(()) => env.crew.review(&job).await,
            Err(Untested::False(why)) => {
                reject(env, goal, task, &posts, &why)?;
                continue;
            }
            Err(Untested::Unreached(why)) => Reviewed::Unavailable(why),
        };
        if !env.unchanged(goal)? {
            return Ok(());
        }
        match verdict {
            Reviewed::Pass { by } => accept(env, goal, task, &job, &by)?,
            Reviewed::Fail { by, why } => reject(env, goal, task, &posts, &format!("{by}: {why}"))?,
            Reviewed::Unavailable(why) => {
                let mut kept = task.evidence.clone();
                if !kept.is_object() {
                    kept = json!({});
                }
                kept["tried"] = json!(env.now);
                env.db
                    .with_conn(|c| goals::set_evidence(c, &task.task_id, &kept))?;
                env.log(goal, "unchecked", &format!("{}: {why}", task.display_id))?;
            }
        }
    }
    Ok(())
}

pub(super) fn accept(
    env: &Env<'_>,
    goal: &Goal,
    task: &GoalTask,
    job: &CheckJob,
    by: &str,
) -> Result<()> {
    env.db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            goals::set_evidence(
                c,
                &task.task_id,
                &json!({ "items": job.evidence, "checked_by": by, "worked_by": job.worker }),
            )?;
            goals::set_verified(c, &task.task_id, Some(env.now))?;
            // Where task verification is on, only its verdicts close a task. The goal counts
            // its own check either way.
            if task.status != t::STATUS_COMPLETE
                && let Err(e) = move_task(c, &task.task_id, t::STATUS_COMPLETE)
            {
                tracing::debug!(task = %task.display_id, error = %e, "goals: left in review");
            }
            Ok(())
        })
    })?;
    env.record(
        goal,
        "passed",
        &format!(
            "{} passed its check ({by}): {}",
            task.display_id, task.title
        ),
    )
}

pub(super) fn move_task(c: &rusqlite::Connection, task_id: &str, status: &str) -> Result<()> {
    let patch = t::TaskPatch {
        status: Some(status.to_string()),
        ..t::TaskPatch::default()
    };
    let ctx = t::WriteCtx {
        actor: Some(file::PLANNER),
        ..t::WriteCtx::default()
    };
    t::update_task_as(c, task_id, &patch, None, &ctx)?;
    Ok(())
}

/// Sends a step back with what was wrong. Only posts made after this count next time.
pub(super) fn reject(
    env: &Env<'_>,
    goal: &Goal,
    task: &GoalTask,
    posts: &[PostRow],
    why: &str,
) -> Result<()> {
    // Closed by someone else without what HQ needs to see: it is not reopened, and not counted.
    if task.status == t::STATUS_COMPLETE {
        env.db.with_conn(|c| goals::drop_task(c, &task.task_id))?;
        return env.record(
            goal,
            "not_counted",
            &format!("{} was closed but is not counted: {why}", task.display_id),
        );
    }
    let since = posts.iter().map(|p| p.id).max().unwrap_or(0);
    let text = format!(
        "HQ could not pass this: {why}. Show what is missing with goal_post, then release it ready_for_review again."
    );
    env.db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            goals::count_send_back(c, &task.task_id)?;
            goals::set_evidence(c, &task.task_id, &json!({ "since": since }))?;
            move_task(c, &task.task_id, t::STATUS_TO_DO)?;
            t::add_comment(c, &task.task_id, file::PLANNER, &text, None)?;
            goals::set_plan_due(c, &goal.id, true)
        })
    })?;
    env.record(goal, "sent_back", &format!("{}: {why}", task.display_id))
}

/// Measures every done line from evidence.
pub(super) async fn lines(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let states = env.db.with_conn(|c| goals::lines(c, &goal.id))?;
    for (i, done) in goal.spec.done.iter().enumerate() {
        let n = i as i64 + 1;
        let mut s = states
            .iter()
            .find(|s| s.line == n)
            .cloned()
            .unwrap_or(LineState {
                line: n,
                ..LineState::default()
            });
        let verified: Vec<&GoalTask> = tasks
            .iter()
            .filter(|t| t.line == n && !t.dropped && t.verified_at.is_some())
            .collect();
        let newer = verified.iter().any(|t| t.verified_at > s.checked_at);
        let was_done = s.passed;
        match &done.check {
            Check::Count => {
                s.value = verified.iter().filter(|t| t.item).count() as i64;
                s.passed = s.value >= done.target;
                s.detail = format!("{} of {} checked", s.value, done.target);
            }
            Check::Judged => {
                if s.passed || !newer {
                    continue;
                }
                judge(env, goal, &done.text, &verified, &mut s).await?;
            }
            check => {
                let due = newer || s.checked_at.is_none_or(|at| env.now - at >= RECHECK_SECS);
                // A check HQ could not run twice waits a day before it is tried again. A
                // computer that was out of reach is usually back much sooner.
                let rest = if s.detail.contains("unreachable") {
                    RECHECK_SECS
                } else {
                    DAY
                };
                let resting = s.paused && s.checked_at.is_some_and(|at| env.now - at < rest);
                // Work checked since the last run may be what the check was waiting for.
                if !due || (resting && !newer) {
                    continue;
                }
                run_check(env, goal, check, n, &mut s).await?;
                s.checked_at = Some(env.now);
            }
        }
        if !env.unchanged(goal)? {
            return Ok(());
        }
        if was_done && !s.passed {
            env.record(
                goal,
                "line_false",
                &format!("Part {n} is no longer done: {}", s.detail),
            )?;
        }
        env.db.with_conn(|c| goals::put_line(c, &goal.id, &s))?;
    }
    Ok(())
}

pub(super) async fn run_check(
    env: &Env<'_>,
    goal: &Goal,
    check: &Check,
    line: i64,
    s: &mut LineState,
) -> Result<()> {
    match checks::line(env.probe, env.vault, &goal.spec, check, &s.frozen).await {
        Outcome::Passed(detail) => {
            (s.value, s.passed, s.failures, s.paused, s.detail) = (1, true, 0, false, detail);
        }
        Outcome::Failed(detail) => {
            (s.value, s.passed, s.failures, s.paused, s.detail) = (0, false, 0, false, detail);
        }
        // Not being able to look says nothing about the work, so what was last seen stands.
        Outcome::CouldNotRun(detail) => {
            s.failures += 1;
            s.detail = detail;
            if s.failures >= CHECK_FAILURES && !s.paused {
                s.paused = true;
                env.record(
                    goal,
                    "line_paused",
                    &format!(
                        "I couldn't check part {line}: {}. {}",
                        super::super::report::plain(&s.detail),
                        if s.passed {
                            "It still counts as done."
                        } else {
                            "I'll try again later."
                        }
                    ),
                )?;
            }
        }
    }
    Ok(())
}

pub(super) async fn judge(
    env: &Env<'_>,
    goal: &Goal,
    text: &str,
    verified: &[&GoalTask],
    s: &mut LineState,
) -> Result<()> {
    let Some(planner) = env.planner else {
        return Ok(());
    };
    let posts = env
        .db
        .with_conn(|c| goals::posts(c, &goal.id, POSTS_READ))?;
    let results: Vec<Value> = verified
        .iter()
        .map(|t| {
            json!({
                "step": t.title,
                "worked_by": env.db.with_conn(|c| goals::helper_harnesses(c, &t.task_id)).unwrap_or_default(),
                "shown": claims(t, &posts).iter().map(|p| p.post.to_json()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let input = json!({
        "done_line": text,
        "owner_said": owner_said(env.db, goal)?,
        "checked_results": results,
    })
    .to_string();
    let answer = match planner.ask(plan::JUDGE_RULES, &input).await {
        Ok(a) => a,
        Err(e) => {
            s.detail = format!("not judged yet: {e:#}");
            return Ok(());
        }
    };
    let v = plan::object(&answer).unwrap_or_default();
    s.passed = v.get("met").and_then(Value::as_bool).unwrap_or(false);
    s.value = i64::from(s.passed);
    s.detail = v
        .get("why")
        .and_then(Value::as_str)
        .unwrap_or("not judged")
        .to_string();
    s.checked_at = Some(env.now);
    Ok(())
}

/// Every line passed: the goal closes once, free steps are withdrawn and every helper stops.
pub(super) async fn close(env: &Env<'_>, goal: &Goal, states: &[LineState]) -> Result<()> {
    let moved = env.db.with_conn(|c| {
        goals::transition(
            c,
            &goal.id,
            &[State::Active, State::WaitingOnOwner, State::WaitingOutside],
            State::Met,
            None,
            env.now,
        )
    })?;
    if !moved {
        return Ok(());
    }
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    for task in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none())
    {
        withdraw(
            env,
            task,
            "The goal is met, so this step is no longer needed. Stop.",
        )?;
    }
    stop_helpers(env, goal).await?;
    answers::end_charter(env.db, &goal.id, env.now)?;
    let mut proof = String::new();
    for (i, l) in goal.spec.done.iter().enumerate() {
        let detail = states
            .iter()
            .find(|s| s.line == i as i64 + 1)
            .map(|s| s.detail.as_str())
            .unwrap_or_default();
        proof.push_str(&format!("{}. {}: {detail}\n", i + 1, l.text));
    }
    let done: Vec<&str> = tasks
        .iter()
        .filter(|t| t.verified_at.is_some())
        .map(|t| t.title.as_str())
        .take(10)
        .collect();
    if !done.is_empty() {
        proof.push_str(&format!("\nChecked results: {}", done.join("; ")));
    }
    raise(
        env.db,
        key("met", &env.goal(&goal.id)?, ""),
        &card::met_card(&goal.spec.title, &proof),
        when(env),
    )?;
    env.record(goal, "met", "Every done line passed. Work has stopped.")
}

/// Takes a step out of the goal. A free one also leaves the task list; a held one is told.
pub(super) fn withdraw(env: &Env<'_>, task: &GoalTask, why: &str) -> Result<()> {
    env.db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            goals::drop_task(c, &task.task_id)?;
            t::add_comment(c, &task.task_id, file::PLANNER, why, None)?;
            if task.status == t::STATUS_TO_DO || task.status == t::STATUS_BLOCKED {
                t::archive_task(c, &task.task_id, false, file::PLANNER)?;
            }
            Ok(())
        })
    })
}

pub(super) fn verified_items(env: &Env<'_>, goal: &Goal) -> Result<Vec<GoalTask>> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    Ok(tasks
        .into_iter()
        .filter(|t| t.item && !t.dropped && t.verified_at.is_some())
        .collect())
}

/// Shows the first three results before more pile up, and once tests the checker with an item
/// whose evidence belongs to another.
pub(super) async fn first_three(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let items = verified_items(env, goal)?;
    if goal.first_three == "none" && items.len() as i64 >= FIRST_THREE {
        env.db
            .with_conn(|c| goals::set_first_three(c, &goal.id, "asked"))?;
        let titles: Vec<String> = items
            .iter()
            .take(FIRST_THREE as usize)
            .map(|t| t.title.clone())
            .collect();
        let spec = card::first_three_card(&goal.spec.title, &titles, goal.cap_items);
        raise(env.db, key("three", goal, ""), &spec, when(env))?;
        return env.record(goal, "first_three", "Asked about the first three results.");
    }
    if goal.first_three != "answered" || items.len() < 2 || env.event(goal, "planted")?.is_some() {
        return Ok(());
    }
    let posts = env
        .db
        .with_conn(|c| goals::posts(c, &goal.id, POSTS_READ))?;
    let (a, b) = (&items[0], &items[1]);
    let mut job = check_job(env, goal, a, &claims(b, &posts))?;
    if job.claims.is_empty() {
        // The stored evidence of a step checked earlier.
        job.evidence = b
            .evidence
            .get("items")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
    }
    match env.crew.review(&job).await {
        Reviewed::Fail { by, .. } => env.log(goal, "planted", &format!("{by} caught the bad item")),
        Reviewed::Pass { by } => {
            env.log(goal, "planted", &format!("{by} passed the bad item"))?;
            pause(
                env,
                goal,
                "its checker passed an item whose evidence belonged to another, so what it passed cannot be trusted",
            )
            .await
        }
        Reviewed::Unavailable(_) => Ok(()),
    }
}
