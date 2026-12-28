//! The `authors` action: give a note back the writer it lost when the old auto-tagger added
//! `tags` to it. The tagger wrote straight to the file, so the text it left has no writer on
//! record. A writer is given back only where the last version somebody known wrote turns into
//! today's note by exactly the change the tagger made. The record changes, never the note.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use hq_core::frontmatter_utils::split_frontmatter;
use hq_db::provenance::{self, Attribution, SourceKind, UNKNOWN};
use hq_db::{note_versions, vault_bulk as plans};
use serde_json::{Value, json};

use super::{Action, Fence, HASH_CHARS, Item, MAX_ITEMS, SHOWN, VaultBulkTool, plan_hash};

/// Kept versions of a note looked through for its last known writer.
const LOOKED_AT: usize = 20;

/// Who the note as it stands was proven to be written by.
pub(super) struct Proof {
    actor: String,
    kind: SourceKind,
    session: Option<String>,
    task: Option<String>,
}

/// One YAML value as the tagger wrote it: plain when nothing in it means something to YAML.
fn yaml_word(word: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
    if word.starts_with(char::is_alphabetic) && word.chars().all(plain) {
        word.to_string()
    } else {
        Value::from(word).to_string()
    }
}

/// Whether `new` is what the tagger made of `old`: the same text with a `tags` list (and at most a
/// `category`) added where there was none. Rebuilt the way it wrote it and compared byte for byte.
fn is_tagging_of(old: &str, new: &str) -> bool {
    let front = hq_db::note_index::meta::parse_front_matter(split_frontmatter(new.trim_start()).0);
    let Some(tags) = front.get("tags").and_then(|t| t.as_sequence()) else {
        return false;
    };
    let Some(tags) = tags.iter().map(|t| t.as_str()).collect::<Option<Vec<_>>>() else {
        return false;
    };
    if tags.is_empty() {
        return false;
    }
    let content = old.trim_start();
    let (old_front, body) = split_frontmatter(content);
    let category = front
        .get("category")
        .and_then(|c| c.as_str())
        .filter(|_| !old_front.is_some_and(|f| f.lines().any(|l| l.starts_with("category:"))));
    let list: Vec<String> = tags
        .iter()
        .map(|t| format!("  - {}", yaml_word(t)))
        .collect();
    let tagged = |category: Option<&str>| {
        let line = category.map(|c| format!("category: {}\n", yaml_word(c)));
        let block = format!("{}tags:\n{}", line.unwrap_or_default(), list.join("\n"));
        match old_front {
            Some(f) if f.contains("tags: []") => {
                Some(format!("---\n{}---\n{body}", f.replace("tags: []", &block)))
            }
            Some(f) if !f.contains("tags:") => Some(format!("---\n{f}{block}\n---\n{body}")),
            Some(_) => None,
            None => Some(format!("---\n{block}\n---\n\n{content}")),
        }
    };
    tagged(category).as_deref() == Some(new)
}

/// The writer the note at `path`, holding `raw`, should carry, when a kept version proves it.
pub(super) fn proven(conn: &rusqlite::Connection, path: &str, raw: &str) -> Result<Option<Proof>> {
    if provenance::settled(conn, path, &hq_db::search::content_hash(raw))? {
        return Ok(None);
    }
    for version in note_versions::list(conn, path, LOOKED_AT)? {
        if version.actor == UNKNOWN && version.source_kind == UNKNOWN {
            continue;
        }
        // The newest version somebody known wrote decides: an older one is not the same text.
        let Some(old) = note_versions::text_of(conn, version.id)? else {
            return Ok(None);
        };
        return Ok(is_tagging_of(&old, raw).then(|| Proof {
            kind: SourceKind::parse(&version.source_kind).unwrap_or(SourceKind::Unknown),
            actor: version.actor,
            session: version.session_id,
            task: version.task_id,
        }));
    }
    Ok(None)
}

impl VaultBulkTool {
    /// Every note under `Notebooks/`, where the tagger worked.
    fn all_notes(&self) -> Vec<String> {
        let root = self.vault.vault_path();
        let mut pending: Vec<PathBuf> = vec![root.join("Notebooks")];
        let mut found = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file()
                    && name.ends_with(".md")
                    && let Ok(rel) = entry.path().strip_prefix(root)
                {
                    found.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }

    pub(super) fn preview_authors(&self, args: &Value, actor: &str) -> Result<Value> {
        let fence = Fence::of(args);
        let mut paths = super::strings(args, "paths");
        if paths.is_empty() {
            paths = self.all_notes();
        }
        let root = self.vault.vault_path();
        let (mut items, mut listed, mut more) = (Vec::new(), Vec::new(), 0usize);
        let mut by_writer: BTreeMap<String, usize> = BTreeMap::new();
        for path in paths {
            if fence.refusal(&path).is_some() {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(root.join(&path)) else {
                continue;
            };
            let Some(proof) = self.db.with_conn(|c| proven(c, &path, &raw))? else {
                continue;
            };
            if items.len() == MAX_ITEMS {
                more += 1;
                continue;
            }
            *by_writer.entry(proof.actor.clone()).or_default() += 1;
            if listed.len() < SHOWN {
                listed.push(json!(format!("{path} <- {}", proof.actor)));
            }
            items.push(Item {
                hash: hq_db::search::content_hash(&raw),
                path,
                to: None,
                add: None,
            });
        }
        if items.is_empty() {
            return Ok(json!({
                "action": Action::Authors.as_str(),
                "count": 0,
                "next": "No note has a writer that a kept version can prove.",
            }));
        }
        let hash = plan_hash(Action::Authors, actor, "{}", &items);
        let id = format!("vb-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        debug_assert_eq!(hash.len(), HASH_CHARS);
        let items_json = serde_json::to_string(&items)?;
        self.db.with_conn(|c| {
            plans::insert_plan(
                c,
                &id,
                Action::Authors.as_str(),
                actor,
                "{}",
                &hash,
                &items_json,
            )
        })?;
        Ok(json!({
            "plan_id": id,
            "plan_hash": hash,
            "action": Action::Authors.as_str(),
            "count": items.len(),
            "more_after_this_batch": more,
            "by_writer": by_writer,
            "notes": listed,
            "next": "Nothing changed yet. Call step=apply with plan_id, plan_hash and action=authors. No note's text changes.",
        }))
    }

    /// Puts the proven writer on the record. Returns whether a row for this text was already
    /// there with no writer, which is what undo has to put back.
    pub(super) fn give_back(&self, path: &str) -> Result<&'static str> {
        let raw = std::fs::read_to_string(self.vault.vault_path().join(path))?;
        let hash = hq_db::search::content_hash(&raw);
        self.db.with_conn(|c| {
            let proof = proven(c, path, &raw)?
                .ok_or_else(|| anyhow!("its writer can no longer be proven"))?;
            let existed = provenance::current(c, path, &hash)?.is_some();
            let who = Attribution {
                actor_id: Some(&proof.actor),
                source_kind: Some(proof.kind),
                session_id: proof.session.as_deref(),
                task_id: proof.task.as_deref(),
            };
            provenance::record(c, path, &hash, &who)?;
            Ok(if existed { "unknown" } else { "no record" })
        })
    }

    pub(super) fn take_back(&self, path: &str, hash: &str, before: &str) -> Result<()> {
        self.db
            .with_conn(|c| provenance::unrecord(c, path, hash, before == "unknown"))
    }
}
