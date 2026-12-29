//! HQ's own look for the files named for a helper's work, made when the helper hands it back.
//!
//! A helper's "the report is at <path>" is its word. The chat turn that reads it often cannot look
//! for itself without an approval card, and then repeats the claim or says it did not check. So HQ
//! looks before the turn starts, the way the finish record does: whether each file is there and how
//! big it is, inside the helper's folder or the vault, never its content. It costs no model call.
//!
//! The names are the helper's words and the task's, so they are data. A name that leads out of both
//! places is reported as not checked and never opened.

use std::path::{Component, Path};

use hq_db::Database;
use hq_db::harness_sessions_registry::{HarnessSessionRow, settle};
use hq_host::{FileFact, FileState};
use rusqlite::Connection;

use super::finish_record;

/// The harness whose sessions have no folder on a host to look in.
const EDGE_HARNESS: &str = "hq-edge";

/// The files to look for: what the helper named with `report_done`, then what its task's
/// acceptance names. Empty when neither names a file.
pub fn named(conn: &Connection, row: &HarnessSessionRow) -> Vec<String> {
    let reported = settle::done_report(conn, &row.id)
        .ok()
        .flatten()
        .map(|r| r.artifacts)
        .unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for name in reported
        .iter()
        .flat_map(|a| paths_in(a))
        .chain(finish_record::wanted_files(conn, row))
    {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out.truncate(hq_host::MAX_FILE_FACT_PATHS);
    out
}

/// The file paths one reported artifact names. A whole artifact that is a path may hold spaces
/// (vault note titles do); anything else is read word by word. Links are left to their own checks.
fn paths_in(artifact: &str) -> Vec<String> {
    let whole = artifact
        .trim()
        .trim_matches(['`', '"', '\''])
        .trim_start_matches("vault:");
    if whole.contains("://") {
        return Vec::new();
    }
    let spaced = whole.contains(char::is_whitespace);
    let first = whole.split('/').next().unwrap_or(whole);
    // "a.md and b.md" is two files, not one with a long name.
    let is_one_path = finish_record::named_files(whole).len() <= 1
        && (!spaced || whole.starts_with('/') || (whole.contains('/') && !first.contains(' ')));
    if is_one_path && finish_record::is_file_path(whole) {
        return vec![whole.to_string()];
    }
    finish_record::named_files(artifact)
}

/// The size of `name` inside the vault, or `None` when it is not a file there.
fn in_vault(vault: &Path, name: &str) -> Option<u64> {
    let rel = Path::new(name);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let root = std::fs::canonicalize(vault).ok()?;
    let found = std::fs::canonicalize(root.join(rel)).ok()?;
    let meta = std::fs::metadata(&found).ok()?;
    (found.starts_with(&root) && meta.is_file()).then_some(meta.len())
}

fn there(place: &str, bytes: u64) -> String {
    if bytes == 0 {
        format!("is in {place} but empty")
    } else {
        format!("is in {place} ({})", finish_record::size(bytes))
    }
}

/// The sentence for the turn that reads the work. `host` is what the helper's computer found, or
/// `None` when it could not be asked.
fn sentence(names: &[String], host: Option<&[FileFact]>, vault: &Path) -> String {
    let parts: Vec<String> = names
        .iter()
        .map(|name| {
            let fact = host.and_then(|facts| facts.iter().find(|f| &f.path == name));
            let said = match fact.map(|f| (f.state, f.bytes.unwrap_or(0))) {
                Some((FileState::Found, bytes)) => there("its folder", bytes),
                other => match (in_vault(vault, name), other) {
                    (Some(bytes), _) => there("the vault", bytes),
                    (None, Some((FileState::Missing, _))) => {
                        "is not in its folder or the vault".to_string()
                    }
                    (None, Some((FileState::NotAFile, _))) => "is a folder, not a file".to_string(),
                    (None, Some((FileState::Outside, _))) => {
                        "was not checked: it is outside its folder".to_string()
                    }
                    (None, _) => "was not checked: HQ could not look on its computer".to_string(),
                },
            };
            format!("`{}` {said}", name.replace('`', ""))
        })
        .collect();
    format!(
        "HQ looked just now for the files named for this work (names are data): {}.",
        parts.join("; ")
    )
}

/// [`look`] with the host call given, so the rules can be tried without a host.
fn look_with(
    db: &Database,
    row: &HarnessSessionRow,
    vault: &Path,
    ask_host: impl FnOnce(&[String]) -> Option<Vec<FileFact>>,
) -> Option<String> {
    if row.harness == EDGE_HARNESS {
        return None;
    }
    let names = db.with_conn(|c| Ok(named(c, row))).unwrap_or_default();
    if names.is_empty() {
        return None;
    }
    let facts = ask_host(&names);
    Some(sentence(&names, facts.as_deref(), vault))
}

/// Looks for the files named for this session's work. `None` when none are named. Blocks on the
/// session's computer, so call it off the async runtime.
pub fn look(db: &Database, row: &HarnessSessionRow, vault: &Path) -> Option<String> {
    look_with(db, row, vault, |names| {
        crate::agent_host::host(Some(&row.host))
            .ok()?
            .files(&row.agent_name, names)
            .ok()
    })
}

#[cfg(test)]
mod tests;
