//! What the owner's taps on a goal's cards do. These are the only writes that start, widen, renew
//! or reopen a goal. Each one reads the stored record, never chat text, and a card made for an
//! older version of the goal does nothing that widens.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_core::ask::{Answers, AskQuestion};
use hq_core::charter::{Allowance, Charter, Fields, Pace, Scope};
use hq_core::goal::card::{HOW_TO_GO_ON, STARTS, STARTS_MORE};
use hq_core::goal::{MAX_ACTIVE, Spec, State};
use hq_db::Database;
use hq_db::goals::{self, Goal, LineState};
use hq_db::owner_asks::Ask;
use serde_json::{Value, json};

use super::checks::{self, Probe};
use super::reach;
use super::{charter_scope, file, note, parse_key, withdraw_cards};

/// How many of the owner's steering lines a goal keeps.
const MAX_STEERING: usize = 10;

pub const DAY: i64 = 86_400;
/// How long one charter of a goal lasts before HQ renews it (the longest a charter may).
const CHARTER_SECS: i64 = 72 * 3600;
/// How long a resumed or extended goal gets before it must end.
const MORE_DAYS: i64 = 14;

/// What an answer needs.
pub struct Cx<'a> {
    pub db: &'a Database,
    pub vault: &'a Path,
    pub probe: &'a dyn Probe,
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The charter one yes on the goal card opens. Built from the stored fields only.
pub fn build_charter(spec: &Spec, tasks: Vec<String>) -> Result<Charter, String> {
    Charter::from_fields(Fields {
        goal: &clip(&spec.title, 200),
        done: spec.done.iter().map(|l| clip(&l.text, 200)).collect(),
        scope: Scope {
            hosts: spec.in_scope.hosts.clone(),
            folders: spec.in_scope.folders.clone(),
            repos: spec.in_scope.repos.clone(),
            tasks,
        },
        classes: None,
        allowance: Some(Allowance::new(
            spec.owner_reserve_percent,
            Pace::Warn,
            None,
        )?),
        helpers_at_once: Some(spec.helpers_at_once),
        no_progress_turns: None,
        time_limit_secs: Some(CHARTER_SECS),
        expected: Vec::new(),
        walk_away: false,
    })
}

/// Opens or renews the goal's charter with the goal's own scope, and the computers HQ moved its
/// running helpers to.
pub fn renew_charter(db: &Database, goal: &Goal, now: i64) -> Result<()> {
    renew_charter_with(db, goal, &[], now)
}

/// [`renew_charter`] for a helper about to start at `places`.
pub fn renew_charter_with(
    db: &Database,
    goal: &Goal,
    places: &[(String, Option<String>)],
    now: i64,
) -> Result<()> {
    let mut all = db.with_conn(|c| goals::helper_places(c, &goal.id, true))?;
    all.extend_from_slice(places);
    let spec = reach::widened(&goal.spec, &all);
    let initiative = goal.initiative_id.iter().cloned().collect();
    let charter = build_charter(&spec, initiative).map_err(|e| anyhow::anyhow!(e))?;
    hq_db::charters::create(db, &charter_scope(&goal.id), &charter, now)?;
    Ok(())
}

pub fn end_charter(db: &Database, goal_id: &str, now: i64) -> Result<()> {
    hq_db::charters::end_scope(
        db,
        &charter_scope(goal_id),
        hq_core::charter::EndWhy::Stopped,
        now,
    )?;
    Ok(())
}

