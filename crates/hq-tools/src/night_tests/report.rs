//! A helper's verdict into tasks, and a finished night into one item for the owner.

use anyhow::{Result, bail};
use hq_core::types::{NIGHT_TESTS_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::night_tests::{self as store, Run};
use hq_db::tasks as t;
use serde_json::Value;

use super::{Kind, brief};
use crate::task_placement::find_or_create_initiative;
use hq_tool_api::util::generate_id;

/// Longest part of a helper's note that goes into a task.
const NOTE_CHARS: usize = 3_000;
const TITLE_CHARS: usize = 100;
const INITIATIVE: &str = "Night tests";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub slug: &'static str,
    pub criterion: &'static str,
    pub note: String,
}

/// The criteria of `kind` the verdict says fail. Lines it was not asked to judge are ignored. A
/// verdict that judges none of them is not a verdict.
pub fn faults(kind: Kind, verdict: &str) -> Result<Vec<Fault>> {
    let value: Value = serde_json::from_str(verdict)?;
    let Some(judged) = value.get("criteria").and_then(Value::as_array) else {
        bail!("the verdict has no criteria");
    };
    let mut found = Vec::new();
    let mut answered = 0;
    for &(slug, criterion) in kind.criteria() {
        let Some(entry) = judged.iter().find(|j| {
            j.get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| text.trim() == criterion)
        }) else {
            continue;
        };
        answered += 1;
        if entry.get("result").and_then(Value::as_str) == Some("fail") {
            let note = entry
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or_default();
            found.push(Fault {
                slug,
                criterion,
                note: note.chars().take(NOTE_CHARS).collect(),
            });
        }
    }
    if answered == 0 {
        bail!("the verdict judges none of the criteria");
    }
    Ok(found)
}

/// Files each fault as a task, one for each project and check. A check that fails while its task
/// is open adds a comment, and one whose task was marked complete is filed anew: it came back.
pub fn file(db: &Database, run: &Run, kind: Kind, found: &[Fault]) -> Result<()> {
    if found.is_empty() {
        return Ok(());
    }
    db.with_conn(|c| {
        let initiative = find_or_create_initiative(c, "personal", None, INITIATIVE)?;
        let name = brief::short_name(&run.repo);
        for fault in found {
            let what = fault.note.lines().next().unwrap_or_default().trim();
            let what = if what.is_empty() {
                fault.criterion
            } else {
                what
            };
            let title: String = format!("{name}: {what}").chars().take(TITLE_CHARS).collect();
            let description = format!(
                "Found by a night test ({}) of {} on {}, {} using {}.\n\nWhat should be true: {}\n\n\
                 The helper's own words, not checked by anyone yet:\n\n{}",
                kind.words(),
                run.repo,
                run.night,
                run.host,
                run.harness,
                fault.criterion,
                quoted(&fault.note),
            );
            let tags = vec!["night-test".to_string()];
            let key = format!("night-test:{}:{}:{}", run.repo, kind.id(), fault.slug);
            let new = |external_id| t::NewTask {
                title: &title,
                description: &description,
                priority: (kind == Kind::BreakIn).then_some("high"),
                due_date: None,
                start_date: None,
                parent_task_id: None,
                tags: &tags,
                assignees: &[],
                created_by: "hq:night-tests",
                external_id: Some(external_id),
                estimate_minutes: None,
                long_horizon: false,
            };
            let (task, created) =
                t::create_task_dedup(c, &generate_id("tk"), &initiative.id, &new(&key))?;
            if created {
                continue;
            }
            if task.status == t::STATUS_COMPLETE {
                let again = format!("{key}:{}", run.night);
                t::create_task_dedup(c, &generate_id("tk"), &initiative.id, &new(&again))?;
            } else {
                let body = format!(
                    "The same check failed again on {} ({} using {}).\n\n{}",
                    run.night,
                    run.host,
                    run.harness,
                    quoted(&fault.note)
                );
                t::add_comment(c, &task.id, "hq:night-tests", &body, None)?;
            }
        }
        Ok(())
    })
}

fn quoted(text: &str) -> String {
    text.lines()
        .map(|l| format!("> {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One line for a run, in the owner's words.
fn line(run: &Run) -> String {
    let kind: &str = match Kind::parse(&run.kind) {
        Some(kind) => kind.words(),
        None => &run.kind,
    };
    let what = format!("{}, {kind}", brief::short_name(&run.repo));
    let how = match run.state.as_str() {
        store::DONE if run.faults == 0 => "nothing found".to_string(),
        store::DONE if run.faults == 1 => "1 fault".to_string(),
        store::DONE => format!("{} faults", run.faults),
        store::NO_REPORT => "ended without a report".to_string(),
        store::TIMED_OUT => "ran out of time".to_string(),
        store::INTERRUPTED if !run.note.is_empty() => run.note.clone(),
        store::INTERRUPTED => "cut off, its computer stopped answering".to_string(),
        store::FAILED => format!("did not start: {}", run.note),
        other => other.to_string(),
    };
    format!("{what}: {how} ({}, {}).", run.host, run.harness)
}

/// The item that says how `night` went, or `None` when there is nothing to say.
pub fn item(night: &str, runs: &[Run], waiting: &str) -> Option<ValueItem> {
    let faults: i64 = runs.iter().map(|r| r.faults).sum();
    let (title, body) = if runs.is_empty() {
        if waiting.is_empty() {
            return None;
        }
        ("Night tests did not run".to_string(), waiting.to_string())
    } else {
        let title = match faults {
            0 if runs.iter().all(|r| r.state == store::DONE) => {
                "Night tests: nothing found".to_string()
            }
            0 => "Night tests did not finish".to_string(),
            1 => "Night tests: 1 fault found".to_string(),
            n => format!("Night tests: {n} faults found"),
        };
        let mut body = runs.iter().map(line).collect::<Vec<_>>().join("\n");
        if faults > 0 {
            body.push_str("\nThe faults are tasks under Night tests. Nothing was changed.");
        }
        (title, body)
    };
    Some(
        ValueItem::new(NIGHT_TESTS_SOURCE, ValueKind::Fyi, title, body)
            .with_dedup_key(format!("night-tests:{night}")),
    )
}
