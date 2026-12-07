//! Where a new note is filed and what it is called, checked at write time.
//!
//! The notes check (`health.rs`) finds damage after the fact. This module is the cheap half that
//! runs while the writer still has the context: a new note is about to land in a folder that is a
//! spelling variant of one that already exists (`Projects/Agent HQ` next to `Projects/Agent-HQ`),
//! in a folder that is two folders with the slash dropped (`ProjectsChamuka`), under a name that
//! says nothing (`Untitled`, a timestamp), or under a name another note already has, which makes
//! every `[[link]]` to either one ambiguous.
//!
//! [`hints_for_new_note`] only advises. It writes nothing, never refuses a write, and says nothing
//! about a note that already exists (an edit is not a filing decision).

use crate::links::fold;
use crate::walk::{NOTES_DIR, Walked, walk};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Most other notes named in a [`HintKind::SameNameElsewhere`] hint.
const MAX_LISTED: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HintKind {
    /// The folder is new, and differs from an existing one only in case, spaces or punctuation.
    SimilarFolder,
    /// The folder is new, and is the names of two existing nested folders run together.
    JoinedFolder,
    /// The note's name says nothing about it.
    GenericName,
    /// Another note elsewhere has the same name.
    SameNameElsewhere,
}

/// One piece of advice about a note that is about to be created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub kind: HintKind,
    /// A sentence the writer can act on.
    pub message: String,
    /// The folder or path that would fit better, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Names that are the same in many folders on purpose, so a repeat is not a sign of a duplicate.
const SHARED_NAMES: &[&str] = &[
    "index", "readme", "overview", "profile", "log", "summary", "notes", "meta",
];

/// Names that tell a later reader nothing.
const GENERIC_NAMES: &[&str] = &[
    "untitled",
    "untitlednote",
    "newnote",
    "note",
    "newdocument",
    "document",
    "draft",
    "temp",
    "test",
];

/// A name with case, spaces and punctuation taken out, so `Agent HQ` and `agent-hq` match.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Advice about creating the note at `rel` (vault-relative). Empty when `rel` exists already, is
/// outside `Notebooks/`, or nothing looks off.
pub fn hints_for_new_note(vault: &Path, rel: &str) -> Vec<Hint> {
    let rel = rel.replace('\\', "/");
    let Some(inner) = rel
        .strip_prefix(NOTES_DIR)
        .and_then(|r| r.strip_prefix('/'))
    else {
        return Vec::new();
    };
    if vault.join(&rel).exists() {
        return Vec::new();
    }
    let walked = walk(vault, false);
    hints_in(&walked, &rel, inner)
}

fn hints_in(walked: &Walked, rel: &str, inner: &str) -> Vec<Hint> {
    let mut out = Vec::new();
    let (folder, file) = match inner.rsplit_once('/') {
        Some((f, n)) => (f, n),
        None => ("", inner),
    };
    let stem = file.strip_suffix(".md").unwrap_or(file);

    if let Some(hint) = folder_hint(walked, folder) {
        out.push(hint);
    }
    if is_generic(stem) {
        out.push(Hint {
            kind: HintKind::GenericName,
            message: format!(
                "'{stem}' says nothing about the note. A name that states what it holds is found \
                 again and links to it read well."
            ),
            suggestion: None,
        });
    }
    let key = fold(stem);
    if !key.is_empty() && !SHARED_NAMES.contains(&key.as_str()) {
        let others: Vec<String> = walked
            .notes
            .iter()
            .filter(|n| n.rel != rel && fold(file_stem(&n.rel)) == key)
            .map(|n| n.rel.clone())
            .collect();
        if !others.is_empty() {
            let shown: Vec<&str> = others.iter().take(MAX_LISTED).map(String::as_str).collect();
            out.push(Hint {
                kind: HintKind::SameNameElsewhere,
                message: format!(
                    "A note with this name already exists ({}); a [[{stem}]] link can then mean \
                     either. Append to that note if it is the same subject, else use a more \
                     specific name.",
                    shown.join(", ")
                ),
                suggestion: others.first().cloned(),
            });
        }
    }
    out
}

