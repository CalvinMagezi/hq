//! What HQ brings up about goals once a week, with no model call: one finished task picked at
//! random so the owner can look at its proof, and at most one idea for a new goal.

use std::cmp::Reverse;

use anyhow::Result;
use hq_core::goal::{MAX_ACTIVE, Spec, State, spot_check_note};
use hq_db::Database;
use hq_db::goals;
use hq_db::tasks as t;
use rusqlite::Connection;

const WEEK: i64 = 7 * 24 * 3600;
/// How long an unanswered idea holds back the next one HQ would make up itself.
const IDEA_STANDS: i64 = 28 * 24 * 3600;
/// A list is worth an idea when this many of its tasks have not moved for [`QUIET_DAYS`].
const QUIET_TASKS: i64 = 3;
const QUIET_DAYS: u32 = 14;

pub fn run(db: &Database, now: i64) -> Result<()> {
    if due(db, "spot_check", now)? {
        db.with_conn(|c| spot_check(c, now))?;
    }
    if due(db, "proposed", now)? {
        db.with_conn(|c| idea(c, now))?;
    }
    Ok(())
}

fn due(db: &Database, kind: &str, now: i64) -> Result<bool> {
    let last = db.with_conn(|c| goals::last_event_at(c, kind))?;
    Ok(last.is_none_or(|at| now - at >= WEEK))
}

/// One finished task of a running goal, with the proof it passed on.
fn spot_check(c: &Connection, now: i64) -> Result<()> {
    let mut finished = Vec::new();
    for goal in goals::running(c)? {
        let tasks = goals::tasks(c, &goal.id)?;
        finished.extend(
            tasks
                .into_iter()
                .filter(|x| x.verified_at.is_some() && !x.dropped)
                .map(|x| (goal.id.clone(), x)),
        );
    }
    if finished.is_empty() {
        return Ok(());
    }
    let pick = (uuid::Uuid::new_v4().as_u128() % finished.len() as u128) as usize;
    let (goal_id, task) = &finished[pick];
    let note = spot_check_note(&task.display_id, &task.title, &task.evidence);
    goals::log(c, goal_id, "spot_check", &note, now)
}

/// A draft another agent filed goes first. With none waiting, HQ looks for a list that has
/// gone quiet and files a draft for it.
fn idea(c: &Connection, now: i64) -> Result<()> {
    if goals::running(c)?.len() >= MAX_ACTIVE {
        return Ok(());
    }
    let mut unanswered = false;
    let open = goals::list(c, true)?;
    for goal in open.iter().rev().filter(|g| g.state == State::Draft) {
        let events = goals::events(c, &goal.id, 50)?;
        match events.iter().find(|e| e.kind == "proposed") {
            None => return offer(c, &goal.id, &goal.spec.title, now),
            Some(e) => unanswered |= now - e.at < IDEA_STANDS,
        }
    }
    if unanswered {
        return Ok(());
    }
    let mut quiet = t::backlog_by_initiative(c, t::STATUS_TO_DO, QUIET_DAYS, &[])?;
    // Lists whose quiet tasks somebody marked as mattering come first.
    quiet.sort_by_key(|q| Reverse((q.kept, q.would_park + q.kept)));
    for list in quiet {
        let count = list.would_park + list.kept;
        let source = format!("From list {}", list.initiative_id);
        if count < QUIET_TASKS
            || goals::has_initiative(c, &list.initiative_id)?
            || goals::noted(c, "source", &source)?
        {
            continue;
        }
        let spec = Spec::draft(
            &format!("Finish the open work in {}", list.name),
            &format!("{count} tasks there have not moved in {QUIET_DAYS} days."),
            "",
        );
        let goal = goals::insert(c, &spec, State::Draft, None, now)?;
        goals::log(c, &goal.id, "source", &source, now)?;
        return offer(c, &goal.id, &spec.title, now);
    }
    Ok(())
}

fn offer(c: &Connection, goal_id: &str, title: &str, now: i64) -> Result<()> {
    let note = format!("Goal idea: {title}\nSay \"set up {goal_id}\" in chat, or drop it on Goals");
    goals::log(c, goal_id, "proposed", &note, now)
}

#[cfg(test)]
mod tests;
