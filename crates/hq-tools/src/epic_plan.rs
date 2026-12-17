//! `epic_plan`: the front door for "build me X". One call turns a request into an initiative with
//! its slices (tasks), what each slice waits on and the acceptance lines each is judged against, so
//! the chat no longer builds an epic by hand with a dozen task calls. Nothing runs from here:
//! filing tasks starts no helper, and the pipeline starts none without the owner's job card
//! (`job_card`, the one yes up front). The reply is the plan to show the owner before that card.
//!
//! The same table is what `show` reads back later (state, pull request, waits), and what the
//! owner is told once when the last slice merges.
//!
//! A slice is a normal task, so the queue, the review loop and the merge step treat it like any
//! other. The tool only refuses what could steer helpers by itself: a tainted chat (one that read
//! outside text), a helper, a team or a connector may not file a plan, because a plan decides what
//! gets built unattended.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::pr_tasks;
use hq_db::tasks as t;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::{arg_str, generate_id};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::task_placement::{Placement, create_task_in};

pub const TOOL: &str = "epic_plan";
/// Slices one plan may hold. More than this is two epics.
pub const MAX_SLICES: usize = 8;
const MAX_TITLE: usize = 120;
const MAX_ACCEPTANCE_LINES: usize = 8;
const MAX_LINE: usize = 240;
const MAX_NAME: usize = 80;
const TAG_SLICE: &str = "epic-slice";
const CREATED_BY: &str = "epic_plan";

pub fn create_epic_plan_tools(db: Arc<Database>) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(EpicPlanTool { db })]
}

pub struct EpicPlanTool {
    db: Arc<Database>,
}

struct Slice {
    title: String,
    acceptance: Vec<String>,
    waits_on: Vec<usize>,
    lane: Option<String>,
}

/// Whether the caller may file a plan: the owner's own chat, never a tainted one, a helper or a
/// connector.
fn refusal_for_caller(args: &Value) -> Option<&'static str> {
    if crate::harness_session::is_tasks_scope(args)
        || crate::harness_session::caller_session(args).is_some()
        || crate::host_update::acting_for_another(args)
    {
        return Some(
            "Only the owner's own chat files an epic plan, not a helper, a team or a connector.",
        );
    }
    if args
        .get(crate::tasks::TAINTED_SESSION_ARG)
        .and_then(Value::as_bool)
        == Some(true)
    {
        return Some(
            "This chat read outside text, so it may not file an epic plan that decides what gets built unattended. Start a fresh chat from your own words.",
        );
    }
    None
}

fn clean(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

fn parse_slices(args: &Value) -> Result<Vec<Slice>> {
    let Some(items) = args.get("slices").and_then(Value::as_array) else {
        bail!("`slices` is required: a list of {{title, acceptance, waits_on, lane}}");
    };
    if items.is_empty() || items.len() > MAX_SLICES {
        bail!(
            "a plan has 1 to {MAX_SLICES} slices, this one has {}. A bigger job is two epics.",
            items.len()
        );
    }
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let n = i + 1;
        let title = clean(item["title"].as_str().unwrap_or_default(), MAX_TITLE);
        if title.is_empty() {
            bail!("slice {n} has no title");
        }
        let acceptance: Vec<String> = match &item["acceptance"] {
            Value::String(s) => s.lines().map(|l| clean(l, MAX_LINE)).collect(),
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .map(|l| clean(l, MAX_LINE))
                .collect(),
            _ => Vec::new(),
        }
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
        if acceptance.is_empty() {
            bail!(
                "slice {n} (\"{title}\") has no acceptance lines. Finished work is judged against them, so each slice needs at least one checkable line."
            );
        }
        if acceptance.len() > MAX_ACCEPTANCE_LINES {
            bail!("slice {n} has more than {MAX_ACCEPTANCE_LINES} acceptance lines; split it");
        }
        let mut waits_on = Vec::new();
        for w in item["waits_on"].as_array().into_iter().flatten() {
            let Some(k) = w.as_u64().map(|k| k as usize) else {
                bail!("slice {n}: `waits_on` takes slice numbers such as 1");
            };
            if k == 0 || k >= n {
                bail!(
                    "slice {n} can only wait on an earlier slice (1 to {}), not {k}",
                    n - 1
                );
            }
            if !waits_on.contains(&k) {
                waits_on.push(k);
            }
        }
        let lane = item["lane"]
            .as_str()
            .map(|l| clean(l, 24).to_ascii_lowercase())
            .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        out.push(Slice {
            title,
            acceptance,
            waits_on,
            lane,
        });
    }
    Ok(out)
}

fn description_of(slice: &Slice, epic: &str) -> String {
    let lines: Vec<String> = slice.acceptance.iter().map(|l| format!("- {l}")).collect();
    format!(
        "Part of the epic \"{epic}\".\n\nAcceptance:\n{}",
        lines.join("\n")
    )
}

