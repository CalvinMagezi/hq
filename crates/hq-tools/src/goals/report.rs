//! What the owner is told in chat about their goals: that one started, what moved since the last
//! line, and, when nothing has for a while, where it stands. Built from the goal's own record, so
//! it costs no model call. The server posts each [`Update`] and then marks it [`said`].

use anyhow::Result;
use hq_core::goal::State;
use hq_db::Database;
use hq_db::goals::{self, Goal, GoalTask, Recorded};
use rusqlite::Connection;

/// How long an active goal may say nothing before HQ says where it stands.
const QUIET_SECS: i64 = 6 * 3600;
/// The same trouble is not repeated within this long.
const REPEAT_SECS: i64 = 6 * 3600;
/// A goal HQ never reported on is caught up over this much history, not all of it.
const FIRST_LOOK_SECS: i64 = 24 * 3600;
/// How much of a title or a reason one line carries.
const TITLE_CHARS: usize = 80;
const WHY_CHARS: usize = 200;
/// More than this in one message is cut to the newest.
const MAX_LINES: usize = 8;

/// One chat message about one goal, not yet posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub goal_id: String,
    /// The chat that hears it: the goal's topic chat, else the main one.
    pub thread_id: String,
    pub text: String,
    /// The last event this message covers.
    pub upto: i64,
}

/// What is waiting to be said, at most one message per goal. A goal whose new events are not worth
/// a line is marked as said here.
pub fn pending(db: &Database, now: i64) -> Result<Vec<Update>> {
    db.with_conn(|c| {
        let mut out = Vec::new();
        for goal in goals::list(c, false)? {
            if let Some(update) = one(c, &goal, now)? {
                out.push(update);
            }
        }
        Ok(out)
    })
}

/// Marks a posted update, so it is not said again.
pub fn said(db: &Database, update: &Update, now: i64) -> Result<()> {
    db.with_conn(|c| goals::set_reported(c, &update.goal_id, update.upto, now))
}

fn one(c: &Connection, goal: &Goal, now: i64) -> Result<Option<Update>> {
    // A draft has nothing to report: its cards already ask what they need.
    if goal.started_at.is_none() {
        return Ok(None);
    }
    let last = goals::reported(c, &goal.id)?;
    let (after, since) = match last {
        Some((id, _)) => (id, 0),
        None => (0, now - FIRST_LOOK_SECS),
    };
    let events = goals::events_after(c, &goal.id, after, since)?;
    let tasks = goals::tasks(c, &goal.id)?;
    let upto = events.last().map_or(after, |e| e.id);

    let mut started = false;
    let mut lines: Vec<String> = Vec::new();
    for e in &events {
        if e.event.kind == "started" {
            started = true;
            continue;
        }
        if repeated(c, goal, e, after, now)? {
            continue;
        }
        if let Some(line) = line(e, &tasks)
            && !lines.contains(&line)
        {
            lines.push(line);
        }
    }

    let title = clip(&goal.spec.title, TITLE_CHARS);
    let text = if started {
        Some(opening(goal, &tasks, &lines, &title))
    } else if !lines.is_empty() {
        let mut text = format!("Goal \"{title}\" ({}):", goal.id);
        for l in newest(&lines) {
            text.push_str(&format!("\n- {l}"));
        }
        if goal.state.is_running() {
            text.push_str(&format!("\n{}", standing(c, goal, &tasks)?));
        }
        Some(text)
    } else if goal.state == State::Active && last.is_none_or(|(_, at)| now - at >= QUIET_SECS) {
        Some(format!(
            "Goal \"{title}\" ({}): nothing new to report. {}",
            goal.id,
            standing(c, goal, &tasks)?
        ))
    } else {
        None
    };

    let Some(text) = text else {
        // Nothing to say about these: move past them without restarting the quiet clock.
        if upto > after {
            goals::set_reported(c, &goal.id, upto, last.map_or(now, |(_, at)| at))?;
        }
        return Ok(None);
    };
    let thread_id = hq_db::topics::chat::report_thread(c, goal.thread_id.as_deref())?;
    Ok(Some(Update {
        goal_id: goal.id.clone(),
        thread_id,
        text,
        upto,
    }))
}

/// The first word that a goal is running: what it filed, and anything that has happened since.
fn opening(goal: &Goal, tasks: &[GoalTask], lines: &[String], title: &str) -> String {
    let mut text = format!("I've started the goal \"{title}\" ({}).", goal.id);
    let steps: Vec<&GoalTask> = tasks.iter().filter(|t| !t.dropped).collect();
    if !steps.is_empty() {
        text.push_str(" The steps:");
        for (i, t) in steps.iter().take(MAX_LINES).enumerate() {
            text.push_str(&format!("\n{}. {}", i + 1, clip(&t.title, TITLE_CHARS)));
        }
        if steps.len() > MAX_LINES {
            text.push_str(&format!("\nand {} more", steps.len() - MAX_LINES));
        }
    }
    if !lines.is_empty() {
        text.push_str("\nSince then:");
        for l in newest(lines) {
            text.push_str(&format!("\n- {l}"));
        }
    }
    text.push_str("\nI'll write here when a step is taken up, passes or gets stuck.");
    text
}