/// Pauses or drops a goal at once: saves are refused from this moment and its charter ends. The
/// loop's next pass stops its helpers.
pub fn stop(cx: &Cx<'_>, goal: &Goal, to: State, why: &str, now: i64) -> Result<bool> {
    let from = [
        State::Draft,
        State::Clarifying,
        State::Ready,
        State::Active,
        State::WaitingOnOwner,
        State::WaitingOutside,
        State::Paused,
        State::Met,
    ];
    let from: Vec<State> = from
        .into_iter()
        .filter(|s| *s != to && (to == State::Dropped || *s != State::Met))
        .collect();
    let moved = cx
        .db
        .with_conn(|c| goals::transition(c, &goal.id, &from, to, Some(why), now))?;
    if moved {
        end_charter(cx.db, &goal.id, now)?;
        if to == State::Dropped {
            // Nothing is left to answer on a goal that is gone.
            withdraw_cards(cx.db, &goal.id, None, false, now)?;
        }
        cx.db
            .with_conn(|c| goals::log(c, &goal.id, to.as_str(), why, now))?;
        if goal.note_path.is_some() {
            note::append(cx.vault, goal, &format!("{}: {why}", to.as_str()), now)?;
        }
    }
    Ok(moved)
}

/// Adds the owner's steering, in the owner's words. Claims made before it must be read again.
pub fn steer(cx: &Cx<'_>, goal: &Goal, text: &str, now: i64) -> Result<()> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text.chars().count() > 300 {
        bail!("give `text`: the owner's steering in under 300 characters");
    }
    if !goal.state.takes_work() {
        bail!(
            "{} is {}, so there is nothing to steer",
            goal.id,
            goal.state.as_str()
        );
    }
    let mut spec = goal.spec.clone();
    spec.steering.push(text.clone());
    if spec.steering.len() > MAX_STEERING {
        spec.steering.remove(0);
    }
    cx.db.with_conn(|c| {
        goals::set_spec(c, &goal.id, &spec, goal.state, now)?;
        goals::set_plan_due(c, &goal.id, true)?;
        if goal.first_three == "asked" {
            goals::set_first_three(c, &goal.id, "answered")?;
        }
        goals::log(c, &goal.id, "steer", &text, now)
    })?;
    if goal.note_path.is_some() {
        note::append(cx.vault, goal, &format!("Steer: {text}"), now)?;
    }
    Ok(())
}

/// Pauses every running goal at once, for Stop everything.
pub fn pause_all(db: &Database, why: &str) -> Result<usize> {
    let now = chrono::Utc::now().timestamp();
    let mut paused = 0;
    for goal in db.with_conn(goals::running)? {
        let from = [State::Active, State::WaitingOnOwner, State::WaitingOutside];
        let moved =
            db.with_conn(|c| goals::transition(c, &goal.id, &from, State::Paused, Some(why), now))?;
        if moved {
            end_charter(db, &goal.id, now)?;
            db.with_conn(|c| goals::log(c, &goal.id, "paused", why, now))?;
            paused += 1;
        }
    }
    Ok(paused)
}

fn other_active(cx: &Cx<'_>, goal_id: &str) -> Result<usize> {
    let running = cx.db.with_conn(goals::running)?;
    Ok(running.iter().filter(|g| g.id != goal_id).count())
}

