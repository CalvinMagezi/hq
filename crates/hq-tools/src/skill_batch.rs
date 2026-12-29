//! `skill_manage` with `action: batch`: a named list of skill changes the owner reads and answers
//! as one card, in place of one card for each. This is the reading of the list; `skill_manage_tool`
//! runs it and `request_view` lays out its card.
//!
//! The card is built from the call itself, so what it lists is what runs: every name, and every new
//! text whole. A key this file does not know is refused, so nothing rides along unread.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use serde_json::{Value, json};

pub const TOOL: &str = "skill_manage";
pub const ACTION: &str = "batch";
pub const MAX_CHANGES: usize = 60;
/// What one such card may carry. A card that cut a new text would not be a review.
pub const CARD_CHARS: usize = 60_000;

pub(crate) const SKILL_FILE: &str = "SKILL.md";
const ALLOWED_FILES: &[&str] = &[SKILL_FILE, "SUMMARY.md", "README.md"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub action: String,
    pub name: String,
    pub file: String,
    pub content: String,
}

impl Change {
    pub(crate) fn writes(&self) -> bool {
        matches!(self.action.as_str(), "create" | "write_file")
    }

    /// The call that makes this one change.
    pub(crate) fn args(&self) -> Value {
        json!({
            "action": self.action,
            "name": self.name,
            "file": self.file,
            "content": self.content,
        })
    }
}

/// A skill's name is one folder's name.
pub(crate) fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        bail!("invalid skill name: must be non-empty and cannot contain /, \\, or ..");
    }
    Ok(())
}

/// The files of a skill a change may write or remove.
pub(crate) fn validate_file(file: &str) -> Result<()> {
    if file.contains('/') || file.contains('\\') || file.contains("..") {
        bail!("invalid file path: must be a basename");
    }
    if !ALLOWED_FILES.contains(&file) {
        bail!("invalid file: allowed values are {:?}", ALLOWED_FILES);
    }
    Ok(())
}

/// Whether this call is a list of changes.
pub fn is_batch(tool: &str, args: &Value) -> bool {
    tool == TOOL && args["action"] == ACTION
}

/// The changes of a batch, or why it cannot run as one.
pub fn parse(args: &Value) -> std::result::Result<Vec<Change>, String> {
    if let Some(extra) = args.as_object().and_then(|map| {
        map.keys()
            .find(|k| !matches!(k.as_str(), "action" | "changes") && !k.starts_with("_hq_"))
    }) {
        return Err(format!(
            "a batch takes only `changes`; put `{extra}` inside each change"
        ));
    }
    let list = args
        .get("changes")
        .and_then(Value::as_array)
        .ok_or("a batch needs `changes`: a list of {action, name, content?, file?}")?;
    if list.is_empty() || list.len() > MAX_CHANGES {
        return Err(format!(
            "a batch takes 1 to {MAX_CHANGES} changes; this has {}",
            list.len()
        ));
    }
    let mut out = Vec::with_capacity(list.len());
    let mut targets: BTreeSet<(String, String)> = BTreeSet::new();
    let mut whole: BTreeSet<String> = BTreeSet::new();
    for (i, item) in list.iter().enumerate() {
        let n = i + 1;
        let map = item
            .as_object()
            .ok_or(format!("change {n} is not an object"))?;
        if let Some(extra) = map
            .keys()
            .find(|k| !matches!(k.as_str(), "action" | "name" | "content" | "file"))
        {
            return Err(format!("change {n} has an unknown key `{extra}`"));
        }
        let text = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or_default();
        let change = Change {
            action: text("action").to_string(),
            name: text("name").to_string(),
            file: match text("file") {
                "" => SKILL_FILE.to_string(),
                file => file.to_string(),
            },
            content: text("content").to_string(),
        };
        if !matches!(
            change.action.as_str(),
            "create" | "write_file" | "remove_file" | "delete" | "revert"
        ) {
            return Err(format!("change {n}: invalid action `{}`", change.action));
        }
        validate_name(&change.name)
            .and_then(|()| validate_file(&change.file))
            .and_then(|()| {
                crate::skill_model::shipped::refuse_builtin(&change.name, "changed by skill_manage")
            })
            .map_err(|e| format!("change {n}: {e}"))?;
        if change.writes() && change.content.is_empty() {
            return Err(format!("change {n}: {} needs content", change.action));
        }
        if !change.writes() && !change.content.is_empty() {
            return Err(format!("change {n}: {} takes no content", change.action));
        }
        // A skill that is removed or put back has no other change, and no file is changed twice.
        let takes_all = matches!(change.action.as_str(), "delete" | "revert");
        let file = if change.action == "create" {
            SKILL_FILE
        } else {
            &change.file
        };
        let seen = targets.iter().any(|(name, _)| *name == change.name);
        if whole.contains(&change.name)
            || takes_all && seen
            || !targets.insert((change.name.clone(), file.to_string()))
        {
            return Err(format!(
                "change {n}: {} is changed twice in this list",
                change.name
            ));
        }
        if takes_all {
            whole.insert(change.name.clone());
        }
        out.push(change);
    }
    Ok(out)
}

pub(crate) fn skills(changes: &[Change]) -> usize {
    changes
        .iter()
        .map(|c| c.name.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

/// What the card's title says, to follow "HQ wants to".
pub fn does(args: &Value) -> Option<String> {
    let changes = parse(args).ok()?;
    Some(match skills(&changes) {
        1 => "change one skill".to_string(),
        n => format!("change {n} skills"),
    })
}
