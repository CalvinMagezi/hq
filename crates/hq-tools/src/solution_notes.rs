//! Solution notes: what finished work leaves behind.
//!
//! When HQ or a helper works something out that would otherwise have to be worked out again, it
//! is kept as a note in a `Solutions` folder. HQ's post-session review writes them for its own
//! work, `report_done` for a helper's. One note per problem: a second solve adds to the first, and
//! only a few new notes are made a day. The next time finds them by the questions they answer: the
//! owner's chat through the vault lookup, a helper through [`pointers`] in its first prompt.
//!
//! A note here is recorded as an agent's writing, so it is never read as the owner's own words.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Result;
use hq_core::redact::redact_secrets;
use hq_core::types::Note;
use hq_db::Database;
use hq_db::provenance::{Attribution, SourceKind};
use hq_vault::VaultClient;
use regex::Regex;
use serde_yaml::Value as Yaml;

/// The folder name, under `Notebooks/` or under one project's folder.
pub const FOLDER: &str = "Solutions";
const PROJECTS: &str = "Notebooks/Projects";
const NEW_PER_DAY: usize = 3;
/// Times one note takes something new in a day.
const UPDATES_PER_DAY: usize = 2;
const MAX_ENTRY_CHARS: usize = 6_000;
const MAX_NOTE_CHARS: usize = 16_000;
const MAX_TITLE_CHARS: usize = 80;
const MAX_LINE_CHARS: usize = 200;
const MAX_ANSWERS: usize = 6;
const POINTERS: usize = 3;

static OVERRIDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(hq_core::sensitive::INSTRUCTION_OVERRIDE_PATTERN).expect("static pattern")
});
static OPAQUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[A-Za-z0-9+/=_-]{161,}").expect("static pattern"));

/// What was worked out.
#[derive(Debug, Clone, Default)]
pub struct Solution {
    /// The problem, in the words someone would have it in.
    pub title: String,
    pub summary: String,
    /// Markdown: what was wrong, what worked, what to watch for.
    pub content: String,
    /// How someone would ask about it next time.
    pub answers: Vec<String>,
    /// A project folder name, when the work belongs to one.
    pub area: Option<String>,
    /// A solution note already on file that this adds to.
    pub path: Option<String>,
}

/// Who is writing, for the note's provenance and its first line.
#[derive(Debug, Clone, Copy)]
pub struct Writer<'a> {
    pub actor: &'a str,
    pub session_id: Option<&'a str>,
    pub task_id: Option<&'a str>,
    /// Who worked it out, as the note says it: "HQ from its own work".
    pub said_by: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub path: String,
    pub title: String,
    pub created: bool,
    /// How many times this problem has now been written up.
    pub times: u64,
}

