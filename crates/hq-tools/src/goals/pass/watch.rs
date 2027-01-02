//! Watching what a goal already has going: a helper that shows nothing new, one that has been a
//! long time on its step, agents that keep getting stuck the same way, and a goal with no helper
//! starts left.

use hq_db::goals::Helper;

use super::*;

/// A helper whose screen has not changed for this long loses its step.
const QUIET_SECS: i64 = 2 * 3600;
/// A helper still at a usage limit or sign-in screen after this long loses its step. Longer than
/// the supervisor's stall time, so moving the same work to another agent is tried first.
const FAILED_SECS: i64 = 15 * 60;
/// A helper that changed nothing, posted nothing and showed nothing new for this long loses its
/// step.
const IDLE_SECS: i64 = 20 * 60;
/// How long a helper may be on a step before the owner is told, whatever its screen does.
const LONG_SECS: i64 = 4 * 3600;
/// A question this soon after the start, never answered, is the helper's opening one.
const OPENING_SECS: i64 = 120;

/// Whether the prompt a helper has waited at for `waited` seconds, long enough to lose its step,
/// came up as it started.
pub(super) fn opening_question(env: &Env<'_>, h: &Helper, waited: i64) -> bool {
    waited >= resume::PROMPT_WAIT_SECS && env.now - waited - h.started_at <= OPENING_SECS
}

/// Whether a step's block reason says `session` was stopped at its startup question, or at a
/// sign-in or error screen.
pub(super) fn turned_away(reason: &str, session: &str) -> bool {
    reason
        .split_once(&format!("`{session}` ("))
        .and_then(|(_, rest)| rest.split_once(") "))
        .is_some_and(|(_, said)| {
            [
                t::LANE_BLOCKED_AT_LAUNCH,
                t::LANE_ERROR_SCREEN,
                t::LANE_LOGIN_REFRESH,
            ]
            .iter()
            .any(|mark| said.starts_with(mark))
        })
}

/// Gives back the start of a helper that never got going, unless it turns out it did some work.
/// At most one allowance's worth is given back, so a goal cannot start helpers without end.
pub(super) fn never_began(env: &Env<'_>, goal: &Goal, task: &GoalTask, h: &Helper) -> Result<()> {
    let events = env
        .db
        .with_conn(|c| hq_db::harness_sessions_registry::list_events(c, &h.session_id, 500))?;
    if events
        .iter()
        .any(|e| e.kind == "finished" || e.kind == "commit")
        || env
            .db
            .with_conn(|c| goals::has_posted(c, &goal.id, &h.session_id))?
    {
        return Ok(());
    }
    let (since, free) = env.db.with_conn(|c| goals::free_starts(c, &goal.id))?;
    if h.started_at < since || free >= goal.spec.start_budget() {
        return Ok(());
    }
    env.db.with_conn(|c| goals::uncount_start(c, &goal.id))?;
    env.log(
        goal,
        "free_start",
        &format!(
            "{}: session `{}` never got going, so its start was not counted",
            task.display_id, h.session_id
        ),
    )?;
    // A card saying the starts ran out is no longer true.
    withdraw_cards(env.db, &goal.id, Some("starts"), false, env.now)
}

/// The agent named in "session `x` (agent) ...".
pub(super) fn agent_of(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("` (")?;
    rest.split_once(')').map(|(agent, _)| agent)
}

/// A helper that has stopped getting anywhere.
pub(super) struct Stopped {
    pub why: String,
    /// It never got going, so its start should not count.
    pub never_began: bool,
}

/// Why a helper whose screen stands still loses its step, if it does. The screen says so when it
/// ends in a limit or a refused sign-in, and otherwise what it left behind does. `at_prompt` is a
/// helper with a question up, which has its own, longer time.
pub(super) async fn silent(
    env: &Env<'_>,
    goal: &Goal,
    h: &Helper,
    at_prompt: bool,
) -> Result<Option<Stopped>> {
    let session = &h.session_id;
    let Some(since) = env.crew.quiet_since(session).await else {
        return Ok(None);
    };
    let secs = env.now - since;
    if secs < FAILED_SECS {
        return Ok(None);
    }
    // One that waits on the owner's card is not silent, and stopping it would withdraw the card.
    let asked = env
        .db
        .with_conn(|c| hq_db::owner_asks::waiting(c, env.now))?
        .iter()
        .any(|w| w.ask.dedup_key.contains(session.as_str()));
    if asked {
        return Ok(None);
    }
    let agent = env
        .db
        .with_conn(|c| hq_db::harness_sessions_registry::get(c, session))?
        .map(|row| row.harness)
        .unwrap_or_default();
    let named = format!("session `{session}` ({agent})");
    if let Some(words) = env.crew.lane_failure(session).await {
        let untouched = env.crew.untouched(session).await;
        let left = if untouched {
            ""
        } else {
            ". Anything it changed is still in its folder"
        };
        return Ok(Some(Stopped {
            why: format!("{named} stopped because {words}{left}"),
            never_began: untouched,
        }));
    }
    if secs >= QUIET_SECS {
        return Ok(Some(Stopped {
            why: format!(
                "{named} showed nothing new on its screen for {} hours",
                secs / 3600
            ),
            never_began: false,
        }));
    }
    let idle = secs >= IDLE_SECS
        && !at_prompt
        && !env
            .db
            .with_conn(|c| goals::has_posted(c, &goal.id, session))?
        && env.crew.untouched(session).await;
    Ok(idle.then(|| Stopped {
        why: format!(
            "{named} showed nothing new for {} minutes and changed no file",
            secs / 60
        ),
        never_began: false,
    }))
}

