//! What comes next: whether to plan at all, what the planner's answer may do, and what to ask.

use super::*;

pub(super) fn score(tasks: &[GoalTask], states: &[LineState]) -> i64 {
    let verified = tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_some())
        .count();
    (verified + states.iter().filter(|s| s.passed).count()) as i64
}

pub(super) fn fingerprint(
    goal: &Goal,
    tasks: &[GoalTask],
    states: &[LineState],
    last_post: i64,
) -> String {
    let mut out = format!(
        "v{} p{last_post} s{} h{}",
        goal.version,
        goal.spec.steering.len(),
        goal.hold_new.as_deref().unwrap_or("-")
    );
    for t in tasks {
        out.push_str(&format!(
            ";{}{}{}{}",
            t.display_id,
            t.status,
            u8::from(t.verified_at.is_some()),
            u8::from(t.dropped)
        ));
    }
    for s in states {
        out.push_str(&format!(";l{}:{}{}", s.line, s.value, u8::from(s.passed)));
    }
    out
}

/// Whether a step is free to be taken or already being worked on.
pub(super) fn has_work(env: &Env<'_>, tasks: &[GoalTask]) -> Result<bool> {
    for t in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none())
    {
        let going = t.status == t::STATUS_IN_PROGRESS || t.status == t::STATUS_READY_FOR_REVIEW;
        let free = t.status == t::STATUS_TO_DO
            && t.send_backs < MAX_SEND_BACKS
            && env
                .db
                .with_conn(|c| goals::claim_refusal(c, &t.task_id))?
                .is_none();
        if going || free {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) async fn plan_next(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let states = env.db.with_conn(|c| goals::lines(c, &goal.id))?;
    let posts = env
        .db
        .with_conn(|c| goals::posts(c, &goal.id, POSTS_READ))?;
    let print = fingerprint(goal, &tasks, &states, posts.last().map_or(0, |p| p.id));
    if print == goal.fingerprint && !goal.plan_due {
        return Ok(());
    }
    let busy = has_work(env, &tasks)?;
    let need = goal.plan_due
        || !busy
        || tasks
            .iter()
            .any(|t| !t.dropped && t.status == t::STATUS_BLOCKED);
    let keep = |env: &Env<'_>, stalled: i64, last: i64| -> Result<()> {
        env.db
            .with_conn(|c| goals::set_progress(c, &goal.id, stalled, last, &print))
    };
    if !need || goal.hold_new.is_some() {
        return keep(env, goal.stalled_passes, goal.last_score);
    }
    if waiting_on_owner(env.db, env.now)? >= MAX_WAITING_ON_OWNER {
        return Ok(());
    }
    let Some(planner) = env.planner else {
        return Ok(());
    };
    if env
        .event(goal, "plan_failed")?
        .is_some_and(|e| env.now - e.at < PLAN_RETRY_SECS)
    {
        return Ok(());
    }
    let items = tasks
        .iter()
        .filter(|t| t.item && !t.dropped && t.verified_at.is_some())
        .count() as i64;
    let target = goal.spec.count_target();
    let budget = goal.spec.start_budget();
    if target > 0 && goal.starts_used * 5 >= budget * 4 && items * 2 < target {
        return pause(
            env,
            goal,
            "most of its helper allowance is used with under half the result",
        )
        .await;
    }
    let score = score(&tasks, &states);
    // A round planned while a step is being worked or checked says nothing about progress yet.
    let going = tasks.iter().any(|t| {
        !t.dropped
            && t.verified_at.is_none()
            && (t.status == t::STATUS_IN_PROGRESS || t.status == t::STATUS_READY_FOR_REVIEW)
    });
    let stalled = if score > goal.last_score {
        0
    } else if going {
        goal.stalled_passes
    } else {
        goal.stalled_passes + 1
    };
    if stalled > STALL_PASSES {
        return no_progress(env, goal, score);
    }

    let fresh: Vec<PostRow> = posts.iter().rev().take(20).rev().cloned().collect();
    let answers: Vec<String> = env
        .db
        .with_conn(|c| goals::events(c, &goal.id, 100))?
        .into_iter()
        .filter(|e| e.kind == "unblocked")
        .take(5)
        .map(|e| e.text)
        .collect();
    let input = plan::input(goal, &states, &tasks, &fresh, &answers);
    let reply = planner.ask(plan::PLAN_RULES, &input).await;
    if !env.unchanged(goal)? {
        return Ok(());
    }
    let made = match reply
        .as_ref()
        .ok()
        .and_then(|r| plan::parse(r, goal.spec.done.len()))
    {
        Some(p) => p,
        None => {
            let why = reply.map_or_else(|e| format!("{e:#}"), |_| "not a plan".into());
            return env.log(goal, "plan_failed", &why);
        }
    };
    apply(env, goal, &tasks, made, busy)?;
    env.db
        .with_conn(|c| goals::set_plan_due(c, &goal.id, false))?;
    keep(env, stalled, score.max(goal.last_score))
}

