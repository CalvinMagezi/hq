//! `vault_backlinks`: everything connected to one thing. The thing is a note, a task or a topic;
//! the links between notes come from [`super::linked`], the rest from what `vault.db` records
//! (`hq_db::connections`).

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::connections as ties;
use hq_vault::VaultClient;
use serde_json::{Value, json};

use super::linked::Linked;
use super::validate_path_in_vault;
use hq_tool_api::registry::HqTool;

/// Notes searched for a task's id before they are checked for it.
const MENTION_CANDIDATES: usize = 60;

/// Find everything connected to a note, a task or a topic.
pub struct VaultBacklinksTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

impl VaultBacklinksTool {
    pub fn new(vault: Arc<VaultClient>, db: Option<Arc<Database>>) -> Self {
        Self { vault, db }
    }
}

#[async_trait]
impl HqTool for VaultBacklinksTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_backlinks"
    }

    fn description(&self) -> &str {
        "Everything connected to one thing: a note (path or title), a task id or a topic #tag. For a note: every link to it (with line, ambiguous ones marked), what it links to, and its tasks and topics. For a task or topic: its notes, tasks and topics."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Note path or title, task id, or #topic" }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let asked = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim()
            .to_string();
        let vault = self.vault.vault_path().to_path_buf();
        let db = self.db.clone();
        if !asked.starts_with('#') {
            validate_path_in_vault(&vault, &asked)?;
        }
        tokio::task::spawn_blocking(move || connected(&vault, db.as_deref(), &asked)).await?
    }
}

fn connected(vault: &Path, db: Option<&Database>, asked: &str) -> Result<Value> {
    if asked.starts_with('#') {
        let found = match db {
            Some(db) => db.with_conn(|c| ties::around_topic(c, asked))?,
            None => None,
        };
        return Ok(match found {
            Some(topic) => merged(json!({ "kind": "topic", "exists": true }), &topic)?,
            None => json!({ "kind": "topic", "exists": false, "target": asked }),
        });
    }
    // A task id is looked for only when the words have its shape, so a note's title never is.
    if let Some(db) = db
        && ties::task_id_words(asked) == [asked]
        && let Some(task) = db.with_conn(|c| ties::around_task(c, asked))?
    {
        return around_task(vault, db, task);
    }

    let linked = Linked::open(vault, db)?;
    let Some(target) = linked.find(asked)? else {
        return Ok(json!({ "target": asked, "exists": false, "backlinks": [], "count": 0 }));
    };
    let backlinks = linked.backlinks(db, &target)?;
    let text = linked.text(&target).unwrap_or_default();
    let mut out = json!({
        "target": target,
        "exists": true,
        "count": backlinks.len(),
        "backlinks": backlinks,
        "links": linked.outlinks(&target, &text),
    });
    if let Some(db) = db {
        let (tasks, topics) = db.with_conn(|c| {
            Ok((
                ties::tasks_of_note(c, &target, &text)?,
                ties::topics_of_note(c, &target)?,
            ))
        })?;
        out["tasks"] = json!(tasks);
        out["topics"] = json!(topics);
    }
    Ok(out)
}

/// The stored ties of a task, plus the notes that only mention its id.
fn around_task(vault: &Path, db: &Database, mut task: ties::AroundTask) -> Result<Value> {
    let found =
        db.with_conn(|c| hq_db::search::keyword_search(c, &task.task, MENTION_CANDIDATES))?;
    for hit in found {
        if task.notes.len() >= ties::MOST {
            break;
        }
        let path = hit.note_path;
        if task.notes.iter().any(|n| n.path == path) {
            continue;
        }
        // The search splits an id into words, so look for the id itself.
        let names_it = std::fs::read_to_string(vault.join(&path))
            .is_ok_and(|text| ties::task_id_words(&text).contains(&task.task));
        if names_it {
            task.notes.push(ties::NoteTie {
                path,
                how: "names it",
            });
        }
    }
    merged(json!({ "kind": "task", "exists": true }), &task)
}

fn merged(mut out: Value, rest: &impl serde::Serialize) -> Result<Value> {
    if let (Some(out), Value::Object(rest)) = (out.as_object_mut(), serde_json::to_value(rest)?) {
        out.extend(rest);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "connected_tests.rs"]
mod tests;
