//! `team_template`: the lead's planning step. It lists the role catalogue and the three team
//! templates, returns one with a `plan.md` to fill in, and runs the formation gate on the parts a
//! lead has in mind (`crate::roles::gate`). It starts nothing and writes nothing.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use serde_json::{Value, json};

use crate::roles::gate::{self, Part, Worth};
use crate::roles::{Catalogue, Role, templates};

pub struct TeamTemplateTool;

#[async_trait]
impl HqTool for TeamTemplateTool {
    fn name(&self) -> &str {
        "team_template"
    }
    fn description(&self) -> &str {
        "Plan a team before you delegate. With no arguments: the roles you can give agent_delegate and the team templates. With template: that template's members, rules and a plan.md to fill in. With parts: the formation gate, which says whether the work is worth a team or one helper should run it."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "template": { "type": "string", "description": "research-squad, build-pair, feature-team, or one the owner added" },
                "goal": { "type": "string", "description": "One line, used in the plan.md" },
                "parts": {
                    "type": "array",
                    "description": "The parts you would delegate. Run the gate before you form a team.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "role": { "type": "string", "description": "A role from the catalogue" },
                            "owns": { "type": "array", "items": { "type": "string" }, "description": "Paths the part writes" },
                            "depends_on": { "type": "array", "items": { "type": "string" }, "description": "Titles of parts that must finish first" },
                            "worktree": { "type": "boolean", "description": "The part works on its own worktree" }
                        },
                        "required": ["title", "role"]
                    }
                },
                "value": { "type": "string", "enum": ["low", "normal", "high"], "description": "Whether the result is worth more than one helper's run. Default normal." }
            }
        })
    }
    fn category(&self) -> &str {
        "agent-comm"
    }
    fn is_read_only(&self) -> bool {
        true
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let vault = hq_core::config::HqConfig::load()?.vault_path;
        let roles = Catalogue::load(&vault);
        let (all, broken) = templates::load(&vault);
        answer(&args, &roles, &all, &broken)
    }
}

fn role_json(r: &Role) -> Value {
    json!({
        "name": r.name,
        "for": r.summary,
        "purpose": r.purpose.as_str(),
        "writes": r.writer,
        "policy": r.policy,
        "lanes": r.lanes,
        "aliases": r.aliases,
        "from": r.source.as_str(),
    })
}

fn template_json(t: &templates::Template, roles: &Catalogue, goal: &str) -> Value {
    json!({
        "name": t.name,
        "use": t.summary,
        "members": t.members.iter().map(|m| json!({"role": m.role, "up_to": m.up_to, "note": m.note})).collect::<Vec<_>>(),
        "rules": t.rules,
        "integrate": t.integrate,
        "fixer_rounds": t.fixer_rounds,
        "most_helpers": t.most_helpers(),
        "problems": t.problems(roles),
        "from": t.source.as_str(),
        "plan_md": t.plan_skeleton(goal),
        "save_plan": "Write plan_md, filled in, into your team's folder (context_note_write) before you delegate, then give each part a role and its own done_criteria.",
    })
}

/// The reply for `args`: the pure part of the tool, so it is tested without a vault.
pub(super) fn answer(
    args: &Value,
    roles: &Catalogue,
    all: &[templates::Template],
    broken: &[(String, String)],
) -> Result<Value> {
    let (name, goal) = (arg_str(args, "template"), arg_str(args, "goal"));
    let mut out = json!({});
    if let Some(parts) = args.get("parts").filter(|p| !p.is_null()) {
        let worth = Worth::parse(&arg_str(args, "value"))?;
        out["gate"] = gate::evaluate(roles, &parse_parts(parts)?, worth)?.to_json();
    }
    if !name.trim().is_empty() {
        let wanted = name.trim().to_ascii_lowercase();
        if let Some((_, why)) = broken.iter().find(|(n, _)| *n == wanted) {
            bail!("the template file Agents/templates/{wanted}.md does not parse ({why})");
        }
        let Some(t) = all.iter().find(|t| t.name == wanted) else {
            bail!(
                "unknown template \"{}\" (one of: {})",
                name.trim(),
                all.iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        };
        out["template"] = template_json(t, roles, &goal);
    }
    if out.as_object().is_some_and(|o| o.is_empty()) {
        out["roles"] = json!(roles.roles().iter().map(role_json).collect::<Vec<_>>());
        out["templates"] = json!(all
            .iter()
            .map(|t| json!({"name": t.name, "use": t.summary, "most_helpers": t.most_helpers(), "from": t.source.as_str()}))
            .collect::<Vec<_>>());
        out["next"] = json!(
            "Pass parts to run the formation gate, or template for one template's plan.md. Give agent_delegate a role to start a part."
        );
        if !broken.is_empty() {
            out["files_not_read"] = json!(broken);
        }
    }
    Ok(out)
}

fn parse_parts(value: &Value) -> Result<Vec<Part>> {
    let Some(list) = value.as_array() else {
        bail!("parts is a list of {{title, role, owns, depends_on}}");
    };
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    list.iter()
        .map(|p| {
            Ok(Part {
                title: arg_str(p, "title"),
                role: arg_str(p, "role"),
                owns: strings(p.get("owns")),
                depends_on: strings(p.get("depends_on")),
                worktree: p.get("worktree").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}
