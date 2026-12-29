//! A goal's vault note: the reasoning behind the state the database holds. HQ appends to it, one
//! line at a time, and never rewrites what is there, so the owner's own edits stay.

use std::path::Path;

use anyhow::Result;
use hq_core::goal::slug;
use hq_db::goals::Goal;

pub fn path(goal: &Goal) -> String {
    let area = if goal.spec.area.is_empty() {
        "personal"
    } else {
        &goal.spec.area
    };
    let name = slug(&goal.spec.title).replace(':', "-");
    format!("Notebooks/Goals/{area}/{name}-{}.md", goal.id)
}

fn header(goal: &Goal) -> String {
    let spec = &goal.spec;
    let mut out = format!(
        "---\ntype: goal\ngoal_id: {}\n---\n\n# {}\n\nWhy: {}\n\n## Done when\n\n",
        goal.id, spec.title, spec.why
    );
    for (i, l) in spec.done.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, l.text));
    }
    for (head, items) in [
        ("Assumptions", &spec.assumptions),
        ("Out of scope", &spec.out_of_scope),
        ("Only the owner can do", &spec.needs_owner),
    ] {
        if !items.is_empty() {
            out.push_str(&format!("\n## {head}\n\n"));
            for i in items {
                out.push_str(&format!("- {i}\n"));
            }
        }
    }
    out.push_str("\n## Log\n\n");
    out
}

/// Adds one dated line, making the note first when it is not there.
pub fn append(vault: &Path, goal: &Goal, line: &str, now: i64) -> Result<String> {
    let rel = goal.note_path.clone().unwrap_or_else(|| path(goal));
    let full = vault.join(&rel);
    let mut text = match std::fs::read_to_string(&full) {
        Ok(t) => t,
        Err(_) => header(goal),
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let day = chrono::DateTime::from_timestamp(now, 0)
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
    text.push_str(&format!("- {day} UTC: {flat}\n"));
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
    }
    hq_core::fs_atomic::write_atomic(&full, text.as_bytes())?;
    Ok(rel)
}
