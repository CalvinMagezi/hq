//! What the owner is told in chat about their goals. Every message says whether the goal is met,
//! what just finished, what is next and whether anything waits on the owner. Built from the goal's
//! own record, so it costs no model call. The server posts each [`Update`] and then marks it
//! [`said`].

use anyhow::Result;
use hq_core::goal::State;
use hq_db::Database;
use hq_db::goals::{self, Goal, GoalTask, Recorded};
use rusqlite::Connection;

use super::parse_key;

/// How long an active goal may say nothing before HQ says where it stands.
const QUIET_SECS: i64 = 6 * 3600;
/// The same trouble is not repeated within this long.
const REPEAT_SECS: i64 = 6 * 3600;
/// A goal HQ never reported on is caught up over this much history, not all of it.
const FIRST_LOOK_SECS: i64 = 24 * 3600;
/// How much of a title or a reason one line carries.
const TITLE_CHARS: usize = 80;
const WHY_CHARS: usize = 200;
/// How many of the things holding a goal up one message names.
const SAID_BLOCKERS: usize = 2;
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
    /// It needs the owner or says the goal ended, so it is not left in the goal's job.
    pub for_owner: bool,
}

/// The events the owner is told of in the main chat, and not only in the goal's job.
const FOR_OWNER: [&str; 8] = [
    "stuck",
    "out_of_starts",
    "widen",
    "first_three",
    "review",
    "met",
    "paused",
    "dropped",
];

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

    // A goal followed in the main chat reports into a job of its own, made with its first message.
    let in_topic = match goal.thread_id.as_deref() {
        Some(thread) => hq_db::topics::chat::topic_of(c, thread)?.is_some(),
        None => false,
    };
    let has_job = match goal.thread_id.as_deref() {
        Some(thread) => hq_db::streams::of(c, thread)?.is_some(),
        None => false,
    };

    let mut started = false;
    let mut for_owner = false;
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
            for_owner |= FOR_OWNER.contains(&e.event.kind.as_str());
        }
    }

    let title = clip(&goal.spec.title, TITLE_CHARS);
    let quiet = goal.state == State::Active && last.is_none_or(|(_, at)| now - at >= QUIET_SECS);
    let text = if started {
        let closing = match in_topic {
            true => "I'll write here as steps are taken up, pass or get stuck.",
            false => {
                "Its updates go in the goal's own job. I'll write in this chat when it needs you \
                 or ends."
            }
        };
        Some(opening(c, goal, &tasks, &lines, &title, now)? + "\n" + closing)
    } else if !lines.is_empty() || quiet {
        let now_at = standing(c, goal, &tasks, now)?;
        let mut text = format!("Goal \"{title}\" ({}): {}.", goal.id, now_at.head);
        if lines.is_empty() {
            text.push_str("\nNothing new to report.");
        } else {
            text.push_str("\nJust now:");
            for l in newest(&lines) {
                text.push_str(&format!("\n- {l}"));
            }
        }
        text.push_str(&now_at.rest());
        Some(text)
    } else {
        None
    };

    let moving = !started && !in_topic && !has_job;
    let text = text.map(|text| match moving {
        true => format!(
            "{text}\nFrom here this goal's updates go in its own job. I'll write in this chat when \
             it needs you or ends."
        ),
        false => text,
    });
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
        for_owner,
    }))
}

/// The first word that a goal is running: its steps, anything since, and where it stands.
fn opening(
    c: &Connection,
    goal: &Goal,
    tasks: &[GoalTask],
    lines: &[String],
    title: &str,
    now: i64,
) -> Result<String> {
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
    let now_at = standing(c, goal, tasks, now)?;
    text.push_str(&format!("\nWhere it stands: {}.", now_at.head));
    text.push_str(&now_at.rest());
    Ok(text)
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
    let text = plain(&e.event.text);
    let text = text.as_str();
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
        "handed_in" => format!("{name} was handed in. I'm checking it."),
        "passed" => format!("{name} passed its check."),
        "long_helper" => format!(
            "The helper on {name} has been at it for hours without handing it in. It is still \
             running."
        ),
        "out_of_starts" => {
            "All the helper starts are used, so nothing new starts. There is a card to answer."
                .into()
        }
        "another_way" => format!("{name} got stuck: {}. I'm trying another way.", why()),
        "stuck" => format!(
            "I need you: {}. There is a card to answer.",
            clip(&titled(text, tasks), WHY_CHARS)
        ),
        "not_started" => format!("I couldn't start a helper on {name}: {}.", why()),
        "brought" => format!("I moved work to another computer: {text}."),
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
        "met" => "Every part passed its check and work has stopped.".into(),
        "paused" => format!("Paused: {}.", why()),
        "dropped" => "Dropped.".into(),
        "resumed" => "Running again.".into(),
        "changed" => "Your change is in.".into(),
        _ => return None,
    })
}

