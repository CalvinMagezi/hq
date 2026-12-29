//! Running a list of skill changes (`crate::skill_batch`). Before the owner is asked, the whole
//! list is tried on a copy of the skills folder.

use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use super::SkillManageTool;
use crate::skill_batch::{Change, parse};

/// What one batch did.
pub(super) async fn apply(tool: &SkillManageTool, changes: &[Change]) -> Value {
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for change in changes {
        let ran = Box::pin(tool.run_one(&change.args())).await;
        match ran {
            Ok(_) => done.push(format!("{} {}", change.action, change.name)),
            Err(e) => failed.push(json!({
                "action": change.action,
                "name": change.name,
                "why": e.to_string(),
            })),
        }
    }
    json!({
        "status": "batch",
        "ok": failed.is_empty(),
        "done": done,
        "failed": failed,
    })
}

/// Why the list would not run as written, found by running it on a copy. Nothing real changes.
pub(super) async fn rehearse(skills_dir: &Path, write_approval: bool, args: &Value) -> Result<()> {
    let changes = parse(args).map_err(anyhow::Error::msg)?;
    let copy = tempfile::tempdir()?;
    if skills_dir.is_dir() {
        copy_files(skills_dir, copy.path())?;
    }
    let tool = SkillManageTool::new(copy.path().to_path_buf(), write_approval);
    let result = apply(&tool, &changes).await;
    let wrong: Vec<String> = result["failed"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            format!(
                "{}: {}",
                f["name"].as_str().unwrap_or_default(),
                f["why"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !wrong.is_empty() {
        // The copy's folder means nothing to the reader.
        let here = copy.path().to_string_lossy().to_string();
        anyhow::bail!("{}", wrong.join("; ").replace(&here, "skills"));
    }
    Ok(())
}

/// Plain files only: a link is never followed.
fn copy_files(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let kind = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if kind.is_dir() {
            copy_files(&entry.path(), &dest)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