pub(super) fn no_progress(env: &Env<'_>, goal: &Goal, score: i64) -> Result<()> {
    env.db.with_conn(|c| {
        goals::set_hold_new(c, &goal.id, Some("no progress"))?;
        goals::set_progress(c, &goal.id, 0, score, "")
    })?;
    ask_stuck(
        env,
        goal,
        plan::Stuck {
            what: format!("{STALL_PASSES} rounds of planning moved nothing"),
            tried: "the steps filed so far".into(),
            options: vec![
                "Try a different approach".into(),
                "Narrow it to what works".into(),
            ],
            meanwhile: "No new steps are filed. Work already running finishes.".into(),
            task: String::new(),
            draft: String::new(),
        },
    )
}

/// Raises the goal's one stuck card, unless one is already open.
pub(super) fn ask_stuck(env: &Env<'_>, goal: &Goal, stuck: plan::Stuck) -> Result<()> {
    if has_open_card(env.db, &goal.id, "blocked", env.now)? {
        return Ok(());
    }
    let task = if stuck.task.is_empty() {
        None
    } else {
        env.db.with_conn(|c| goals::task(c, &stuck.task))?
    };
    let task_id = task
        .filter(|t| t.goal_id == goal.id)
        .map(|t| t.task_id)
        .unwrap_or_default();
    // HQ sends nothing from this card: the owner sends the message, or asks HQ to in chat,
    // where each send has its own approval of the exact words.
    let meanwhile = if stuck.draft.is_empty() {
        stuck.meanwhile.clone()
    } else {
        format!(
            "{}\nA message you could send: {}",
            stuck.meanwhile, stuck.draft
        )
    };
    let spec = card::blocked_card(
        &goal.spec.title,
        &stuck.what,
        &stuck.tried,
        &stuck.options,
        &meanwhile,
    );
    env.log(
        goal,
        "options",
        &format!("{task_id}|{}", stuck.options.join("|")),
    )?;
    let id = key("blocked", goal, &task_id);
    if !raise(env.db, id.clone(), &spec, when(env))? {
        // The same step stuck a second time.
        raise(env.db, format!("{id}-{}", env.now), &spec, when(env))?;
    }
    env.record(goal, "stuck", &stuck.what)
}

pub(super) fn apply(
    env: &Env<'_>,
    goal: &Goal,
    tasks: &[GoalTask],
    made: plan::Plan,
    busy: bool,
) -> Result<()> {
    for (task, why) in &made.drop {
        let found = tasks.iter().find(|t| {
            (&t.display_id == task || &t.task_id == task) && !t.dropped && t.verified_at.is_none()
        });
        if let Some(t) = found {
            withdraw(env, t, &format!("HQ dropped this step: {why}"))?;
            env.record(goal, "dropped_step", &format!("{}: {why}", t.display_id))?;
        }
    }
    let why = if made.why.is_empty() {
        "next steps"
    } else {
        &made.why
    };
    let filed = env.db.with_conn(|c| {
        t::in_write_tx(c, |c| file::file_steps(c, goal, &made.steps, why, env.now))
    })?;
    if !filed.created.is_empty() {
        env.record(
            goal,
            "planned",
            &format!("Added {}: {why}", filed.created.join(", ")),
        )?;
    }
    for r in &made.refused {
        env.log(goal, "refused_step", r)?;
    }
    for _ in 0..filed.repeats {
        env.log(goal, "repeat", "a step already filed was asked for again")?;
    }
    if !filed.outside.is_empty() {
        ask_widen(env, goal, &filed.outside)?;
    }
    let asked = made.stuck.is_some();
    if let Some(stuck) = made.stuck {
        ask_stuck(env, goal, stuck)?;
    }
    // A stuck step is `unblock`'s to raise, on the card it shares with the others.
    let blocked = tasks
        .iter()
        .any(|t| !t.dropped && t.status == t::STATUS_BLOCKED);
    if filed.created.is_empty() && filed.outside.is_empty() && !asked && !busy && !blocked {
        ask_stuck(
            env,
            goal,
            plan::Stuck {
                what: "HQ has no next step it can take".into(),
                tried: why.to_string(),
                options: vec![
                    "Try a different approach".into(),
                    "Narrow it to what works".into(),
                ],
                meanwhile: "Nothing is running.".into(),
                task: String::new(),
                draft: String::new(),
            },
        )?;
    }
    Ok(())
}

/// A step reaches outside the scope: it is not filed, and the owner is asked.
pub(super) fn ask_widen(env: &Env<'_>, goal: &Goal, steps: &[Step]) -> Result<()> {
    if goal.pending.is_some() {
        return Ok(());
    }
    let mut wider = goal.spec.clone();
    let mut what = String::new();
    for s in steps {
        let mut adds = Vec::new();
        if let Some(f) = &s.folder
            && !wider.in_scope.folders.contains(f)
        {
            wider.in_scope.folders.push(f.clone());
            adds.push(format!("the folder {f}"));
        }
        if let Some(r) = &s.repo
            && !wider.in_scope.repos.contains(r)
        {
            wider.in_scope.repos.push(r.clone());
            adds.push(format!("the repository {r}"));
        }
        what.push_str(&format!("{}: needs {}\n", s.title, adds.join(" and ")));
    }
    env.db
        .with_conn(|c| goals::set_pending(c, &goal.id, Some(&wider)))?;
    raise(
        env.db,
        key("widen", goal, &env.now.to_string()),
        &card::widen_card(&goal.spec.title, &what),
        when(env),
    )?;
    env.record(
        goal,
        "widen",
        "Asked to widen the scope. That step does not run.",
    )
}