/// A solution note already in the vault.
#[derive(Debug, Clone)]
pub struct OnFile {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub answers: Vec<String>,
    pub times: u64,
    pub created: String,
    pub updated: String,
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn folders(vault: &Path) -> Vec<String> {
    let mut out = vec![format!("Notebooks/{FOLDER}")];
    out.extend(projects(vault).map(|p| format!("{PROJECTS}/{p}/{FOLDER}")));
    out
}

fn projects(vault: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(vault.join(PROJECTS))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
}

fn text(front: &std::collections::HashMap<String, Yaml>, key: &str) -> String {
    front
        .get(key)
        .and_then(Yaml::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The solution notes, the most recently written first.
pub fn on_file(vault: &Path) -> Vec<OnFile> {
    let Ok(client) = VaultClient::new(vault.to_path_buf()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for folder in folders(vault) {
        let Ok(entries) = std::fs::read_dir(vault.join(&folder)) else {
            continue;
        };
        for name in entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
        {
            if !name.ends_with(".md") {
                continue;
            }
            let path = format!("{folder}/{name}");
            let Ok(note) = client.read_note(&path) else {
                continue;
            };
            let front = &note.frontmatter;
            let title = match text(front, "title") {
                t if t.is_empty() => name.trim_end_matches(".md").to_string(),
                t => t,
            };
            out.push(OnFile {
                title,
                summary: text(front, "summary"),
                answers: front
                    .get("answers")
                    .and_then(Yaml::as_sequence)
                    .map(|a| {
                        a.iter()
                            .filter_map(Yaml::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                times: front.get("times").and_then(Yaml::as_u64).unwrap_or(1),
                created: text(front, "created"),
                updated: text(front, "updated"),
                path,
            });
        }
    }
    out.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.path.cmp(&b.path)));
    out
}

/// The words that say what a text is about, shortened so "fails" meets "failing".
fn words(text: &str) -> HashSet<String> {
    const COMMON: &[&str] = &[
        "the", "and", "for", "from", "with", "that", "this", "not", "does", "how", "why", "what",
        "when", "was", "are", "has", "have", "can", "its", "into", "after", "before", "fix", "add",
        "make", "get", "set", "new", "work", "task", "use", "all", "one", "our", "did", "should",
        "find", "out", "keep",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3 && !COMMON.contains(&w.as_str()))
        .map(|w| {
            let stem = ["ing", "ed", "es", "s"]
                .iter()
                .find_map(|end| w.strip_suffix(end).filter(|s| s.chars().count() >= 3))
                .unwrap_or(&w);
            stem.chars().take(6).collect()
        })
        .collect()
}

/// How many of `asked` are in `about`; a longer form of a word counts ("resett", "reset").
fn shared(asked: &HashSet<String>, about: &HashSet<String>) -> usize {
    asked
        .iter()
        .filter(|a| {
            about.iter().any(|b| {
                *a == b || (a.len().min(b.len()) >= 4 && (a.starts_with(b) || b.starts_with(*a)))
            })
        })
        .count()
}

/// The notes on file that look like they are about `text`, best first.
pub fn matching(vault: &Path, text: &str, limit: usize) -> Vec<OnFile> {
    let asked = words(text);
    let mut scored: Vec<(usize, OnFile)> = on_file(vault)
        .into_iter()
        .filter_map(|n| {
            let about = words(&format!(
                "{} {} {}",
                n.title,
                n.summary,
                n.answers.join(" ")
            ));
            let hits = shared(&asked, &about);
            (hits >= 3 || (hits == 2 && asked.len() <= 4)).then_some((hits, n))
        })
        .collect();
    scored.sort_by_key(|(hits, _)| std::cmp::Reverse(*hits));
    scored.into_iter().take(limit).map(|(_, n)| n).collect()
}

/// The block a helper's first prompt carries when its work has been solved before, and the paths
/// it names.
pub fn pointers(vault: &Path, about: &str) -> Option<(String, Vec<String>)> {
    let found = matching(vault, about, POINTERS);
    if found.is_empty() {
        return None;
    }
    let mut block = "Something like this was worked out before. Read what fits (`context_read`) \
                     before working it out again, and check it still holds:"
        .to_string();
    for n in &found {
        block.push_str(&format!("\n- `{}`: {}", n.path, n.title));
    }
    Some((block, found.into_iter().map(|n| n.path).collect()))
}

fn line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

fn file_name(title: &str) -> String {
    let kept: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    line(&kept, MAX_TITLE_CHARS)
        .trim_matches(['.', ' '])
        .to_string()
}

/// Where a new note goes: the project's own folder when `area` names one that exists.
fn folder_for(vault: &Path, area: Option<&str>) -> String {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    area.map(plain)
        .filter(|a| !a.is_empty())
        .and_then(|a| projects(vault).find(|p| plain(p) == a))
        .map_or_else(
            || format!("Notebooks/{FOLDER}"),
            |p| format!("{PROJECTS}/{p}/{FOLDER}"),
        )
}

/// The note `solution` adds to: the one it names, one with its title, or one about the same words.
fn existing(notes: &[OnFile], solution: &Solution, name: &str) -> Option<OnFile> {
    let named = solution.path.as_deref();
    let title = words(name);
    notes
        .iter()
        .find(|n| named == Some(n.path.as_str()))
        .or_else(|| {
            let file = format!("/{name}.md").to_lowercase();
            notes
                .iter()
                .find(|n| n.path.to_lowercase().ends_with(&file))
        })
        .or_else(|| {
            notes.iter().find(|n| {
                let other = words(&n.title);
                let hits = shared(&title, &other);
                hits >= 3 && hits * 5 >= title.len().max(other.len()) * 4
            })
        })
        .cloned()
}

/// Keeps `solution`. `None` when there is nothing to keep: too little said, a repeat, the day's
/// limit, or text that must not be stored.
pub fn save(
    db: Option<&Database>,
    vault: &Path,
    solution: &Solution,
    writer: &Writer<'_>,
) -> Result<Option<Saved>> {
    let clean = |s: &str| redact_secrets(s.trim());
    let title = line(&clean(&solution.title), MAX_TITLE_CHARS);
    let name = file_name(&title);
    let entry: String = clean(&solution.content)
        .chars()
        .take(MAX_ENTRY_CHARS)
        .collect();
    let entry = hq_core::frontmatter_utils::strip_frontmatter(&entry).trim();
    let summary = line(&clean(&solution.summary), MAX_LINE_CHARS);
    let answers: Vec<String> = solution
        .answers
        .iter()
        .map(|a| line(&clean(a), MAX_LINE_CHARS))
        .filter(|a| !a.is_empty())
        .take(MAX_ANSWERS)
        .collect();
    let all = format!("{title}\n{summary}\n{}\n{entry}", answers.join("\n"));
    if name.is_empty() || entry.len() < 40 || OVERRIDE.is_match(&all) || OPAQUE.is_match(&all) {
        return Ok(None);
    }

    let client = VaultClient::new(vault.to_path_buf())?;
    let notes = on_file(vault);
    let day = today();
    let old = existing(&notes, solution, &name);
    let path = match &old {
        Some(n) => n.path.clone(),
        None if notes.iter().filter(|n| n.created == day).count() >= NEW_PER_DAY => {
            return Ok(None);
        }
        None => format!("{}/{name}.md", folder_for(vault, solution.area.as_deref())),
    };
    let held = hq_vault::note_lock::lock_note(&path);
    let by = match writer.task_id {
        Some(task) => format!("{} (task {task})", writer.said_by),
        None => writer.said_by.to_string(),
    };
    let origin = format!("> Written by {by} on {day}. Check it before relying on it.");

    let mut note = if old.is_some() {
        let note = client.read_note(&path)?;
        let updates_today = note.content.matches(&format!("## Update {day}")).count();
        if note.content.contains(entry)
            || updates_today >= UPDATES_PER_DAY
            || note.content.len() + entry.len() > MAX_NOTE_CHARS
        {
            return Ok(None);
        }
        let mut note = note;
        note.content = format!(
            "{}\n\n## Update {day}\n\n{origin}\n\n{entry}\n",
            note.content.trim_end()
        );
        note
    } else {
        let mut note = blank(&path, &title);
        note.content = format!("{origin}\n\n{entry}\n");
        note.frontmatter
            .insert("title".into(), Yaml::from(title.clone()));
        note.frontmatter
            .insert("type".into(), Yaml::from("solution"));
        note.frontmatter
            .insert("status".into(), Yaml::from("current"));
        note.frontmatter
            .insert("created".into(), Yaml::from(day.clone()));
        note
    };
    let times = old.as_ref().map_or(1, |n| n.times + 1);
    let mut asked = old.as_ref().map(|n| n.answers.clone()).unwrap_or_default();
    for a in answers {
        if asked.len() < MAX_ANSWERS && !asked.contains(&a) {
            asked.push(a);
        }
    }
    let front = &mut note.frontmatter;
    front.insert("updated".into(), Yaml::from(day));
    front.insert("times".into(), Yaml::from(times));
    if !summary.is_empty() {
        front.insert("summary".into(), Yaml::from(summary));
    }
    if !asked.is_empty() {
        front.insert(
            "answers".into(),
            Yaml::Sequence(asked.into_iter().map(Yaml::from).collect()),
        );
    }
    client.write_note(&path, &note)?;
    if let Some(db) = db {
        record(db, vault, &path, writer);
    }
    drop(held);
    Ok(Some(Saved {
        title: old.map_or(title, |n| n.title),
        created: times == 1,
        times,
        path,
    }))
}

fn blank(path: &str, title: &str) -> Note {
    Note {
        title: title.to_string(),
        content: String::new(),
        path: path.to_string(),
        frontmatter: Default::default(),
        note_type: None,
        tags: Vec::new(),
        pinned: false,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at: chrono::Utc::now(),
    }
}

/// Says who wrote the note, lists the change, keeps the version and puts it into search. A failure
/// is logged: the note is already on disk.
fn record(db: &Database, vault: &Path, rel: &str, writer: &Writer<'_>) {
    let abs: PathBuf = vault.join(rel);
    let Ok(raw) = std::fs::read_to_string(abs) else {
        return;
    };
    let hash = hq_db::search::content_hash(&raw);
    let who = Attribution {
        actor_id: Some(writer.actor),
        source_kind: Some(SourceKind::Agent),
        session_id: writer.session_id,
        task_id: writer.task_id,
    };
    let done = db.with_conn(|c| {
        hq_db::provenance::record(c, rel, &hash, &who)?;
        hq_db::provenance::clear_deleted(c, rel)?;
        hq_db::note_changes::record(
            c,
            hq_db::note_changes::Kind::Written,
            &hq_db::note_changes::New {
                path: rel,
                actor: Some(writer.actor),
                hash: Some(&hash),
                reason: Some("kept how a problem was solved"),
                ..Default::default()
            },
        )?;
        hq_db::note_versions::record(c, rel, &raw, &who, None)?;
        hq_db::search::reconcile_path(c, vault, rel)?;
        if let Some(task) = writer.task_id {
            // A task at its link limit just does not get another.
            let _ = hq_db::tasks::add_task_link(
                c,
                task,
                hq_db::tasks::LINK_VAULT_NOTE,
                rel,
                "how it was solved",
                Some(hq_db::tasks::DIRECTION_PRODUCED),
                writer.actor,
            );
        }
        Ok(())
    });
    if let Err(e) = done {
        tracing::warn!(path = rel, error = %e, "solution note: could not record the write");
    }
}

#[cfg(test)]
mod tests;
