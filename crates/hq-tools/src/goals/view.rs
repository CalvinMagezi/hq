//! What a goal looks like to whoever asks: the tool's `goal_get`, the Goals page and the phone.

use anyhow::Result;
use hq_core::goal::{Check, OUTSIDE_AGENT_INSTRUCTION, POSTS_SHOWN, State};
use hq_db::Database;
use hq_db::goals::{self, Goal, GoalTask};
use serde_json::{Value, json};

use super::parse_key;

/// The done lines with what they read now.
fn lines(goal: &Goal, states: &[goals::LineState], tasks: &[GoalTask]) -> Vec<Value> {
    goal.spec
        .done
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let n = i as i64 + 1;
            let s = states.iter().find(|s| s.line == n);
            let value = match l.check {
                Check::Count => tasks
                    .iter()
                    .filter(|t| t.line == n && t.item && t.verified_at.is_some())
                    .count() as i64,
                _ => i64::from(s.is_some_and(|s| s.passed)),
            };
            json!({
                "line": n,
                "text": l.text,
                "check": l.check.kind(),
                "target": l.target,
                "value": value.min(l.target),
                "passed": s.is_some_and(|s| s.passed),
                "paused": s.is_some_and(|s| s.paused),
                "detail": s.map(|s| super::report::plain(&s.detail)).unwrap_or_default(),
            })
        })
        .collect()
}

/// Cards that wait for the owner: the goal's own, and those of the helpers working for it.
fn waiting(db: &Database, goal: &Goal, now: i64) -> Result<Vec<Value>> {
    let helpers = db.with_conn(|c| goals::helpers(c, &goal.id))?;
    Ok(db
        .with_conn(|c| hq_db::owner_asks::waiting(c, now))?
        .into_iter()
        .filter(|w| {
            let key = &w.ask.dedup_key;
            // A card from before the last start or edit answers nothing any more.
            parse_key(key).is_some_and(|(_, g, v, _)| g == goal.id && v == goal.version)
                || helpers.iter().any(|h| key.contains(&h.session_id))
        })
        .map(|w| json!({ "ask_id": w.ask.id, "title": w.ask.title }))
        .collect())
}

/// Where a goal stands this minute, in one word that the Goals page and the phone turn into
/// their own sentence. The order matters: a card the owner has to answer is said before the
/// helpers still working on other steps.
fn standing(goal: &Goal, cards: usize, helpers: usize) -> &'static str {
    match goal.state {
        State::Draft | State::Clarifying => "setup",
        State::Ready => "ready",
        State::Met => "met",
        State::Dropped => "dropped",
        _ if cards > 0 => "needs_you",
        State::Paused => "paused",
        _ if helpers > 0 => "working",
        _ if goal.starts_used >= goal.spec.start_budget() => "out_of_starts",
        _ if goal.hold_new.is_some() => "on_hold",
        State::WaitingOutside => "waiting_outside",
        _ => "idle",
    }
}

/// What is happening on a goal: the helpers on it now, the step that comes after, and when
/// anything was last written down.
fn happening(
    db: &Database,
    goal: &Goal,
    tasks: &[GoalTask],
    cards: usize,
    now: i64,
) -> Result<Value> {
    let blockers = super::blockers::of(db, goal, now)?;
    db.with_conn(|c| {
        let helpers = goals::helpers(c, &goal.id)?;
        let mut working = Vec::new();
        for helper in &helpers {
            let session = hq_db::harness_sessions_registry::get(c, &helper.session_id)?;
            let step = tasks.iter().find(|t| t.task_id == helper.task_id);
            working.push(json!({
                "step": step.map(|t| t.title.as_str()).unwrap_or_default(),
                "agent": session.as_ref().map(|s| s.harness.as_str()),
                "computer": session.as_ref().map(|s| s.host.as_str()),
                "since": helper.started_at,
            }));
        }
        let next = tasks.iter().find(|t| {
            !t.dropped
                && t.status == hq_db::tasks::STATUS_TO_DO
                && !helpers.iter().any(|h| h.task_id == t.task_id)
        });
        Ok(json!({
            "kind": standing(goal, cards, helpers.len()),
            "working": working,
            "blockers": blockers,
            "next": next.filter(|_| goal.state.is_running()).map(|t| t.title.as_str()),
            "updated_at": goals::events(c, &goal.id, 1)?.first().map(|e| e.at),
        }))
    })
}