/// Says once that a helper has been a long time on its step. It is left to work.
pub(super) fn long_running(env: &Env<'_>, goal: &Goal, task: &GoalTask, h: &Helper) -> Result<()> {
    let secs = env.now - h.started_at;
    if secs < LONG_SECS {
        return Ok(());
    }
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 300))?;
    if events
        .iter()
        .any(|e| e.kind == "long_helper" && e.text.contains(&h.session_id))
    {
        return Ok(());
    }
    env.record(
        goal,
        "long_helper",
        &format!(
            "{}: session `{}` has been on it for {} hours without handing it in",
            task.display_id,
            h.session_id,
            secs / 3600
        ),
    )
}

/// Writes down that a helper got stuck, so its agent is passed over for a while. A second one
/// that got stuck although the first was already known means HQ had no other agent to give the
/// step: it stops starting and says why, instead of spending starts on the same thing.
pub(super) fn got_stuck(
    env: &Env<'_>,
    goal: &Goal,
    task: &GoalTask,
    h: &Helper,
    why: &str,
) -> Result<()> {
    let Some(agent) = agent_of(why).filter(|agent| !agent.is_empty()) else {
        return Ok(());
    };
    let events = env.db.with_conn(|c| goals::events(c, &goal.id, 200))?;
    let again = events.iter().any(|e| {
        e.kind == "agent_stuck"
            && env.now - e.at < resume::AVOID_SECS
            && e.at <= h.started_at
            && agent_of(&e.text) == Some(agent)
    });
    env.log(goal, "agent_stuck", &format!("{}: {why}", task.display_id))?;
    if !again || goal.hold_new.is_some() || has_open_card(env.db, &goal.id, "blocked", env.now)? {
        return Ok(());
    }
    env.db
        .with_conn(|c| goals::set_hold_new(c, &goal.id, Some("no progress")))?;
    let reason = why
        .split_once(&format!("({agent}) "))
        .map_or(why, |(_, rest)| rest);
    next::ask_stuck(
        env,
        goal,
        plan::Stuck {
            what: format!(
                "{agent} helpers got stuck twice and HQ had no other to use. The last one {reason}"
            ),
            tried: "starting another after the first got stuck".into(),
            choices: vec![card::Choice {
                question: String::new(),
                options: vec!["Try again now".into(), "Narrow it to what works".into()],
            }],
            meanwhile: "No new steps start until you answer.".into(),
            ..plan::Stuck::default()
        },
    )
}

/// Whether a card that offers more helper starts is already waiting.
fn starts_asked(env: &Env<'_>, goal: &Goal) -> Result<bool> {
    let waiting = env
        .db
        .with_conn(|c| hq_db::owner_asks::waiting(c, env.now))?;
    Ok(waiting.iter().any(|w| {
        super::super::parse_key(&w.ask.dedup_key).is_some_and(|(_, g, _, _)| g == goal.id)
            && serde_json::from_str::<Vec<hq_core::ask::AskQuestion>>(&w.ask.questions_json)
                .is_ok_and(|qs| qs.iter().any(|q| q.id == card::STARTS))
    }))
}

/// Says as soon as the starts are used up, also while a helper is still listed or no step can
/// start yet. With neither, the goal pauses and its card says so.
pub(super) fn out_of_starts(env: &Env<'_>, goal: &Goal) -> Result<()> {
    let Some(budget) = next::spent_starts(goal) else {
        return Ok(());
    };
    let helpers = env.db.with_conn(|c| goals::helpers(c, &goal.id))?;
    let tasks = env.db.with_conn(|c| goals::tasks(c, &goal.id))?;
    let mut left = false;
    for task in tasks
        .iter()
        .filter(|t| !t.dropped && t.verified_at.is_none())
    {
        if task.status == t::STATUS_BLOCKED {
            left = true;
        }
        if task.status != t::STATUS_TO_DO {
            continue;
        }
        left = true;
        let startable = task.send_backs < MAX_SEND_BACKS
            && env
                .db
                .with_conn(|c| goals::claim_refusal(c, &task.task_id))?
                .is_none();
        if startable && helpers.is_empty() {
            return Ok(());
        }
    }
    if !left || starts_asked(env, goal)? {
        return Ok(());
    }
    // One card for each time the starts run out: "Not yet" is not asked again.
    let (since, free) = env.db.with_conn(|c| goals::free_starts(c, &goal.id))?;
    let spec = card::starts_card(&goal.spec.title, budget, helpers.len());
    if raise(
        env.db,
        key("starts", goal, &format!("{since}-{free}")),
        &spec,
        when(env),
    )? {
        env.record(
            goal,
            "out_of_starts",
            &format!("It used all {budget} of its helper starts"),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reason_hq_wrote_for_this_session_turns_a_start_away() {
        for mark in [
            t::LANE_BLOCKED_AT_LAUNCH,
            t::LANE_ERROR_SCREEN,
            t::LANE_LOGIN_REFRESH,
        ] {
            let reason = format!("session `hs-a` (codex) {mark}, so nothing ran");
            assert!(turned_away(&reason, "hs-a"), "{reason}");
            assert!(!turned_away(&reason, "hs-b"), "{reason}");
        }
        let said = format!(
            "session `hs-a` (codex) {}. The page {}",
            t::REPORTED_BLOCKED,
            t::LANE_ERROR_SCREEN
        );
        assert!(!turned_away(&said, "hs-a"), "{said}");
    }
}