fn file_stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// Whether a note name says nothing: a bare placeholder (with or without a number after it) or
/// an import's leading timestamp.
fn is_generic(stem: &str) -> bool {
    let key = squash(stem);
    let bare = key.trim_end_matches(|c: char| c.is_ascii_digit());
    if GENERIC_NAMES.contains(&bare) {
        return true;
    }
    // `1794830240864-0-CURRICULUM VITAE`: ten or more digits then a dash.
    let digits = stem.chars().take_while(char::is_ascii_digit).count();
    digits >= 10 && stem[digits..].starts_with('-')
}

/// The existing folders under `Notebooks/`, with every ancestor, as `A`, `A/B`.
fn folders_of(walked: &Walked) -> BTreeSet<String> {
    folder_counts(walked.notes.iter().map(|n| n.rel.as_str()))
        .into_keys()
        .collect()
}

/// Every folder under `Notebooks/` with the notes directly in it (0 for a folder that holds only
/// other folders), from note paths.
fn folder_counts<'a>(rels: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for rel in rels {
        let Some(inner) = rel.strip_prefix("Notebooks/") else {
            continue;
        };
        let mut acc = String::new();
        let mut parts = inner.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break; // the file name
            }
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            out.entry(acc.clone()).or_insert(0);
        }
        if let Some((folder, _)) = inner.rsplit_once('/') {
            *out.entry(folder.to_string()).or_insert(0) += 1;
        }
    }
    out
}

fn folder_hint(walked: &Walked, folder: &str) -> Option<Hint> {
    if folder.is_empty() {
        return None;
    }
    let existing = folders_of(walked);
    if existing.contains(folder) {
        return None;
    }
    // The first folder on the path that does not exist yet is the one being created.
    let parts: Vec<&str> = folder.split('/').collect();
    let mut prefix = String::new();
    let mut created = None;
    for part in &parts {
        let next = if prefix.is_empty() {
            (*part).to_string()
        } else {
            format!("{prefix}/{part}")
        };
        if !existing.contains(&next) {
            created = Some((prefix.clone(), (*part).to_string()));
            break;
        }
        prefix = next;
    }
    let (prefix, name) = created?;
    let key = squash(&name);
    if key.is_empty() {
        return None;
    }
    let rest = &parts[prefix.split('/').filter(|p| !p.is_empty()).count() + 1..];
    let tail = if rest.is_empty() {
        String::new()
    } else {
        format!("/{}", rest.join("/"))
    };

    // A sibling that differs only in case, spaces or punctuation.
    let similar = existing.iter().find(|f| {
        let (parent, leaf) = f.rsplit_once('/').unwrap_or(("", f.as_str()));
        parent == prefix && leaf != name && squash(leaf) == key
    });
    if let Some(sim) = similar {
        let better = format!("{sim}{tail}");
        return Some(Hint {
            kind: HintKind::SimilarFolder,
            message: format!(
                "'{}' is a new folder next to the existing '{sim}'. Notes about one subject split \
                 across both are found only half the time; file this one in '{better}' unless the \
                 subject is genuinely different.",
                if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                }
            ),
            suggestion: Some(better),
        });
    }

    // Top-level only: two nested folders with the slash dropped.
    if prefix.is_empty() {
        let joined = existing.iter().find(|f| {
            f.split_once('/')
                .filter(|(_, b)| !b.contains('/'))
                .is_some_and(|(a, b)| format!("{}{}", squash(a), squash(b)) == key)
        });
        if let Some(j) = joined {
            let better = format!("{j}{tail}");
            return Some(Hint {
                kind: HintKind::JoinedFolder,
                message: format!(
                    "'{name}' looks like '{j}' with the slash left out. File the note in \
                     '{better}' unless that is really a new top-level folder."
                ),
                suggestion: Some(better),
            });
        }
    }
    None
}

/// Folders that are one folder written two ways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwinFolders {
    /// `(folder, notes directly in it)`, the fullest first.
    pub folders: Vec<(String, usize)>,
}

/// A top-level folder that is two nested folders with the slash dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedFolder {
    pub folder: String,
    pub notes: usize,
    /// The nested folder it was probably meant to be.
    pub belongs_in: String,
}