/// Where a goal stands: whether it is met, what comes next and what waits on the owner.
struct Standing {
    head: String,
    /// The part of the goal still open, and the steps moving it. Empty once work has stopped.
    ahead: Vec<String>,
    /// What holds steps up. It can carry words a helper wrote, so it goes in the owner's
    /// messages and never into what a model is told.
    held: Vec<String>,
    from_you: String,
}

impl Standing {
    /// The lines every message ends with.
    fn rest(&self) -> String {
        let mut out = String::new();
        for line in self.ahead.iter().chain(&self.held) {
            out.push_str(&format!("\n{line}"));
        }
        out.push_str(&format!("\nFrom you: {}", self.from_you));
        out
    }
}

fn standing(c: &Connection, goal: &Goal, tasks: &[GoalTask], now: i64) -> Result<Standing> {
    let states = goals::lines(c, &goal.id)?;
    let total = goal.spec.done.len();
    let met = states.iter().filter(|l| l.passed).count();
    let head = match goal.state {
        State::Met => format!("met, all {total} parts done"),
        State::Paused => format!("paused, {met} of {total} parts done"),
        State::Dropped => format!("dropped, {met} of {total} parts done"),
        _ => format!("not met yet, {met} of {total} parts done"),
    };
    let helpers = goals::helpers(c, &goal.id)?;
    let mut ahead = Vec::new();
    let mut held = Vec::new();
    let waiting = hq_db::owner_asks::waiting(c, now)?;
    let asked = waiting.iter().any(|w| {
        parse_key(&w.ask.dedup_key).is_some_and(|(k, g, _, _)| k == "blocked" && g == goal.id)
    });
    if goal.state.is_running() {
        let open = goal
            .spec
            .done
            .iter()
            .enumerate()
            .find(|(i, _)| !states.iter().any(|s| s.line == *i as i64 + 1 && s.passed));
        if let Some((i, line)) = open {
            ahead.push(format!(
                "Still open: part {}, {}.",
                i + 1,
                clip(&line.text, TITLE_CHARS)
            ));
        }
        ahead.push(format!("Next: {}.", next(c, goal, tasks)?));
        held = super::blockers::read(c, goal, asked, now)?
            .into_iter()
            .take(SAID_BLOCKERS)
            .map(|b| {
                format!(
                    "Held up: {}: {}. {}",
                    b.step,
                    b.why.trim_end_matches('.'),
                    b.next
                )
            })
            .collect();
        if let Some(why) = &goal.hold_new {
            ahead.push(format!("On hold ({why}): no new step starts."));
        }
    }
    // A goal's own cards, and the cards of the helpers working for it.
    let cards: Vec<String> = waiting
        .into_iter()
        .filter(|w| {
            let key = &w.ask.dedup_key;
            // A card from before the last start or edit answers nothing any more.
            parse_key(key).is_some_and(|(_, g, v, _)| g == goal.id && v == goal.version)
                || helpers.iter().any(|h| key.contains(&h.session_id))
        })
        .map(|w| clip(&w.ask.title, TITLE_CHARS))
        .collect();
    let from_you = match cards.first() {
        Some(first) if cards.len() == 1 => format!("answer the card \"{first}\"."),
        Some(first) => format!("answer the card \"{first}\" and {} more.", cards.len() - 1),
        None if goal.state == State::Paused => {
            "it is paused, so tell me to resume or drop it.".into()
        }
        None if goal.state.is_running() && goal.hold_new.is_some() => {
            "the goal is on hold, so tell me to pause and resume it to start it again.".into()
        }
        None => "nothing right now.".into(),
    };
    Ok(Standing {
        head,
        ahead,
        held,
        from_you,
    })
}