/// Files the plan: the initiative (found or made), one task per slice and the waits. Filing the
/// same plan again changes nothing: each slice is keyed by the epic and its place in the plan.
fn file_plan(
    db: &Database,
    name: &str,
    space: &str,
    folder: Option<&str>,
    slices: &[Slice],
) -> Result<Value> {
    db.with_conn(|c| {
        t::in_write_tx(c, |c| {
            let initiative =
                crate::task_placement::find_or_create_initiative(c, space, folder, name)?;
            let mut ids: Vec<(String, String)> = Vec::new();
            let mut created_any = false;
            for (i, slice) in slices.iter().enumerate() {
                let mut tags = vec![TAG_SLICE.to_string()];
                if let Some(lane) = &slice.lane {
                    tags.push(format!("lane:{lane}"));
                }
                let description = description_of(slice, name);
                let key = format!("epic:{}:{}", initiative.id, i + 1);
                let (task, created) = create_task_in(
                    c,
                    &generate_id("tk"),
                    Some(&initiative.id),
                    &Placement {
                        space_id: space,
                        folder_name: folder,
                        initiative_name: name,
                    },
                    &t::NewTask {
                        title: &slice.title,
                        description: &description,
                        tags: &tags,
                        created_by: CREATED_BY,
                        external_id: Some(&key),
                        ..t::NewTask::default()
                    },
                )?;
                created_any |= created;
                ids.push((task.id, task.display_id));
            }
            for (i, slice) in slices.iter().enumerate() {
                for k in &slice.waits_on {
                    t::add_dependency(c, &ids[i].0, &ids[k - 1].0, CREATED_BY)?;
                }
            }
            let rows = pr_tasks::epic_rows(c, &initiative.id)?;
            Ok(json!({
                "epic": initiative.name,
                "initiative_id": initiative.id,
                "filed_new": created_any,
                "slices": rows.len(),
                "table": pr_tasks::epic_table(&rows),
            }))
        })
    })
}

fn show(db: &Database, which: &str) -> Result<Value> {
    db.with_conn(|c| {
        let all = t::list_initiatives(c, None, None)?;
        let found = all
            .iter()
            .find(|i| i.id == which || i.slug == which || i.name.eq_ignore_ascii_case(which));
        let Some(i) = found else {
            bail!("no epic or initiative called '{which}'");
        };
        let rows = pr_tasks::epic_rows(c, &i.id)?;
        let (open, total) = pr_tasks::initiative_progress(c, &i.id)?;
        Ok(json!({
            "epic": i.name,
            "initiative_id": i.id,
            "open": open,
            "total": total,
            "table": pr_tasks::epic_table(&rows),
        }))
    })
}

#[async_trait]
impl HqTool for EpicPlanTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Turn \"build me X\" into an epic in one call: an initiative with 1 to 8 slices, each with checkable acceptance lines, an optional lane (a hint for which helper does it) and the earlier slices it waits on. action=create files it and returns the plan as a table: show that to the owner in plain words, then ask for the one job card (`job_card start`) that lets helpers run; nothing starts without it. Filing the same plan again changes nothing. action=show reads an epic back (state, pull request and waits per slice). Slices that a review could not settle are filed later as follow-ups by HQ itself. Only the owner's own chat that has read no outside text may file a plan."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["create", "show"], "default": "create" },
                "name": { "type": "string", "description": "create: the epic's name, a short phrase. show: the epic's name, slug or id." },
                "space_id": { "type": "string", "default": "personal" },
                "folder": { "type": "string", "description": "create: folder to file the epic under (optional)" },
                "slices": {
                    "type": "array",
                    "description": "create: 1 to 8 slices in build order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "acceptance": { "type": "array", "items": { "type": "string" }, "description": "One checkable line per thing that must be true when the slice is done." },
                            "waits_on": { "type": "array", "items": { "type": "integer" }, "description": "Numbers (from 1) of earlier slices this one needs merged first." },
                            "lane": { "type": "string", "description": "Optional hint such as rust, web, android, docs." }
                        },
                        "required": ["title", "acceptance"]
                    }
                }
            },
            "required": ["name"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some(
            "plan an epic, break a big request into slices, build me X end to end, initiative with slices and waits",
        )
    }
    fn is_read_only(&self) -> bool {
        false
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let name = clean(&arg_str(&args, "name"), MAX_NAME);
        if name.is_empty() {
            bail!("`name` is required");
        }
        match arg_str(&args, "action").as_str() {
            "show" => show(&self.db, &name),
            "" | "create" => {
                if let Some(why) = refusal_for_caller(&args) {
                    bail!(why);
                }
                let slices = parse_slices(&args)?;
                let space = {
                    let s = arg_str(&args, "space_id");
                    if s.is_empty() {
                        "personal".to_string()
                    } else {
                        s
                    }
                };
                let folder = Some(arg_str(&args, "folder")).filter(|f| !f.trim().is_empty());
                let mut out = file_plan(&self.db, &name, &space, folder.as_deref(), &slices)?;
                out["next"] = json!(
                    "Show the owner this plan in plain words. Nothing is running. To let helpers build it, ask for the job card (`job_card start`) once; HQ then starts the slices that wait on nothing and each merge starts the next."
                );
                Ok(out)
            }
            other => bail!("unknown action '{other}': use create or show"),
        }
    }
}

#[cfg(test)]
mod tests;