/// Start: fixes the checks, files the first tasks, opens the charter and sets the goal running.
pub async fn start(cx: &Cx<'_>, goal: &Goal, now: i64) -> Result<String> {
    if goal.state != State::Ready {
        bail!(
            "{} is {}, not waiting to start",
            goal.id,
            goal.state.as_str()
        );
    }
    if other_active(cx, &goal.id)? >= MAX_ACTIVE {
        bail!("{MAX_ACTIVE} goals are already running. Pause or finish one, then tap Start again");
    }
    // Frozen before anything moves, so a check that cannot be read stops the start.
    let mut frozen = Vec::new();
    for line in &goal.spec.done {
        frozen.push(
            checks::freeze(cx.probe, &line.check)
                .await
                .map_err(|e| anyhow::anyhow!(e))?,
        );
    }
    let title = goal.spec.title.clone();
    let initiative = cx.db.with_conn(|c| file::initiative(c, goal))?;
    let moved = cx
        .db
        .with_conn(|c| goals::transition(c, &goal.id, &[State::Ready], State::Active, None, now))?;
    if !moved {
        bail!("this goal was already started");
    }
    let note_path = note::path(goal);
    cx.db.with_conn(|c| {
        goals::set_initiative(c, &goal.id, &initiative, &note_path)?;
        goals::set_dates(
            c,
            &goal.id,
            now + goal.spec.review_every_days * DAY,
            now + goal.spec.ends_in_days * DAY,
        )?;
        goals::set_cap_items(c, &goal.id, goal.spec.is_list())?;
        goals::clear_lines(c, &goal.id)?;
        for (i, frozen) in frozen.into_iter().enumerate() {
            goals::put_line(
                c,
                &goal.id,
                &LineState {
                    line: i as i64 + 1,
                    frozen,
                    ..LineState::default()
                },
            )?;
        }
        Ok(())
    })?;
    let goal = cx.db.with_conn(|c| goals::require(c, &goal.id))?;
    let filed = cx.db.with_conn(|c| {
        hq_db::tasks::in_write_tx(c, |c| {
            file::file_steps(
                c,
                &goal,
                &goal.spec.first_steps,
                "the plan the owner approved",
                now,
            )
        })
    })?;
    renew_charter(cx.db, &goal, now).context("the goal's charter could not be opened")?;
    let line = format!(
        "Started. {} first tasks filed. Scope and checks are as on the goal card.",
        filed.created.len()
    );
    cx.db.with_conn(|c| {
        goals::set_plan_due(c, &goal.id, filed.created.is_empty())?;
        goals::log(c, &goal.id, "started", &line, now)
    })?;
    note::append(cx.vault, &goal, &line, now)?;
    Ok(format!(
        "Started {title}. {} first tasks filed.",
        filed.created.len()
    ))
}

/// Applies the stored change the owner just said yes to.
fn apply_pending(cx: &Cx<'_>, goal: &Goal, now: i64) -> Result<String> {
    let Some(text) = &goal.pending else {
        bail!("there is no change waiting");
    };
    let spec: Spec = serde_json::from_str(text)?;
    cx.db.with_conn(|c| {
        goals::set_spec(c, &goal.id, &spec, goal.state, now)?;
        goals::set_pending(c, &goal.id, None)?;
        goals::set_plan_due(c, &goal.id, true)?;
        if goal.ends_on.is_some() {
            goals::set_dates(
                c,
                &goal.id,
                now + spec.review_every_days * DAY,
                now + spec.ends_in_days * DAY,
            )?;
        }
        goals::set_cap_items(c, &goal.id, spec.is_list())?;
        goals::log(c, &goal.id, "changed", "The owner approved a change", now)
    })?;
    let goal = cx.db.with_conn(|c| goals::require(c, &goal.id))?;
    if goal.state.is_running() {
        renew_charter(cx.db, &goal, now)?;
        note::append(cx.vault, &goal, "The owner approved a change", now)?;
    }
    Ok("The change is in.".into())
}

/// Sets a paused or met goal running again for two more weeks.
pub fn resume(cx: &Cx<'_>, goal: &Goal, now: i64) -> Result<String> {
    if other_active(cx, &goal.id)? >= MAX_ACTIVE {
        bail!("{MAX_ACTIVE} goals are already running. Pause or finish one first");
    }
    let moved = cx.db.with_conn(|c| {
        goals::transition(
            c,
            &goal.id,
            &[State::Paused, State::Met],
            State::Active,
            None,
            now,
        )
    })?;
    if !moved {
        bail!(
            "{} is {}, so there is nothing to resume",
            goal.id,
            goal.state.as_str()
        );
    }
    let ends = goal.ends_on.unwrap_or(0).max(now + MORE_DAYS * DAY);
    cx.db.with_conn(|c| {
        goals::set_dates(c, &goal.id, now + goal.spec.review_every_days * DAY, ends)?;
        goals::set_hold_new(c, &goal.id, None)?;
        goals::set_progress(c, &goal.id, 0, goal.last_score, "")?;
        goals::set_starts_used(c, &goal.id, 0)?;
        goals::set_plan_due(c, &goal.id, true)?;
        goals::log(c, &goal.id, "resumed", "The owner resumed the goal", now)
    })?;
    withdraw_cards(cx.db, &goal.id, Some("starts"), false, now)?;
    let goal = cx.db.with_conn(|c| goals::require(c, &goal.id))?;
    retry_blocked(
        cx,
        &goal,
        "",
        "The owner resumed the goal. Try this step again.",
    )?;
    renew_charter(cx.db, &goal, now)?;
    Ok("Running again.".into())
}

