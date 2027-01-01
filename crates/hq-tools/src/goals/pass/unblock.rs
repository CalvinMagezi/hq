//! A stuck step: another way first, which is another helper, then another step (the planner's),
//! and only then the owner. Blocks of one goal that come close together share one card.

use super::*;

/// How long a block waits for others to join its card, while the goal still has work to do.
pub(super) const BATCH_SECS: i64 = 900;

pub(super) async fn unblock(env: &Env<'_>, goal: &Goal) -> Result<()> {
    // One stuck card at a time: an HQ that raised one each pass has a pile of the same question.
    withdraw_cards(env.db, &goal.id, Some("blocked"), true, env.now)?;
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 300))?;
    let mut stuck: Vec<(&GoalTask, String, i64)> = Vec::new();
    for task in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none() && t.status == t::STATUS_BLOCKED)
    {
        let reason = env
            .db
            .with_conn(|c| t::get_task(c, &task.task_id))?
            .and_then(|x| x.blocked_reason)
            .unwrap_or_else(|| "no reason given".into());
        let mine = format!("{}: ", task.display_id);
        let line = format!("{mine}{reason}");
        // A step sent back too often has had its other ways: only the owner can reopen it.
        if task.send_backs < MAX_SEND_BACKS
            && !events
                .iter()
                .any(|e| e.kind == "another_way" && e.text.starts_with(&mine))
        {
            try_again(env, goal, task, &reason)?;
            env.record(goal, "another_way", &line)?;
            continue;
        }
        // Newest first: a block logged before the owner's last answer is an older one.
        let since = events
            .iter()
            .take_while(|e| e.kind != "unblocked")
            .find(|e| e.kind == "blocked_again" && e.text.starts_with(&mine))
            .map(|e| e.at);
        if since.is_none() {
            env.log(goal, "blocked_again", &line)?;
        }
        stuck.push((task, reason, since.unwrap_or(env.now)));
    }
    let Some(oldest) = stuck.iter().map(|s| s.2).min() else {
        return Ok(());
    };
    let busy = has_work(env, &tasks)?;
    if (busy && env.now - oldest < BATCH_SECS)
        || has_open_card(env.db, &goal.id, "blocked", env.now)?
    {
        return Ok(());
    }
    let what: Vec<String> = stuck
        .iter()
        .map(|(t, why, _)| format!("{} {} ({why})", t.display_id, t.title))
        .collect();
    let needs: Vec<String> = stuck
        .iter()
        .map(|(t, why, _)| format!("{}: {why}", t.title))
        .collect();
    // One card covers them all, so the note answers its one question, whichever step it is about.
    let note = env
        .look(goal, &needs)
        .await
        .map(|n| card::Note { question: 0, ..n });
    if !env.unchanged(goal)? {
        return Ok(());
    }
    let mut spec = card::stuck_card(
        &goal.spec.title,
        &what,
        if busy {
            "Other steps carry on."
        } else {
            "Nothing else is running."
        },
        busy,
        next::spent_starts(goal),
    );
    if let Some(note) = &note {
        card::offer_note(&mut spec, note);
    }
    let id = key("blocked", goal, "");
    if !raise(env.db, id.clone(), &spec, when(env))? {
        raise(env.db, format!("{id}-{}", env.now), &spec, when(env))?;
    }
    env.record(goal, "stuck", &what.join("; "))
}

fn try_again(env: &Env<'_>, goal: &Goal, task: &GoalTask, reason: &str) -> Result<()> {
    let text = format!("The last attempt got stuck: {reason}. Try another way.");
    env.db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            check::move_task(c, &task.task_id, t::STATUS_TO_DO)?;
            t::add_comment(c, &task.task_id, file::PLANNER, &text, None)?;
            goals::set_plan_due(c, &goal.id, true)
        })
    })
}
