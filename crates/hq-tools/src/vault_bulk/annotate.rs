//! The `annotate` action: add a summary, the questions a note answers and a status line to many
//! notes at once. It only adds what a note does not have, never changes what is there, and reads
//! the drafts from notes in the vault, so the owner can read them before saying yes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use hq_core::frontmatter_utils::split_frontmatter;
use hq_db::note_index::meta::parse_front_matter;
use hq_db::sections::state::{self, StateKind};
use hq_db::{ledger, vault_bulk as plans};
use hq_vault::rel_path::RelPath;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Action, Fence, IF_HASH_ARG, Item, MAX_ITEMS, SHOWN, VaultBulkTool, plan_hash};
use crate::provenance;

/// Notes a `preview` with no drafts names as the ones to write drafts for.
const WANTED: usize = 150;
const SUMMARY_CHARS: usize = 240;
const ANSWER_CHARS: usize = 160;
const STATUS_CHARS: usize = 160;
const ANSWERS: usize = 5;

/// What one note gains.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Addition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    answers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<String>,
}

/// One entry of a ```yaml block in a draft note.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    path: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    answers: Vec<String>,
    #[serde(default)]
    status: Option<String>,
}

fn drafts_in(text: &str) -> Result<Vec<Draft>> {
    let (mut found, mut block) = (Vec::new(), None::<String>);
    for line in text.lines() {
        match &mut block {
            None if line.trim() == "```yaml" => block = Some(String::new()),
            None => {}
            Some(yaml) if line.trim() == "```" => {
                found.extend(serde_yaml::from_str::<Vec<Draft>>(yaml)?);
                block = None;
            }
            Some(yaml) => {
                yaml.push_str(line);
                yaml.push('\n');
            }
        }
    }
    if block.is_some() {
        bail!("a ```yaml block is not closed");
    }
    Ok(found)
}

/// Which of the three a note has none of: summary, answers, status.
fn lacks(raw: &str) -> (bool, bool, bool) {
    let (front, body) = split_frontmatter(raw.trim_start());
    let front = parse_front_matter(front);
    let answered =
        front.contains_key("answers") || body.to_lowercase().contains("answers these questions");
    let stated = front.contains_key("status")
        || state::parse(raw)
            .iter()
            .any(|l| l.kind == StateKind::Status);
    (!front.contains_key("summary"), !answered, !stated)
}

/// `line` when it is one line no longer than `most`.
fn one_line(line: &str, most: usize) -> Result<String> {
    let line = line.trim();
    if line.is_empty() || line.contains(['\n', '\r']) || line.chars().count() > most {
        bail!("a line must be one line of at most {most} characters");
    }
    Ok(line.to_string())
}

/// Whether a status ends with the day it was true on, as `(2026-01-31)`.
fn dated(status: &str) -> bool {
    status
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once('('))
        .is_some_and(|(_, day)| {
            day.len() == 10
                && day.char_indices().all(|(i, c)| match i {
                    4 | 7 => c == '-',
                    _ => c.is_ascii_digit(),
                })
        })
}

/// What of `draft` the note holding `raw` gains: only the kinds it has none of.
fn fitted(draft: &Draft, raw: &str) -> Result<Addition> {
    let (summary, answers, status) = lacks(raw);
    let mut add = Addition::default();
    if let Some(line) = draft.summary.as_deref().filter(|_| summary) {
        add.summary = Some(one_line(line, SUMMARY_CHARS)?);
    }
    if answers {
        if draft.answers.len() > ANSWERS {
            bail!("at most {ANSWERS} answers");
        }
        for line in &draft.answers {
            add.answers.push(one_line(line, ANSWER_CHARS)?);
        }
    }
    if let Some(line) = draft.status.as_deref().filter(|_| status) {
        let line = one_line(line, STATUS_CHARS)?;
        if !dated(&line) {
            bail!("a status ends with the day it was true on, as (2026-01-31)");
        }
        add.status = Some(line);
    }
    Ok(add)
}