fn say(text: &str) -> Value {
    json!({ "done": text })
}

/// A message the app sends in the owner's own chat, as a brief's Kick off does.
fn send(text: String) -> Value {
    json!({ "send": text })
}

/// What the owner answered to one question of a card.
#[derive(Debug, Clone, Default)]
pub struct Pick {
    /// The question's id.
    pub question: String,
    /// The question as the card asked it.
    pub asked: String,
    /// The option tapped, empty when the owner typed instead.
    pub option: String,
    /// What the owner chose, in full: the whole option, or their own words.
    pub words: String,
    pub typed: bool,
}

/// The answers in the order the card asked, each with the whole text of what was chosen.
fn picks(ask: &Ask, answers: &Answers) -> Vec<Pick> {
    let questions: Vec<AskQuestion> = serde_json::from_str(&ask.questions_json).unwrap_or_default();
    questions
        .iter()
        .filter_map(|q| {
            let a = answers.get(&q.id)?;
            let typed = a.other.as_deref().is_some_and(|t| !t.is_empty());
            let option = a.options.first().cloned().unwrap_or_default();
            let words = match a.other.as_deref().filter(|_| typed) {
                Some(text) => text.to_string(),
                None => q
                    .options
                    .iter()
                    .find(|o| o.id == option)
                    .map(|o| o.description.clone().unwrap_or_else(|| o.label.clone()))
                    .unwrap_or_default(),
            };
            Some(Pick {
                question: q.id.clone(),
                asked: q.question.clone(),
                option,
                words,
                typed,
            })
        })
        .collect()
}

/// The extra fields for the answer's response, or `None` when the ask is not a goal's.
pub async fn answer(cx: &Cx<'_>, ask: &Ask, answers: &Answers) -> Option<Value> {
    let (kind, goal_id, version, extra) = parse_key(&ask.dedup_key)?;
    let picks = picks(ask, answers);
    let now = chrono::Utc::now().timestamp();
    Some(
        match act(cx, kind, goal_id, version, extra, &picks, now).await {
            Ok(v) => v,
            Err(e) => json!({ "refused": e.to_string() }),
        },
    )
}