/// What moves the goal from here, as a sentence with no full stop.
fn next(c: &Connection, goal: &Goal, tasks: &[GoalTask]) -> Result<String> {
    let helpers = goals::helpers(c, &goal.id)?;
    let held = |t: &GoalTask| {
        t.status == hq_db::tasks::STATUS_IN_PROGRESS
            || helpers.iter().any(|h| h.task_id == t.task_id)
    };
    let named = |found: Vec<&GoalTask>| {
        let names: Vec<String> = found
            .iter()
            .take(3)
            .map(|t| format!("\"{}\"", clip(&t.title, TITLE_CHARS)))
            .collect();
        (!names.is_empty()).then(|| names.join(" and "))
    };
    let live = || {
        tasks
            .iter()
            .filter(|t| !t.dropped && t.verified_at.is_none())
    };
    let mut parts = Vec::new();
    if let Some(names) = named(live().filter(|t| held(t)).collect()) {
        parts.push(format!("working on {names}"));
    }
    if let Some(names) = named(
        live()
            .filter(|t| t.status == hq_db::tasks::STATUS_READY_FOR_REVIEW && !held(t))
            .collect(),
    ) {
        parts.push(format!("checking {names}"));
    }
    if let Some(names) = named(
        live()
            .filter(|t| t.status == hq_db::tasks::STATUS_BLOCKED && !held(t))
            .collect(),
    ) {
        parts.push(format!("{names} is stuck"));
    }
    let waiting = live().find(|t| t.status == hq_db::tasks::STATUS_TO_DO && !held(t));
    if let Some(t) = waiting {
        let name = clip(&t.title, TITLE_CHARS);
        parts.push(if parts.is_empty() {
            format!("\"{name}\" is waiting for a helper")
        } else {
            format!("after that \"{name}\"")
        });
    }
    Ok(if parts.is_empty() {
        "planning the next step".into()
    } else {
        parts.join(", ")
    })
}

/// The goal step a task is, while its goal is running.
pub fn running_step(db: &Database, task_id: &str) -> Result<Option<(Goal, GoalTask)>> {
    db.with_conn(|c| {
        let Some(task) = goals::task(c, task_id)?.filter(|t| !t.dropped) else {
            return Ok(None);
        };
        let goal = goals::require(c, &task.goal_id)?;
        Ok(goal.state.is_running().then_some((goal, task)))
    })
}

/// What a chat turn about a helper is told when that helper works a goal step, so its reply
/// speaks of the goal and not of the session.
pub fn step_brief(db: &Database, task_id: &str, now: i64) -> Result<Option<String>> {
    let Some((goal, task)) = running_step(db, task_id)? else {
        return Ok(None);
    };
    db.with_conn(|c| {
        let tasks = goals::tasks(c, &goal.id)?;
        let mut now_at = standing(c, &goal, &tasks, now)?;
        now_at.held.clear();
        Ok(Some(format!(
            "This session works the step \"{step}\" of the owner's goal \"{title}\" ({id}). The \
             owner follows the goal, not the session. Write your reply in plain words and in this \
             order, in place of any other form asked above: what just finished, where the goal \
             stands, what is next, and whether you need them. Leave out session ids, commit \
             hashes, branch names and post numbers unless the owner must act on one. HQ's facts:\n\
             Where it stands: {head}.{rest}",
            step = clip(&task.title, TITLE_CHARS),
            title = clip(&goal.spec.title, TITLE_CHARS),
            id = goal.id,
            head = now_at.head,
            rest = now_at.rest(),
        )))
    })
}

/// A computer that is away, said as that: the connection error behind it helps nobody who
/// reads a phone.
pub(super) fn plain(text: &str) -> String {
    if let Some((before, rest)) = text.split_once("host '")
        && let Some((host, _)) = rest.split_once("' unreachable")
    {
        return format!("{before}{host} can't be reached");
    }
    text.to_string()
}

/// Task ids inside a sentence, replaced by their titles.
pub(super) fn titled(text: &str, tasks: &[GoalTask]) -> String {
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
pub(super) fn clip(text: &str, max: usize) -> String {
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
    // Back to the last whole word, unless one long word would leave next to nothing.
    let cut = match cut.rsplit_once(' ') {
        Some((whole, _)) if whole.len() * 2 > cut.len() => whole,
        _ => cut.as_str(),
    };
    format!("{}...", cut.trim_end_matches([' ', ',', ':', '(']))
}

#[cfg(test)]
mod tests;
