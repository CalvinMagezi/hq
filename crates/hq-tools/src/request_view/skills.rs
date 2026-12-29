//! A list of skill changes as the owner reads it (`crate::skill_batch`).

use serde_json::Value;

use super::{Row, View, shown};
use crate::skill_batch;

const KEPT_NOTE: &str =
    "Each skill removed or rewritten is kept in its archive and can be brought back.";

/// The list as the owner reads it: removals by name, then every new text whole.
pub(super) fn view(args: &Value) -> Option<View> {
    let changes = skill_batch::parse(args).ok()?;
    let mut rows = Vec::new();
    for (action, label) in [
        ("delete", "Remove"),
        ("revert", "Bring back the last version of"),
    ] {
        let names: Vec<String> = changes
            .iter()
            .filter(|c| c.action == action)
            .map(|c| shown(&c.name))
            .collect();
        if !names.is_empty() {
            rows.push(Row {
                label: format!("{label} ({})", names.len()),
                value: names.join("\n"),
            });
        }
    }
    for c in &changes {
        let target = if c.file == skill_batch::SKILL_FILE {
            c.name.clone()
        } else {
            format!("{}/{}", c.name, c.file)
        };
        let (label, value) = match c.action.as_str() {
            "create" => (format!("New skill {}", c.name), shown(&c.content)),
            "write_file" => (format!("New text for {target}"), shown(&c.content)),
            "remove_file" => ("Remove a file".to_string(), shown(&target)),
            _ => continue,
        };
        rows.push(Row {
            label: shown(&label),
            value,
        });
    }
    Some(View {
        does: skill_batch::does(args)?,
        rows,
        notes: vec![KEPT_NOTE.to_string()],
        ..View::default()
    })
}