/// `raw` with the summary and answers added at the end of its front matter, or in a new block
/// above it. Every byte that was there stays.
fn with_keys(raw: &str, add: &Addition) -> Result<String> {
    let mut keys = serde_yaml::Mapping::new();
    if let Some(summary) = &add.summary {
        keys.insert("summary".into(), summary.as_str().into());
    }
    if !add.answers.is_empty() {
        keys.insert("answers".into(), serde_yaml::to_value(&add.answers)?);
    }
    if keys.is_empty() {
        return Ok(raw.to_string());
    }
    let block = serde_yaml::to_string(&keys)?;
    let Some(front) = split_frontmatter(raw).0 else {
        return Ok(format!("---\n{block}---\n\n{raw}"));
    };
    let close = raw
        .strip_prefix("---")
        .and_then(|rest| rest.find("\n---"))
        .context("its front matter has no end")?;
    let at = "---".len() + close + 1;
    let new = format!("{}{block}{}", &raw[..at], &raw[at..]);
    // Front matter written in another shape could swallow the new lines: it must read back as
    // what it was plus them.
    let mut meant: serde_yaml::Mapping = serde_yaml::from_str(front)?;
    meant.extend(keys);
    let read: serde_yaml::Mapping =
        serde_yaml::from_str(split_frontmatter(&new).0.unwrap_or_default())?;
    if read != meant {
        bail!("its front matter cannot take more lines");
    }
    Ok(new)
}

/// `raw` with a status line under its first heading, or at the top of the body.
fn with_status(raw: &str, status: &str) -> String {
    let body = split_frontmatter(raw).1;
    let head = raw.len() - body.len();
    let mut at = head;
    let mut fenced = false;
    for line in body.split_inclusive('\n') {
        at += line.len();
        if line.starts_with("```") {
            fenced = !fenced;
        } else if !fenced && line.starts_with("# ") {
            let gap = if line.ends_with('\n') { "" } else { "\n" };
            return format!("{}{gap}\nStatus: {status}\n{}", &raw[..at], &raw[at..]);
        }
    }
    format!("{}Status: {status}\n\n{}", &raw[..head], &raw[head..])
}

