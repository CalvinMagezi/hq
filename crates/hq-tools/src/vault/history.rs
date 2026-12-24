//! `note_history`: the last versions of a vault note, who wrote each, and what each one changed.
//!
//! Reads `hq_db::note_versions`, which the write paths fill in beside provenance. It shows and
//! decides nothing about trust (`note_provenance` does). The text of an old version may hold
//! something that was since taken out of the note, so the answer is marked untrusted-source in
//! the traits table and left to full keys.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::note_versions::{self, Diff, Version};
use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::sync::Arc;

use super::validate_path_in_vault;
use hq_tool_api::registry::HqTool;

/// Versions listed when the caller names no limit.
const DEFAULT_LIMIT: usize = 20;
/// Bytes of one version's text returned on request, so the reply fits the gateway.
const MAX_TEXT_BYTES: usize = 12_000;

pub struct NoteHistoryTool {
    vault: Arc<VaultClient>,
    db: Arc<Database>,
}

impl NoteHistoryTool {
    pub fn new(vault: Arc<VaultClient>, db: Arc<Database>) -> Self {
        Self { vault, db }
    }
}

fn who(v: &Version) -> Value {
    json!({
        "id": v.id,
        "content_hash": v.content_hash,
        "at": v.at,
        "actor": v.actor,
        "source_kind": v.source_kind,
        "session_id": v.session_id,
        "task_id": v.task_id,
        "trace_id": v.trace_id,
        "size_bytes": v.size_bytes,
        "has_text": v.has_text,
    })
}

fn diff_json(d: &Diff) -> Value {
    json!({ "added": d.added, "removed": d.removed, "text": d.text, "clipped": d.clipped })
}

/// `text` cut to `limit` bytes on a character boundary.
fn clip(text: &str, limit: usize) -> (String, bool) {
    if text.len() <= limit {
        return (text.to_string(), false);
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

#[async_trait]
impl HqTool for NoteHistoryTool {
    fn name(&self) -> &str {
        "note_history"
    }

    fn description(&self) -> &str {
        "The last versions of a vault note (up to 20, 90 days), newest first: who wrote each, when, \
         the trace of the call, and lines added and removed against the version before. Pass \
         `version` (an id or the start of a hash) for that version's diff, and `text: true` for its \
         text. To put one back, read its text and write it with `vault_write_note` and the `if_hash` \
         from `vault_read`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Vault-relative note path." },
                "version": { "type": "string", "description": "A version id or the start of its content_hash, for its diff." },
                "text": { "type": "boolean", "description": "With `version`: also return that version's text (cut at 12,000 bytes)." },
                "limit": { "type": "integer", "description": "Versions to list (default 20)." }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        validate_path_in_vault(self.vault.vault_path(), &path)?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_LIMIT, |n| (n as usize).clamp(1, 50));
        let reference = args
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        let want_text = args.get("text").and_then(Value::as_bool).unwrap_or(false);
        let on_disk = crate::provenance::note_hash(self.vault.vault_path(), &path);

        let db_path = path.clone();
        let out = self.db.with_conn(move |c| -> Result<Value> {
            if let Some(reference) = reference {
                let Some(version) = note_versions::find(c, &db_path, &reference)? else {
                    anyhow::bail!(
                        "no kept version of {db_path} matches `{reference}`. Call note_history \
                         with the path alone to list them."
                    );
                };
                let previous = note_versions::before(c, &version)?;
                let newer = note_versions::text_of(c, version.id)?;
                let older = match &previous {
                    Some(p) => note_versions::text_of(c, p.id)?,
                    None => Some(String::new()),
                };
                let diff = match (&older, &newer) {
                    (Some(o), Some(n)) => Some(diff_json(&note_versions::diff(o, n))),
                    _ => None,
                };
                let mut out = json!({
                    "path": db_path,
                    "version": who(&version),
                    "is_current": version.content_hash == on_disk,
                    "previous": previous.as_ref().map(who),
                    "first_kept": previous.is_none(),
                    "diff": diff,
                });
                if diff.is_none() {
                    out["diff_note"] = json!(
                        "This version or the one before it was over 64 KB or has aged out, so \
                         there is no text to compare."
                    );
                }
                if want_text {
                    match newer {
                        Some(text) => {
                            let (text, clipped) = clip(&text, MAX_TEXT_BYTES);
                            out["text"] = json!(text);
                            out["text_clipped"] = json!(clipped);
                        }
                        None => out["text"] = Value::Null,
                    }
                }
                return Ok(out);
            }

            let versions = note_versions::list(c, &db_path, limit + 1)?;
            let mut listed = Vec::new();
            for (i, v) in versions.iter().take(limit).enumerate() {
                let mut row = who(v);
                row["is_current"] = json!(v.content_hash == on_disk);
                // Against the version just before it, when both texts are kept.
                if let Some(prev) = versions.get(i + 1) {
                    let pair = (
                        note_versions::text_of(c, prev.id)?,
                        note_versions::text_of(c, v.id)?,
                    );
                    if let (Some(older), Some(newer)) = pair {
                        let d = note_versions::diff(&older, &newer);
                        row["lines_added"] = json!(d.added);
                        row["lines_removed"] = json!(d.removed);
                    }
                }
                listed.push(row);
            }
            Ok(json!({
                "path": db_path,
                "exists": on_disk != "none",
                "count": listed.len(),
                "versions": listed,
            }))
        })?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
