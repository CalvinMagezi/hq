//! "What becomes possible if we measure this wall?" Read only, over what was declared: the facts
//! jobs need and the prerequisites between tasks. A shared note is offered as a lead to confirm,
//! never counted, since two tasks reading one note does not make one depend on the other.

use super::*;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

/// A task named in an answer.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Named {
    pub task: String,
    pub title: String,
}

fn named(task: &Task) -> Named {
    Named {
        task: task.display_id.clone(),
        title: task.title.clone(),
    }
}

/// A task the fact stands directly in front of.
#[derive(Debug, Clone, Serialize)]
pub struct Direct {
    #[serde(flatten)]
    pub task: Named,
    /// Other facts it still needs.
    pub also_needs: Vec<String>,
    /// It also waits on an unfinished prerequisite task.
    pub also_waits_on_work: bool,
}

/// A task further along, with the way there from the fact.
#[derive(Debug, Clone, Serialize)]
pub struct Later {
    #[serde(flatten)]
    pub task: Named,
    /// The tasks in order, from the one that needs the fact to this one.
    pub path: Vec<String>,
}

/// What one missing fact stands in front of.
#[derive(Debug, Clone, Serialize)]
pub struct Unblocks {
    pub fact: String,
    /// `never_recorded`, `withdrawn` or `known`.
    pub evidence: &'static str,
    pub evidence_source: Option<String>,
    /// Distinct tasks behind it, directly or further along.
    pub blocked_outcomes: usize,
    /// Planned minutes of the direct tasks that have an estimate.
    pub effort_minutes: i64,
    /// Direct tasks with no estimate, so the effort is at least `effort_minutes`.
    pub unestimated: usize,
    pub direct: Vec<Direct>,
    pub later: Vec<Later>,
    /// Inferred: they link a note one of the direct tasks links. Confirm before relying on it.
    pub possibly_related: Vec<Named>,
}

/// The visible, unfinished tasks and who depends on whom.
struct Graph {
    tasks: BTreeMap<String, Task>,
    dependents: BTreeMap<String, Vec<String>>,
}

fn graph(conn: &Connection, visible: Option<&HashSet<String>>) -> Result<Graph> {
    let mut stmt = conn.prepare(
        "SELECT id FROM tasks WHERE archived_at IS NULL AND status <> 'complete' \
           AND (id IN (SELECT task_id FROM task_jobs) \
                OR id IN (SELECT task_id FROM task_dependencies) \
                OR id IN (SELECT task_id FROM task_links WHERE kind = 'vault_note'))",
    )?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut tasks = BTreeMap::new();
    for id in ids {
        if visible.is_some_and(|v| !v.contains(&id)) {
            continue;
        }
        if let Some(task) = get_task(conn, &id)? {
            tasks.insert(id, task);
        }
    }
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for task in tasks.values() {
        for on in &task.depends_on {
            dependents
                .entry(on.clone())
                .or_default()
                .push(task.id.clone());
        }
    }
    Ok(Graph { tasks, dependents })
}

fn answer(conn: &Connection, g: &Graph, jobs: &[(Task, TaskJob)], fact: &str) -> Result<Unblocks> {
    let known = get_fact(conn, fact)?;
    let evidence = match &known {
        Some(f) if f.revision.is_some() => "known",
        Some(_) => "withdrawn",
        None => "never_recorded",
    };
    let mut direct = Vec::new();
    let mut starts = Vec::new();
    let (mut effort, mut unestimated) = (0i64, 0usize);
    if evidence != "known" {
        for (task, job) in jobs {
            if !job.spec.needs.iter().any(|n| n == fact) {
                continue;
            }
            let mut also_needs = Vec::new();
            for other in job.spec.needs.iter().filter(|n| *n != fact) {
                if get_fact(conn, other)?.and_then(|f| f.revision).is_none() {
                    also_needs.push(other.clone());
                }
            }
            match task.estimate_minutes {
                Some(m) => effort = effort.saturating_add(m),
                None => unestimated += 1,
            }
            direct.push(Direct {
                task: named(task),
                also_needs,
                also_waits_on_work: !task.blocked_by.is_empty(),
            });
            starts.push(task.id.clone());
        }
    }

    let mut seen: BTreeSet<String> = starts.iter().cloned().collect();
    let mut queue: VecDeque<(String, Vec<String>)> = starts
        .iter()
        .filter_map(|id| Some((id.clone(), vec![g.tasks.get(id)?.display_id.clone()])))
        .collect();
    let mut later = Vec::new();
    while let Some((id, path)) = queue.pop_front() {
        for next in g.dependents.get(&id).into_iter().flatten() {
            if !seen.insert(next.clone()) {
                continue;
            }
            let Some(task) = g.tasks.get(next) else {
                continue;
            };
            let mut path = path.clone();
            path.push(task.display_id.clone());
            queue.push_back((next.clone(), path.clone()));
            later.push(Later {
                task: named(task),
                path,
            });
        }
    }

    let mut related = BTreeMap::new();
    for id in &starts {
        for link in list_task_links(conn, id)? {
            if link.kind != LINK_VAULT_NOTE || link.direction == DIRECTION_PRODUCED {
                continue;
            }
            for other in tasks_linked_to(conn, LINK_VAULT_NOTE, &link.reference)? {
                if !seen.contains(&other.id)
                    && let Some(task) = g.tasks.get(&other.id)
                {
                    related.insert(task.display_id.clone(), named(task));
                }
            }
        }
    }

    Ok(Unblocks {
        fact: fact.to_string(),
        evidence,
        evidence_source: known.map(|f| f.source),
        blocked_outcomes: direct.len() + later.len(),
        effort_minutes: effort,
        unestimated,
        direct,
        later,
        possibly_related: related.into_values().collect(),
    })
}

/// What `fact` stands in front of, or with no fact every missing one, the most worth getting
/// first: most distinct tasks behind it, then least effort. `visible` limits the answer to the
/// tasks a caller may see; hidden ones are neither named nor counted.
pub fn unblocks(
    conn: &Connection,
    fact: Option<&str>,
    visible: Option<&HashSet<String>>,
) -> Result<Vec<Unblocks>> {
    let g = graph(conn, visible)?;
    let jobs: Vec<(Task, TaskJob)> = open_jobs(conn)?
        .into_iter()
        .filter(|(task, _, _)| visible.is_none_or(|v| v.contains(&task.id)))
        .map(|(task, job, _)| (task, job))
        .collect();
    let facts: BTreeSet<String> = match fact {
        Some(f) => [f.trim().to_string()].into(),
        None => jobs
            .iter()
            .flat_map(|(_, j)| j.spec.needs.iter().cloned())
            .collect(),
    };
    let mut out = Vec::new();
    for name in facts {
        let a = answer(conn, &g, &jobs, &name)?;
        if fact.is_some() || (a.evidence != "known" && a.blocked_outcomes > 0) {
            out.push(a);
        }
    }
    out.sort_by(|a, b| {
        b.blocked_outcomes
            .cmp(&a.blocked_outcomes)
            .then(a.unestimated.cmp(&b.unestimated))
            .then(a.effort_minutes.cmp(&b.effort_minutes))
            .then(a.fact.cmp(&b.fact))
    });
    Ok(out)
}