impl VaultBulkTool {
    /// Notes still lacking a summary or answers: the most opened first, then the newest.
    fn wanted(&self, fence: Fence) -> Result<Value> {
        let root = self.vault.vault_path();
        let fits = |path: &str| {
            path.starts_with("Notebooks/")
                && path.ends_with(".md")
                && !path.starts_with("Notebooks/Archive/")
                && fence.refusal(path).is_none()
                && std::fs::read_to_string(root.join(path)).is_ok_and(|raw| {
                    let (summary, answers, _) = lacks(&raw);
                    summary || answers
                })
        };
        let opened = self
            .db
            .with_conn(|c| ledger::most_opened_notes(c, WANTED * 4))?;
        let mut seen = HashSet::new();
        let mut notes: Vec<String> = opened
            .into_iter()
            .filter(|p| seen.insert(p.clone()) && fits(p))
            .take(WANTED)
            .collect();
        let opened = notes.len();
        let mut newest: BTreeSet<(std::time::SystemTime, String)> = BTreeSet::new();
        let mut pending: Vec<PathBuf> = vec![root.join("Notebooks")];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if name.starts_with('.') || name.starts_with('_') {
                    continue;
                }
                if meta.is_dir() {
                    pending.push(entry.path());
                } else if let Ok(rel) = entry.path().strip_prefix(root) {
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    let at = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    newest.insert((at, rel));
                }
            }
        }
        for (_, path) in newest.into_iter().rev() {
            if notes.len() >= WANTED {
                break;
            }
            if !seen.contains(&path) && fits(&path) {
                notes.push(path);
            }
        }
        Ok(json!({
            "action": Action::Annotate.as_str(),
            "count": notes.len(),
            "opened_before": opened,
            "wanted": notes,
            "next": "Nothing changed. Write drafts as ```yaml lists of {path, summary, answers, status} in vault notes, then preview again with from=[those notes].",
        }))
    }

    pub(super) fn preview_annotate(&self, args: &Value, actor: &str) -> Result<Value> {
        let fence = Fence::of(args);
        let from = super::strings(args, "from");
        if from.is_empty() {
            return self.wanted(fence);
        }
        let root = self.vault.vault_path();
        let (mut items, mut skipped, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
        let mut gains: HashMap<&str, usize> = HashMap::new();
        for source in from {
            let source = RelPath::parse(&source)?.normalized();
            if fence.refusal(&source).is_some() {
                bail!("{source} is not yours to read here");
            }
            let text = std::fs::read_to_string(root.join(&source))
                .with_context(|| format!("reading {source}"))?;
            for draft in drafts_in(&text).with_context(|| format!("in {source}"))? {
                let path = RelPath::parse(&draft.path)?.normalized();
                let mut skip = |why: String| skipped.push(format!("{path}: {why}"));
                if !path.starts_with("Notebooks/") || !path.ends_with(".md") {
                    skip("not a note under Notebooks/".to_string());
                    continue;
                }
                if let Some(why) = fence.refusal(&path) {
                    skip(why.to_string());
                    continue;
                }
                if let Err(e) = crate::write_policy::validate_write_path(root, &path) {
                    skip(e.to_string());
                    continue;
                }
                let Ok(raw) = std::fs::read_to_string(root.join(&path)) else {
                    skip("no such note".to_string());
                    continue;
                };
                if !seen.insert(path.clone()) {
                    skip("drafted twice".to_string());
                    continue;
                }
                let add = match fitted(&draft, &raw) {
                    Ok(add) => add,
                    Err(e) => {
                        skip(e.to_string());
                        continue;
                    }
                };
                if add.summary.is_none() && add.answers.is_empty() && add.status.is_none() {
                    skip("has these already".to_string());
                    continue;
                }
                for (kind, gained) in [
                    ("summary", add.summary.is_some()),
                    ("answers", !add.answers.is_empty()),
                    ("status", add.status.is_some()),
                ] {
                    *gains.entry(kind).or_default() += usize::from(gained);
                }
                items.push(Item {
                    hash: hq_db::search::content_hash(&raw),
                    path,
                    to: None,
                    add: Some(add),
                });
            }
        }
        if items.is_empty() {
            bail!(
                "nothing to add{}",
                skipped
                    .first()
                    .map(|s| format!(" (for example {s})"))
                    .unwrap_or_default()
            );
        }
        if items.len() > MAX_ITEMS {
            bail!("that is more than {MAX_ITEMS} notes; run it in parts");
        }
        let hash = plan_hash(Action::Annotate, actor, "{}", &items);
        let id = format!("vb-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let items_json = serde_json::to_string(&items)?;
        self.db.with_conn(|c| {
            plans::insert_plan(
                c,
                &id,
                Action::Annotate.as_str(),
                actor,
                "{}",
                &hash,
                &items_json,
            )
        })?;
        let listed: Vec<&str> = items.iter().take(SHOWN).map(|i| i.path.as_str()).collect();
        skipped.truncate(SHOWN);
        Ok(json!({
            "plan_id": id,
            "plan_hash": hash,
            "action": Action::Annotate.as_str(),
            "count": items.len(),
            "adds": gains,
            "notes": listed,
            "skipped": skipped,
            "next": "Nothing changed yet. Call step=apply with plan_id, plan_hash and action=annotate. Only the drafted lines are added.",
        }))
    }

    /// Adds the lines to the note, under its lock and only if it is as it was at preview.
    /// Returns the text it had.
    pub(super) fn annotate_note(
        &self,
        path: &str,
        expect: &str,
        add: &Addition,
        args: &Value,
    ) -> Result<String> {
        let mut guarded = args.clone();
        guarded[IF_HASH_ARG] = json!(expect);
        let root = self.vault.vault_path();
        provenance::locked_tool_write(Some(&self.db), root, path, &guarded, || {
            let file = root.join(path);
            let before = std::fs::read_to_string(&file)?;
            let mut new = with_keys(&before, add)?;
            if let Some(status) = &add.status {
                new = with_status(&new, status);
            }
            hq_core::fs_atomic::write_atomic(&file, new.as_bytes())?;
            Ok(before)
        })
    }
}