/// How the notes are filed and named, found from paths alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilingReport {
    pub twin_folders: Vec<TwinFolders>,
    pub joined_folders: Vec<JoinedFolder>,
    /// Notes whose name says nothing.
    pub placeholder_names: Vec<String>,
}

impl FilingReport {
    /// Things worth a look. Not damage, and never counted as a problem.
    pub fn total(&self) -> usize {
        self.twin_folders.len() + self.joined_folders.len() + self.placeholder_names.len()
    }
}

/// The filing problems in a set of note paths (vault-relative).
pub fn audit<'a>(rels: impl Iterator<Item = &'a str> + Clone) -> FilingReport {
    let counts = folder_counts(rels.clone());
    let mut groups: BTreeMap<(String, String), Vec<(String, usize)>> = BTreeMap::new();
    for (folder, n) in &counts {
        let (parent, leaf) = folder.rsplit_once('/').unwrap_or(("", folder.as_str()));
        let key = squash(leaf);
        if !key.is_empty() {
            groups
                .entry((parent.to_string(), key))
                .or_default()
                .push((folder.clone(), *n));
        }
    }
    let mut twin_folders: Vec<TwinFolders> = groups
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|mut folders| {
            folders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            TwinFolders { folders }
        })
        .collect();
    twin_folders.sort_by(|a, b| a.folders[0].0.cmp(&b.folders[0].0));

    let mut joined_folders = Vec::new();
    for (folder, n) in counts.iter().filter(|(f, _)| !f.contains('/')) {
        let key = squash(folder);
        if key.is_empty() {
            continue;
        }
        let hit = counts.keys().find(|f| {
            f.split_once('/')
                .filter(|(_, b)| !b.contains('/'))
                .is_some_and(|(a, b)| format!("{}{}", squash(a), squash(b)) == key)
        });
        if let Some(belongs_in) = hit {
            joined_folders.push(JoinedFolder {
                folder: folder.clone(),
                notes: *n,
                belongs_in: belongs_in.clone(),
            });
        }
    }

    let mut placeholder_names: Vec<String> = rels
        .filter(|r| r.starts_with("Notebooks/") && is_generic(file_stem(r)))
        .map(str::to_string)
        .collect();
    placeholder_names.sort();
    FilingReport {
        twin_folders,
        joined_folders,
        placeholder_names,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn vault(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for rel in files {
            let p = dir.path().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "body text long enough").unwrap();
        }
        dir
    }

    fn kinds(h: &[Hint]) -> Vec<HintKind> {
        h.iter().map(|h| h.kind).collect()
    }

    #[test]
    fn a_clean_new_note_has_no_hints() {
        let v = vault(&["Notebooks/Projects/Agent-HQ/Plan.md"]);
        assert!(hints_for_new_note(v.path(), "Notebooks/Projects/Agent-HQ/Roadmap.md").is_empty());
    }

    #[test]
    fn a_note_that_exists_gets_no_hints() {
        let v = vault(&["Notebooks/Inbox/Untitled.md"]);
        assert!(hints_for_new_note(v.path(), "Notebooks/Inbox/Untitled.md").is_empty());
    }

    #[test]
    fn outside_notebooks_is_not_judged() {
        let v = vault(&["Notebooks/Projects/Plan.md"]);
        assert!(hints_for_new_note(v.path(), "_system/Untitled.md").is_empty());
    }

    #[test]
    fn a_folder_spelt_differently_points_at_the_existing_one() {
        let v = vault(&["Notebooks/Projects/Agent-HQ/Plan.md"]);
        let h = hints_for_new_note(v.path(), "Notebooks/Projects/Agent HQ/Roadmap.md");
        assert_eq!(kinds(&h), [HintKind::SimilarFolder]);
        assert_eq!(h[0].suggestion.as_deref(), Some("Projects/Agent-HQ"));
    }

    #[test]
    fn a_deeper_new_folder_keeps_its_tail_in_the_suggestion() {
        let v = vault(&["Notebooks/Projects/Agent-HQ/Plan.md"]);
        let h = hints_for_new_note(v.path(), "Notebooks/Projects/agent hq/Meetings/Sync.md");
        assert_eq!(
            h[0].suggestion.as_deref(),
            Some("Projects/Agent-HQ/Meetings")
        );
    }

    #[test]
    fn two_folders_with_the_slash_dropped_are_named() {
        let v = vault(&["Notebooks/Projects/Chamuka/Plan.md"]);
        let h = hints_for_new_note(v.path(), "Notebooks/ProjectsChamuka/Pitch.md");
        assert_eq!(kinds(&h), [HintKind::JoinedFolder]);
        assert_eq!(h[0].suggestion.as_deref(), Some("Projects/Chamuka"));
    }

    #[test]
    fn a_genuinely_new_folder_is_left_alone() {
        let v = vault(&["Notebooks/Projects/Chamuka/Plan.md"]);
        assert!(hints_for_new_note(v.path(), "Notebooks/Travel/Kampala trip.md").is_empty());
        assert!(hints_for_new_note(v.path(), "Notebooks/Projects/Songe/Study.md").is_empty());
    }

    #[test]
    fn placeholder_names_are_flagged() {
        let v = vault(&["Notebooks/Inbox/a.md"]);
        for name in ["Untitled", "Untitled 3", "New note", "draft"] {
            let h = hints_for_new_note(v.path(), &format!("Notebooks/Inbox/{name}.md"));
            assert_eq!(kinds(&h), [HintKind::GenericName], "{name}");
        }
        let h = hints_for_new_note(v.path(), "Notebooks/Inbox/1794830240864-0-CV Ada.md");
        assert_eq!(kinds(&h), [HintKind::GenericName]);
        assert!(hints_for_new_note(v.path(), "Notebooks/Inbox/Matooke prices.md").is_empty());
    }

    #[test]
    fn a_name_used_elsewhere_names_the_other_note() {
        let v = vault(&["Notebooks/Meetings/Weekly Sync.md"]);
        let h = hints_for_new_note(v.path(), "Notebooks/Inbox/weekly sync.md");
        assert_eq!(kinds(&h), [HintKind::SameNameElsewhere]);
        assert_eq!(
            h[0].suggestion.as_deref(),
            Some("Notebooks/Meetings/Weekly Sync.md")
        );
    }

    #[test]
    fn names_that_repeat_on_purpose_are_not_flagged() {
        let v = vault(&["Notebooks/People/ada/profile.md", "Notebooks/A/Index.md"]);
        assert!(hints_for_new_note(v.path(), "Notebooks/People/ben/profile.md").is_empty());
        assert!(hints_for_new_note(v.path(), "Notebooks/B/index.md").is_empty());
    }

    #[test]
    fn the_audit_groups_twin_and_joined_folders_and_placeholder_names() {
        let rels = [
            "Notebooks/Projects/Agent-HQ/Plan.md",
            "Notebooks/Projects/Agent-HQ/Roadmap.md",
            "Notebooks/Projects/Agent HQ/Notes.md",
            "Notebooks/Projects/Chamuka/Plan.md",
            "Notebooks/ProjectsChamuka/Pitch.md",
            "Notebooks/Inbox/Untitled 2.md",
            "Notebooks/Inbox/Matooke prices.md",
        ];
        let r = audit(rels.iter().copied());
        assert_eq!(r.twin_folders.len(), 1);
        assert_eq!(
            r.twin_folders[0].folders,
            [
                ("Projects/Agent-HQ".to_string(), 2),
                ("Projects/Agent HQ".to_string(), 1)
            ]
        );
        assert_eq!(r.joined_folders.len(), 1);
        assert_eq!(r.joined_folders[0].folder, "ProjectsChamuka");
        assert_eq!(r.joined_folders[0].belongs_in, "Projects/Chamuka");
        assert_eq!(r.placeholder_names, ["Notebooks/Inbox/Untitled 2.md"]);
        assert_eq!(r.total(), 3);
    }

    #[test]
    fn a_tidy_vault_audits_clean() {
        let rels = [
            "Notebooks/Projects/Agent-HQ/Plan.md",
            "Notebooks/Projects/Chamuka/Plan.md",
            "Notebooks/Inbox/Matooke prices.md",
        ];
        assert_eq!(audit(rels.iter().copied()).total(), 0);
    }
}