/// One answered card. Every kind but a stuck card asks one question.
pub async fn act(
    cx: &Cx<'_>,
    kind: &str,
    goal_id: &str,
    version: i64,
    extra: &str,
    picks: &[Pick],
    now: i64,
) -> Result<Value> {
    let goal = cx.db.with_conn(|c| goals::require(c, goal_id))?;
    let picked = picks.first().map_or("", |p| p.option.as_str());
    let text = picks
        .first()
        .filter(|p| p.typed)
        .map_or("", |p| p.words.as_str());
    let widening = matches!(
        (kind, picked),
        ("card", "start")
            | ("change", "yes")
            | ("widen", "yes")
            | ("review", "on")
            | ("paused", "resume")
            | ("starts", STARTS_MORE)
    );
    if widening && goal.version != version {
        bail!(
            "the goal changed since this card was made, so it does nothing. Ask HQ for a new card"
        );
    }
    let log = |what: &str| -> Result<()> {
        cx.db
            .with_conn(|c| goals::log(c, &goal.id, "answer", what, now))
    };
    if !text.is_empty() {
        log(&format!("The owner answered: {text}"))?;
    }
    Ok(match (kind, picked) {
        ("card", "start") => say(&start(cx, &goal, now).await?),
        ("card", "change") => send(format!(
            "I want to change {goal_id} before it starts. Ask me what to change."
        )),
        ("card", "later") => {
            cx.db.with_conn(|c| {
                goals::transition(c, &goal.id, &[State::Ready], State::Draft, None, now)
            })?;
            say("Kept as a draft.")
        }
        ("three", "more") => {
            cx.db.with_conn(|c| {
                goals::set_first_three(c, &goal.id, "answered")?;
                goals::set_plan_due(c, &goal.id, true)
            })?;
            log("The owner looked at the first three and said: more like these")?;
            say("More like these.")
        }
        ("three", "change") => send(format!(
            "I want to steer {goal_id} after seeing the first three results. Ask me what to change."
        )),
        ("three", "stop") | ("review", "drop") | ("paused", "drop") => {
            stop(cx, &goal, State::Dropped, "the owner stopped it", now)?;
            say("Dropped.")
        }
        ("met", "close") => {
            log("The owner closed the goal")?;
            say("Closed.")
        }
        ("met", "extend") => send(format!(
            "I want to extend {goal_id}. Ask me the new target, then propose the change."
        )),
        ("met", "drop") => {
            stop(cx, &goal, State::Dropped, "the owner dropped it", now)?;
            say("Dropped.")
        }
        ("review", "on") => {
            cx.db.with_conn(|c| {
                goals::set_hold_new(c, &goal.id, None)?;
                goals::set_dates(
                    c,
                    &goal.id,
                    now + goal.spec.review_every_days * DAY,
                    goal.ends_on.unwrap_or(now + MORE_DAYS * DAY),
                )?;
                goals::set_plan_due(c, &goal.id, true)
            })?;
            log("The owner said carry on")?;
            renew_charter(cx.db, &goal, now)?;
            say("Carrying on.")
        }
        ("review", "change") => send(format!(
            "I want to change {goal_id} at its check-in. Ask me what to change."
        )),
        ("paused", "resume") => say(&resume(cx, &goal, now)?),
        ("paused", "keep") => say("It stays paused."),
        ("starts", STARTS_MORE) => {
            cx.db.with_conn(|c| more_starts(c, &goal.id, now))?;
            say(&format!(
                "Noted. HQ has {} more helper starts and carries on.",
                goal.spec.start_budget()
            ))
        }
        ("starts", "wait") => say("Nothing new starts until you say."),
        ("change", "yes") => say(&apply_pending(cx, &goal, now)?),
        ("widen", "yes") => say(&apply_pending(cx, &goal, now)?),
        ("change", "no") | ("widen", "no") => {
            cx.db.with_conn(|c| {
                goals::set_pending(c, &goal.id, None)?;
                goals::set_plan_due(c, &goal.id, true)
            })?;
            log("The owner kept the goal as it was")?;
            send(format!(
                "I said no to changing {goal_id}. Ask me why, and offer my reason as a steering line."
            ))
        }
        ("blocked", _) => unblock(cx, &goal, extra, picks, now)?,
        _ if !text.is_empty() => {
            cx.db
                .with_conn(|c| goals::set_plan_due(c, &goal.id, true))?;
            say("Noted.")
        }
        _ => bail!("that is not one of this card's choices"),
    })
}

/// Puts the stuck step back up for taking, with the owner's answer on it: the step the card
/// named, or every stuck step when it named none.
fn retry_blocked(cx: &Cx<'_>, goal: &Goal, task_id: &str, answer: &str) -> Result<()> {
    cx.db.with_conn(|c| {
        let ids: Vec<String> = if task_id.is_empty() {
            hq_db::goals::tasks(c, &goal.id)?
                .into_iter()
                .filter(|t| !t.dropped && t.status == hq_db::tasks::STATUS_BLOCKED)
                .map(|t| t.task_id)
                .collect()
        } else {
            vec![task_id.to_string()]
        };
        for id in ids {
            let Some(task) = hq_db::tasks::get_task(c, &id)? else {
                continue;
            };
            if task.status != hq_db::tasks::STATUS_BLOCKED {
                continue;
            }
            let patch = hq_db::tasks::TaskPatch {
                status: Some(hq_db::tasks::STATUS_TO_DO.to_string()),
                ..Default::default()
            };
            let ctx = hq_db::tasks::WriteCtx {
                actor: Some("owner"),
                owner: true,
                ..Default::default()
            };
            hq_db::tasks::update_task_as(c, &id, &patch, None, &ctx)?;
            goals::reset_send_backs(c, &id)?;
            hq_db::tasks::add_comment(c, &id, "owner", answer, None)?;
        }
        Ok(())
    })
}

