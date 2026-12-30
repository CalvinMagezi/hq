//! The only writer that puts a task in a goal. Every task names the done line it moves, carries a
//! fixed key so the same thing is never filed twice, stays inside the goal's scope, and no count
//! gets more items than it asks for.

use anyhow::Result;
use hq_core::goal::{MAX_OPEN_TASKS, Step, slug};
use hq_db::goals::{self, Goal};
use hq_db::tasks as t;
use rusqlite::Connection;

use crate::task_placement::{Placement, create_task_in, find_or_create_initiative};

pub const PLANNER: &str = "hq-planner";
const SPACE: &str = "personal";
const FOLDER: &str = "Goals";
pub const TAG_GOAL: &str = "goal";

/// What one filing did.
#[derive(Debug, Default)]
pub struct Filed {
    pub created: Vec<String>,
    /// Steps not filed, with why.
    pub refused: Vec<(String, String)>,
    /// Steps the planner asked for that were already filed.
    pub repeats: usize,
    /// Steps that reach outside the goal's scope: the owner is asked to widen it.
    pub outside: Vec<Step>,
}

/// The goal's task list, made on first use.
pub fn initiative(c: &Connection, goal: &Goal) -> Result<String> {
    if let Some(id) = &goal.initiative_id {
        return Ok(id.clone());
    }
    let name = format!("Goal {}: {}", goal.number, goal.spec.title);
    Ok(find_or_create_initiative(c, SPACE, Some(FOLDER), &name)?.id)
}

fn description(goal: &Goal, step: &Step) -> String {
    let line = goal
        .spec
        .done
        .get(step.line.saturating_sub(1))
        .map(|l| l.text.as_str())
        .unwrap_or_default();
    let mut out = format!(
        "Part of {} \"{}\".\nWhy it matters: {}\nMoves done line {}: {line}\n",
        goal.id, goal.spec.title, goal.spec.why, step.line
    );
    if !step.acceptance.is_empty() {
        out.push_str("\nAcceptance:\n");
        for a in &step.acceptance {
            out.push_str(&format!("- {a}\n"));
        }
    }
    let scope = &goal.spec.in_scope;
    let inside: Vec<&str> = scope
        .repos
        .iter()
        .chain(&scope.folders)
        .chain(&scope.other)
        .map(String::as_str)
        .collect();
    if !inside.is_empty() {
        out.push_str(&format!("\nMay touch: {}", inside.join(", ")));
    }
    if !goal.spec.out_of_scope.is_empty() {
        out.push_str(&format!(
            "\nMust not touch: {}",
            goal.spec.out_of_scope.join(", ")
        ));
    }
    for s in &goal.spec.steering {
        out.push_str(&format!("\nThe owner added: {s}"));
    }
    out.push_str(
        "\nPost what you found, with its evidence, using goal_post (task = this task), then release the task ready_for_review. Never mark it complete yourself.",
    );
    out
}

/// Files `steps` in the goal. Runs inside the caller's write transaction.
pub fn file_steps(
    c: &Connection,
    goal: &Goal,
    steps: &[Step],
    why: &str,
    now: i64,
) -> Result<Filed> {
    goals::as_planner(|| file_inner(c, goal, steps, why, now))
}

fn file_inner(c: &Connection, goal: &Goal, steps: &[Step], why: &str, now: i64) -> Result<Filed> {
    let initiative_id = initiative(c, goal)?;
    let mut filed = Filed::default();
    // Task ids by step position, for waits.
    let mut ids: Vec<Option<String>> = Vec::with_capacity(steps.len());
    for step in steps {
        ids.push(None);
        let mine = goals::tasks(c, &goal.id)?;
        if !goal
            .spec
            .in_scope
            .allows(step.folder.as_deref(), step.repo.as_deref())
        {
            filed.outside.push(step.clone());
            continue;
        }
        if mine.iter().filter(|t| t.is_open()).count() >= MAX_OPEN_TASKS {
            filed.refused.push((
                step.title.clone(),
                format!("{MAX_OPEN_TASKS} steps are already open"),
            ));
            continue;
        }
        let item = step.key.is_some();
        if item {
            let target = goal
                .spec
                .done
                .get(step.line.saturating_sub(1))
                .map_or(0, |l| l.target);
            let taken = mine
                .iter()
                .filter(|t| t.item && !t.dropped && t.line == step.line as i64)
                .count() as i64;
            if taken >= target {
                filed.refused.push((
                    step.title.clone(),
                    format!("done line {} already has {target}", step.line),
                ));
                continue;
            }
        }
        let kind = if item { "item" } else { "step" };
        let key = format!(
            "goal-{}:{kind}:{}",
            goal.number,
            step.key.clone().unwrap_or_else(|| slug(&step.title))
        );
        let mut tags = vec![TAG_GOAL.to_string(), format!("needs:{}", step.skill)];
        if step.skill == "code" {
            tags.push(t::CODE_TAG.to_string());
        }
        let text = description(goal, step);
        let name = format!("Goal {}: {}", goal.number, goal.spec.title);
        let (task, created) = create_task_in(
            c,
            &hq_tool_api::util::generate_id("tk"),
            Some(&initiative_id),
            &Placement {
                space_id: SPACE,
                folder_name: Some(FOLDER),
                initiative_name: &name,
            },
            &t::NewTask {
                title: &step.title,
                description: &text,
                tags: &tags,
                created_by: PLANNER,
                external_id: Some(&key),
                ..t::NewTask::default()
            },
        )?;
        ids.pop();
        ids.push(Some(task.id.clone()));
        if !created {
            filed.repeats += 1;
            continue;
        }
        goals::add_task(
            c,
            &goal.id,
            &task.id,
            step.line as i64,
            &step.skill,
            item,
            why,
            now,
        )?;
        for k in &step.waits_on {
            if let Some(Some(blocker)) = ids.get(k.saturating_sub(1)) {
                t::add_dependency(c, &task.id, blocker, PLANNER)?;
            }
        }
        filed.created.push(task.display_id.clone());
    }
    Ok(filed)
}