/// One row of the goals list.
pub fn summary(db: &Database, goal: &Goal, now: i64) -> Result<Value> {
    let (states, tasks) =
        db.with_conn(|c| Ok((goals::lines(c, &goal.id)?, goals::tasks(c, &goal.id)?)))?;
    let waits = waiting(db, goal, now)?;
    // The model families whose work has passed: a goal is meant to draw on more than one.
    let mut providers: Vec<&str> = tasks
        .iter()
        .filter(|t| t.verified_at.is_some() && !t.dropped)
        .filter_map(|t| t.evidence.get("worked_by").and_then(Value::as_str))
        .filter(|f| !f.is_empty())
        .collect();
    providers.sort_unstable();
    providers.dedup();
    let now_at = happening(db, goal, &tasks, waits.len(), now)?;
    Ok(json!({
        "id": goal.id,
        "title": goal.spec.title,
        "area": goal.spec.area,
        "state": goal.state.as_str(),
        "lines": lines(goal, &states, &tasks),
        "open_tasks": tasks.iter().filter(|t| t.is_open()).count(),
        "waiting_on_you": waits,
        "providers": providers,
        "pause_reason": goal.pause_reason,
        "now": now_at,
        "ends_on": goal.ends_on,
        "review_on": goal.review_on,
    }))
}

/// The things to watch from day one: each rising number says a guard is not holding.
fn watch(db: &Database, goal: &Goal, tasks: &[GoalTask], waiting: usize) -> Result<Value> {
    let (events, posts) = db.with_conn(|c| {
        Ok((
            goals::events(c, &goal.id, 1000)?,
            goals::posts(c, &goal.id, 1000)?.len(),
        ))
    })?;
    let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
    let passed = tasks.iter().filter(|t| t.verified_at.is_some()).count();
    let budget = goal.spec.start_budget().max(1);
    Ok(json!({
        "repeats_filed": count("repeat"),
        "lines_later_false": count("line_false"),
        "posts_per_finished_task": (passed > 0).then(|| (posts as f64 / passed as f64 * 10.0).round() / 10.0),
        "helper_allowance_used_pct": goal.starts_used * 100 / budget,
        "cards_waiting": waiting,
        "set_aside_as_extra": count("spare"),
    }))
}

/// The history in the owner's words: step titles for task ids, and no connection errors.
fn readable(mut events: Vec<goals::Event>, tasks: &[GoalTask]) -> Vec<goals::Event> {
    for e in &mut events {
        // Older entries called a part of the goal a done line.
        let text = super::report::plain(&e.text).replace("Done line ", "Part ");
        e.text = super::report::titled(&text, tasks);
    }
    events
}

/// One goal in full.
pub fn full(db: &Database, goal_id: &str, now: i64) -> Result<Value> {
    let goal = db.with_conn(|c| goals::require(c, goal_id))?;
    let mut out = summary(db, &goal, now)?;
    let (tasks, posts, events) = db.with_conn(|c| {
        Ok((
            goals::tasks(c, goal_id)?,
            goals::posts(c, goal_id, POSTS_SHOWN)?,
            goals::events(c, goal_id, 30)?,
        ))
    })?;
    let waits = out["waiting_on_you"].as_array().map_or(0, Vec::len);
    let watched = watch(db, &goal, &tasks, waits)?;
    let holders = db.with_conn(|c| {
        let mut held = std::collections::HashMap::new();
        for t in &tasks {
            if t.status == "in_progress"
                && let Some(lease) = hq_db::tasks::list_work_sessions(c, &t.task_id, 1)?
                    .into_iter()
                    .next()
                && lease.ended_at.is_none()
            {
                held.insert(t.task_id.clone(), lease.actor);
            }
        }
        Ok(held)
    })?;
    let task_rows: Vec<Value> = tasks
        .iter()
        .filter(|t| !t.dropped)
        .map(|t| {
            json!({
                "task": t.display_id,
                "title": t.title,
                "status": t.status,
                "line": t.line,
                "skill": t.skill,
                "item": t.item,
                "held_by": holders.get(&t.task_id),
                "passed_check": t.verified_at.is_some(),
                "evidence": t.evidence,
            })
        })
        .collect();
    let spec = &goal.spec;
    let more = json!({
        "why": spec.why,
        "in_scope": spec.in_scope,
        "out_of_scope": spec.out_of_scope,
        "needs_owner": spec.needs_owner,
        "assumptions": spec.assumptions,
        "steering": spec.steering,
        "owner_said": super::owner_said(db, &goal)?,
        "helpers_at_once": spec.helpers_at_once,
        "version": goal.version,
        "initiative_id": goal.initiative_id,
        "note": goal.note_path,
        "holding": goal.hold_new,
        "tasks": task_rows,
        "board": posts,
        "history": readable(events, &tasks),
        "outside_agent_instruction": OUTSIDE_AGENT_INSTRUCTION,
        "watch": watched,
    });
    if let (Some(out), Some(more)) = (out.as_object_mut(), more.as_object()) {
        out.extend(more.clone());
    }
    Ok(out)
}