/// Gives a goal a fresh allowance of helper starts.
fn more_starts(c: &rusqlite::Connection, goal_id: &str, now: i64) -> Result<()> {
    goals::set_starts_used(c, goal_id, 0)?;
    goals::log(
        c,
        goal_id,
        "more_starts",
        "The owner gave it more helper starts",
        now,
    )
}

/// Takes a step out of the goal and off the task list, so nothing that waited on it keeps
/// waiting.
fn leave_out(c: &rusqlite::Connection, task_id: &str) -> Result<()> {
    goals::drop_task(c, task_id)?;
    hq_db::tasks::archive_task(c, task_id, false, "owner")?;
    Ok(())
}

/// What an answered stuck card means. `extra` is the stuck task's id. Each decision is logged
/// with its question, in full, because helpers, the planner and the checker all read it.
fn unblock(cx: &Cx<'_>, goal: &Goal, task: &str, picks: &[Pick], now: i64) -> Result<Value> {
    let tapped = |p: &Pick, option: &str| !p.typed && p.option == option;
    let (starts, decisions): (Vec<&Pick>, Vec<&Pick>) =
        picks.iter().partition(|p| p.question == STARTS);
    if decisions.iter().any(|p| tapped(p, "stop")) {
        stop(cx, goal, State::Dropped, "the owner stopped it", now)?;
        cx.db.with_conn(|c| {
            goals::log(c, &goal.id, "unblocked", "The owner stopped the goal", now)
        })?;
        return Ok(say("Dropped."));
    }
    let more = starts.iter().any(|p| tapped(p, STARTS_MORE));
    let mut said = Vec::new();
    let mut retry = false;
    for p in &decisions {
        let what = if tapped(p, "skip") {
            cx.db.with_conn(|c| leave_out(c, task))?;
            "skip this step".to_string()
        } else if tapped(p, "skip_all") {
            cx.db.with_conn(|c| {
                for t in hq_db::goals::tasks(c, &goal.id)? {
                    if !t.dropped && t.status == hq_db::tasks::STATUS_BLOCKED {
                        leave_out(c, &t.task_id)?;
                    }
                }
                Ok(())
            })?;
            "leave the stuck steps out".to_string()
        } else {
            retry = true;
            if tapped(p, "retry") {
                "try the stuck steps again".to_string()
            } else {
                p.words.clone()
            }
        };
        said.push(if p.asked.is_empty() || p.asked == HOW_TO_GO_ON {
            format!("The owner said: {what}")
        } else {
            format!("The owner was asked \"{}\" and said: {what}", p.asked)
        });
    }
    cx.db.with_conn(|c| {
        if goal.hold_new.as_deref() == Some("no progress") {
            goals::set_hold_new(c, &goal.id, None)?;
        }
        // An answer is something new: the rounds that moved nothing are counted afresh, or the
        // next pass holds the goal again before the answer is tried.
        goals::set_progress(c, &goal.id, 0, goal.last_score, "")?;
        goals::set_plan_due(c, &goal.id, true)?;
        if more {
            more_starts(c, &goal.id, now)?;
        }
        for line in &said {
            goals::log(c, &goal.id, "unblocked", line, now)?;
        }
        Ok(())
    })?;
    if more {
        withdraw_cards(cx.db, &goal.id, Some("starts"), false, now)?;
    }
    if retry {
        retry_blocked(cx, goal, task, &said.join("\n"))?;
    }
    let budget = goal.spec.start_budget();
    Ok(say(&if more {
        format!("Noted. HQ has {budget} more helper starts and carries on.")
    } else if goal.starts_used >= budget {
        "Noted, but this goal has used all its helper starts, so nothing new starts yet. On the Goals page, tap Pause, then Start again.".into()
    } else {
        "Noted. HQ carries on that way.".into()
    }))
}
