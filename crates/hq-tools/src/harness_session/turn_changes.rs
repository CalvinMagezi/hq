//! What a helper's turn changed, as git shows it, told in a line the owner and the chat can trust.
//!
//! The host looks at the helper's folder before and after each turn (`hq_host::Gauge`) and sends
//! back counts and paths. This turns that into the sentence on the task and the fields in a
//! session's status, and adds the one check only HQ can make: whether the helper stayed inside the
//! paths it was given to own. Everything here is a fact from git except `claimed_unchanged`, which
//! sets the helper's own report against git. Paths are data, so they are cut to one short line.

use hq_host::TurnChanges;
use serde_json::{Value, json};

/// Most files named in the sentence, and the longest path kept.
const NAMED_FILES: usize = 8;
const NAMED_OTHER: usize = 4;
const MAX_PATH_CHARS: usize = 120;

/// A path on one line, no control characters, shortened from the front.
fn clean(path: &str) -> String {
    let flat: String = path.chars().filter(|c| !c.is_control()).collect();
    let count = flat.chars().count();
    if count <= MAX_PATH_CHARS {
        return flat;
    }
    let tail: String = flat.chars().skip(count - MAX_PATH_CHARS).collect();
    format!("...{tail}")
}

fn list(paths: &[String], limit: usize) -> String {
    let shown: Vec<String> = paths.iter().take(limit).map(|p| clean(p)).collect();
    let more = paths.len().saturating_sub(limit);
    match more {
        0 => shown.join(", "),
        n => format!("{} and {n} more", shown.join(", ")),
    }
}

/// Whether `path` is one of the owned paths or inside one. Owned paths are relative to the folder
/// the helper started in, with no `..`, and so are the changed paths; one that climbs out of the
/// folder (`../x`) is outside whatever is owned.
fn owned(path: &str, owns: &[String]) -> bool {
    owns.iter().any(|o| {
        path == o
            || path
                .strip_prefix(o.as_str())
                .is_some_and(|r| r.starts_with('/'))
    })
}

/// The changed paths that are not under any owned path. Empty when nothing is owned (the helper
/// has the whole folder to itself, as in its own worktree).
pub fn outside_owns<'a>(paths: impl Iterator<Item = &'a str>, owns: &[String]) -> Vec<String> {
    if owns.is_empty() {
        return Vec::new();
    }
    paths
        .filter(|p| !owned(p, owns))
        .map(str::to_string)
        .collect()
}

/// The sentence for a turn's task comment, or None when git saw nothing and the helper claimed
/// nothing. Says "git" so a reader knows it is not the helper's word.
pub fn sentence(changes: &TurnChanges, owns: &[String]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    let names: Vec<String> = changes.files.iter().map(|f| f.path.clone()).collect();
    match changes.total_files() {
        0 => parts.push("Git shows no file changed in its folder this turn.".to_string()),
        n => {
            let head = if n == 1 {
                "1 file".to_string()
            } else {
                format!("{n} files")
            };
            let shown: Vec<String> = names.iter().take(NAMED_FILES).map(|p| clean(p)).collect();
            let rest = n.saturating_sub(shown.len());
            let tail = if rest > 0 {
                format!(" and {rest} more")
            } else {
                String::new()
            };
            parts.push(format!(
                "Changed in its folder (from git): {head}, +{} -{} lines: {}{tail}.",
                changes.added,
                changes.removed,
                shown.join(", ")
            ));
        }
    }
    if changes.commits > 0 {
        let c = changes.commits;
        parts.push(format!("{c} commit{} made.", if c == 1 { "" } else { "s" }));
    }
    let outside = outside_owns(changes.files.iter().map(|f| f.path.as_str()), owns);
    if !outside.is_empty() {
        parts.push(format!(
            "Outside the paths it was given to own: {}.",
            list(&outside, NAMED_OTHER)
        ));
    }
    if !changes.claimed_unchanged.is_empty() {
        parts.push(format!(
            "It said it edited these, git shows no change: {}.",
            list(&changes.claimed_unchanged, NAMED_OTHER)
        ));
    }
    // Only worth saying when some of what changed was reported and some was not: a helper that
    // reported nothing at all (a shell-only turn) would flag every file.
    if !changes.unreported.is_empty() && changes.unreported.len() < changes.total_files() {
        parts.push(format!(
            "Changed with no edit report (a shell command or a generator): {}.",
            list(&changes.unreported, NAMED_OTHER)
        ));
    }
    Some(parts.join(" "))
}

/// The record as it goes into a session's status, with `outside_owns` filled in when the helper
/// owns paths.
pub fn view(changes: &TurnChanges, owns: &[String]) -> Value {
    let mut v = serde_json::to_value(changes).unwrap_or_else(|_| json!({}));
    let outside = outside_owns(changes.files.iter().map(|f| f.path.as_str()), owns);
    if !outside.is_empty() {
        v["outside_owns"] = json!(outside);
    }
    v["source"] = json!("git, read by the host after the turn");
    v
}

/// Adds `outside_owns` to a status view that already carries `turn.changed`, for callers that built
/// the view without knowing the session's owned paths.
pub fn flag_owns(view: &mut Value, owns: &[String]) {
    if owns.is_empty() {
        return;
    }
    let Some(changed) = view.pointer_mut("/turn/changed") else {
        return;
    };
    let paths: Vec<String> = changed["files"]
        .as_array()
        .map(|files| {
            files
                .iter()
                .filter_map(|f| f["path"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let outside = outside_owns(paths.iter().map(String::as_str), owns);
    if !outside.is_empty() {
        changed["outside_owns"] = json!(outside);
    }
}

#[cfg(test)]
mod tests;