fn newest(lines: &[String]) -> &[String] {
    &lines[lines.len().saturating_sub(MAX_LINES)..]
}

/// Trouble that is logged on every try is said once, then left for a while.
fn repeated(c: &Connection, goal: &Goal, e: &Recorded, said_upto: i64, now: i64) -> Result<bool> {
    if !matches!(
        e.event.kind.as_str(),
        "not_started" | "unchecked" | "plan_failed"
    ) {
        return Ok(false);
    }
    goals::logged_before(c, &goal.id, &e.event, said_upto, now - REPEAT_SECS)
}

/// The line for one event, or `None` for one the owner need not hear about.
fn line(e: &Recorded, tasks: &[GoalTask]) -> Option<String> {
    let text = e.event.text.as_str();
    // Most events open with the task's id, which means nothing to a reader: its title does.
    let step = tasks.iter().find(|t| {
        text.strip_prefix(t.display_id.as_str())
            .is_some_and(|rest| rest.starts_with([':', ' ']))
    });
    let name = step.map_or_else(
        || "A step".to_string(),
        |t| format!("\"{}\"", clip(&t.title, TITLE_CHARS)),
    );
    let why = || {
        let rest = step
            .and_then(|t| text.strip_prefix(t.display_id.as_str()))
            .map_or(text, |r| r.trim_start_matches([':', ' ']));
        clip(&titled(rest, tasks), WHY_CHARS)
    };
    Some(match e.event.kind.as_str() {
        "working" => {
            let how = why();
            let how = how.strip_prefix("a helper started").unwrap_or_default();
            format!("A helper{how} started on {name}.")
        }
        "passed" => format!("{name} passed its check."),
        "another_way" => format!("{name} got stuck: {}. I'm trying another way.", why()),
        "stuck" => format!(
            "I need you: {}. There is a card to answer.",
            clip(&titled(text, tasks), WHY_CHARS)
        ),
        "not_started" => format!("I couldn't start a helper on {name}: {}.", why()),
        "sent_back" => format!("{name} was sent back: {}.", why()),
        "unchecked" => format!("{name} is waiting to be checked: {}.", why()),
        "not_counted" => format!("{name} was closed but is not counted: {}.", why()),
        "dropped_step" => format!("I dropped {name}: {}.", why()),
        "plan_failed" => format!("I couldn't plan the next step: {}.", why()),
        "planned" => why() + ".",
        "widen" => "A step needs more than the goal's scope. There is a card to answer.".into(),
        "first_three" => "The first three results are ready. There is a card to answer.".into(),
        "review" => "A check-in is due. Nothing new starts until you answer its card.".into(),
        "line_false" => format!("{}.", why()),
        "met" => "Goal met: every done line passed and work has stopped.".into(),
        "paused" => format!("Paused: {}.", why()),
        "dropped" => "Dropped.".into(),
        "resumed" => "Running again.".into(),
        "changed" => "Your change is in.".into(),
        _ => return None,
    })
}

/// How far the goal is, and what is moving it now.
fn standing(c: &Connection, goal: &Goal, tasks: &[GoalTask]) -> Result<String> {
    let met = goals::lines(c, &goal.id)?
        .iter()
        .filter(|l| l.passed)
        .count();
    let mut out = format!("{met} of {} done lines met.", goal.spec.done.len());
    if goal.state == State::WaitingOnOwner {
        out.push_str(" Waiting for your answer.");
        return Ok(out);
    }
    let helpers = goals::helpers(c, &goal.id)?;
    let busy: Vec<String> = tasks
        .iter()
        .filter(|t| !t.dropped && helpers.iter().any(|h| h.task_id == t.task_id))
        .map(|t| format!("\"{}\"", clip(&t.title, TITLE_CHARS)))
        .collect();
    if busy.is_empty() {
        out.push_str(" No helper is running right now.");
    } else {
        out.push_str(&format!(" Working now on {}.", busy.join(" and ")));
    }
    Ok(out)
}

/// Task ids inside a sentence, replaced by their titles.
fn titled(text: &str, tasks: &[GoalTask]) -> String {
    let mut out = text.to_string();
    for t in tasks {
        let title = format!("\"{}\"", clip(&t.title, TITLE_CHARS));
        out = out
            .replace(&format!("{} {}", t.display_id, t.title), &title)
            .replace(&t.display_id, &title);
    }
    out
}

/// One clean line, at most `max` characters, with no closing full stop. Reasons can carry text a
/// helper wrote, so control and hidden characters are dropped.
fn clip(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !hq_db::tasks::has_hidden_chars(c.encode_utf8(&mut [0; 4])))
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = flat.trim_end_matches('.');
    if flat.chars().count() <= max {
        return flat.to_string();
    }
    let cut: String = flat.chars().take(max.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

#[cfg(test)]
mod tests;
