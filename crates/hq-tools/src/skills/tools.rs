//! The list_skills and load_skill tools.

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::PathBuf;

use crate::skill_model::parse::*;
use hq_tool_api::registry::HqTool;

/// Most skills a `list_skills` query answers with.
const QUERY_ROWS: usize = 8;
/// Most near names offered when `load_skill` is asked for one that does not exist.
const NEAR_NAMES: usize = 3;

pub struct ListSkillsTool {
    skills_dir: PathBuf,
}

impl ListSkillsTool {
    pub fn new(skills_dir: PathBuf) -> Self {
        Self { skills_dir }
    }
}

#[async_trait]
impl HqTool for ListSkillsTool {
    fn name(&self) -> &str {
        "list_skills"
    }

    fn description(&self) -> &str {
        "List skills by name with a short description. With `query` (the task in your own \
         words), only the ones that fit it. Load one with load_skill."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "What you want to do" }
            },
            "required": []
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn category(&self) -> &str {
        "skills"
    }

    /// Short rows only: hints and flags made a long list too big for one reply, and most of the
    /// skills were then dropped from it.
    async fn execute(&self, args: Value) -> Result<Value> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|q| !q.is_empty());
        let rows: Vec<Value> = match query {
            Some(query) => {
                let index = super::SkillHintIndex::build(&self.skills_dir);
                let listed = list_skills(&self.skills_dir);
                index
                    .fitting(query)
                    .into_iter()
                    .take(QUERY_ROWS)
                    .filter_map(|name| listed.iter().find(|s| s.name == name))
                    .map(|s| json!({ "name": s.name, "description": s.description }))
                    .collect()
            }
            None => list_skills(&self.skills_dir)
                .iter()
                .map(|s| {
                    let description = super::hints::short_description(&s.description);
                    json!({ "name": s.name, "description": description })
                })
                .collect(),
        };
        Ok(json!({ "count": rows.len(), "skills": rows }))
    }
}

// ─── LoadSkillTool ──────────────────────────────────────────────

pub struct LoadSkillTool {
    skills_dir: PathBuf,
    /// Optional telemetry sink. When set, every successful `load_skill` call is
    /// logged to `skill_invocations`, keyed by `session_id`. Outcomes are
    /// backfilled later by callers with signal (a task being accepted, a post-session review).
    ///
    /// NOTE: the default MCP registry instantiates `LoadSkillTool` once, ahead
    /// of any specific session, so it uses `new` (no telemetry). Wiring
    /// session-scoped telemetry requires either a per-session tool registry
    /// or passing `session_id` through the `execute` args; both are larger
    /// refactors tracked as follow-up work. Callers that already know the
    /// session id (e.g. coordinator sub-agents, research-loop harness) can
    /// construct this with `with_telemetry` to get invocation logging today.
    telemetry: Option<(std::sync::Arc<hq_db::Database>, String)>,
}

impl LoadSkillTool {
    pub fn new(skills_dir: PathBuf) -> Self {
        Self {
            skills_dir,
            telemetry: None,
        }
    }

    /// Construct a variant that records every successful load to
    /// `skill_invocations` under the given session id.
    pub fn with_telemetry(
        skills_dir: PathBuf,
        db: std::sync::Arc<hq_db::Database>,
        session_id: impl Into<String>,
    ) -> Self {
        Self {
            skills_dir,
            telemetry: Some((db, session_id.into())),
        }
    }
}

#[async_trait]
impl HqTool for LoadSkillTool {
    fn name(&self) -> &str {
        "load_skill"
    }

    /// Weak so vault-only relay sessions, which still get the catalog, keep it.
    fn tool_policy(&self) -> hq_tool_api::registry::ToolPolicy {
        hq_tool_api::registry::ToolPolicy::Weak
    }

    fn description(&self) -> &str {
        "Load a skill by name. Returns the full skill content (instructions)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Skill name (directory name)" }
            },
            "required": ["name"]
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn category(&self) -> &str {
        "skills"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        {
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();

            match parse_skill(&self.skills_dir, name) {
                Some(skill) => {
                    if let Some((db, session_id)) = &self.telemetry {
                        // The task comes from the identity the runtime attested on this call, if
                        // it did: never from anything the model wrote.
                        let task_id = crate::provenance::resolve(&args, db).task_id;
                        let _ = super::log_skill_load(
                            db,
                            &self.skills_dir,
                            &skill.name,
                            session_id,
                            hq_db::skill_invocations::InvocationTrigger::LoadSkill,
                            task_id.as_deref(),
                        );
                    }
                    Ok(json!({
                        "name": skill.name,
                        "description": skill.description,
                        "content": skill.content,
                        "auto_load": skill.auto_load,
                        "load_full": skill.load_full,
                        "next_skills": skill.next_skills,
                    }))
                }
                None => {
                    let index = super::SkillHintIndex::build(&self.skills_dir);
                    // The name as words: `write-report` asks for what `office-authoring` does.
                    let near: Vec<&str> = index
                        .fitting(&name.replace(['-', '_'], " "))
                        .into_iter()
                        .take(NEAR_NAMES)
                        .collect();
                    let mut error = json!({ "error": format!("skill not found: {name}") });
                    if !near.is_empty() {
                        error["did_you_mean"] = json!(near);
                    }
                    Ok(error)
                }
            }
        }
    }
}
