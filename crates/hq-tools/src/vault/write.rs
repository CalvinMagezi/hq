//! Vault write tools: writing notes, appending, and patching sections.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::sync::Arc;

use super::validate_write_path;
use hq_tool_api::registry::HqTool;
use hq_vault::known::NoteIndex;

/// Links in `text`, written into the note at `path`, that reach no note or fit several. The tools
/// attach these to their result so the writer can fix a link while it still has the context.
/// Only the text just written is checked, so a note's older problems are not repeated at every
/// edit. `line` counts from the start of that text.
async fn link_warnings(
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
    path: String,
    text: String,
) -> Vec<Value> {
    tokio::task::spawn_blocking(move || {
        let index = db.as_deref().map(|d| d as &dyn NoteIndex);
        let (broken, ambiguous) =
            hq_vault::check::broken_links_in(vault.vault_path(), &path, &text, index);
        let mut out: Vec<Value> = broken
            .into_iter()
            .map(|b| {
                json!({
                    "kind": "unresolved_link",
                    "link": b.link,
                    "line": b.line,
                    "did_you_mean": b.did_you_mean,
                })
            })
            .collect();
        out.extend(ambiguous.into_iter().map(|a| {
            json!({
                "kind": "ambiguous_link",
                "link": a.link,
                "line": a.line,
                "candidates": a.candidates,
            })
        }));
        out
    })
    .await
    .unwrap_or_default()
}

/// `result` with the warnings attached, when there are any.
fn with_warnings(mut result: Value, warnings: Vec<Value>) -> Value {
    if !warnings.is_empty() {
        result["warnings"] = Value::Array(warnings);
    }
    result
}

/// Write or update a vault note.
pub struct VaultWriteNoteTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

impl VaultWriteNoteTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault, db: None }
    }

    pub fn new_with_cache(vault: Arc<VaultClient>, db: Arc<Database>) -> Self {
        Self {
            vault,
            db: Some(db),
        }
    }
}

#[async_trait]
impl HqTool for VaultWriteNoteTool {
    fn name(&self) -> &str {
        "vault_write_note"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Put durable knowledge in the vault, not conversation scratch. Use frontmatter and link related notes so the graph stays navigable. _system, _threads, _data, and _trash are protected from vault tools like this one — a raw bash write can still reach them.",
        )
    }

    fn description(&self) -> &str {
        "Write or overwrite a markdown note in the vault. Replaces the text; properties already on the note \
         that you do not pass (audience, status, review_by) are kept, so remove one with \
         vault_frontmatter_update. Atomically updates FTS search index and token \
         cache. For knowledge/reference material, not actionable work: an item that needs a status and an \
         owner belongs in the native task system instead (task_create), or promote an existing note with \
         task_create_from_note."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative markdown note path (e.g. Notebooks/Projects/foo.md)" },
                "title": { "type": "string", "description": "Note title" },
                "content": { "type": "string", "description": "Markdown content body" },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Optional tags", "default": [] },
                "reason": { "type": "string" },
                "answers": { "type": "array", "items": { "type": "string" } },
                "summary": { "type": "string" },
                "if_hash": { "type": "string", "description": "content_hash from your read, or `none` to create only; refused if the note changed since" },
                "lease": { "type": "string" }
            },
            "required": ["path", "title", "content"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let tags: Vec<String> = args
            .get("tags")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        validate_write_path(self.vault.vault_path(), &path)?;

        let hq_vault::frontmatter::MergedNote {
            mut frontmatter,
            title,
            content,
            tags,
        } = hq_vault::frontmatter::merge_leading_frontmatter(title, &content, tags);
        crate::note_hints::take(&args, &mut frontmatter);
        let tip = crate::note_hints::tip(&path, &frontmatter, &content);

        let note = hq_core::types::Note {
            title: title.clone(),
            content: content.clone(),
            path: path.clone(),
            frontmatter,
            note_type: None,
            tags: tags.clone(),
            pinned: false,
            source: None,
            embedding_status: None,
            created_at: None,
            updated_at: None,
            modified_at: chrono::Utc::now(),
        };

        let vault = self.vault.clone();
        let db = self.db.clone();
        let path_ret = path.clone();
        let written = content.clone();
        // Before the write: afterwards the note exists and is no longer a filing decision.
        let filing = {
            let (v, p) = (self.vault.vault_path().to_path_buf(), path.clone());
            let db = self.db.clone();
            tokio::task::spawn_blocking(move || {
                let index = db.as_deref().map(|d| d as &dyn NoteIndex);
                hq_vault::filing::hints_for_new_note(&v, &p, index)
            })
            .await
            .unwrap_or_default()
        };
        let caller = args.clone();
        // Run keep + write + record inside spawn_blocking so the NoteGuard is never held across .await.
        tokio::task::spawn_blocking(move || {
            crate::provenance::locked_tool_write(
                db.as_ref(),
                vault.vault_path(),
                &path,
                &args,
                || {
                    let mut note = note;
                    // Replacing a note replaces its text, not the properties it carries that the
                    // caller did not mention (`audience`, `review_by`, `status`): those stay unless
                    // `vault_frontmatter_update` removes them. Read under the note lock, so a
                    // property another writer added a moment ago is not lost either.
                    if let Ok(existing) = vault.read_note(&path) {
                        for (key, value) in existing.frontmatter {
                            note.frontmatter.entry(key).or_insert(value);
                        }
                    }
                    vault.write_note(&path, &note)?;
                    Ok(())
                },
            )
        })
        .await??;

        let abs_path = self.vault.vault_path().join(&path_ret);
        let warnings = link_warnings(
            self.vault.clone(),
            self.db.clone(),
            path_ret.clone(),
            written,
        )
        .await;
        let content_hash = crate::provenance::note_hash(self.vault.vault_path(), &path_ret);
        let mut result = json!({ "ok": true, "path": path_ret, "abs_path": abs_path.to_string_lossy(), "content_hash": content_hash });
        if !filing.is_empty() {
            result["filing"] = serde_json::to_value(&filing)?;
        }
        if let Some(tip) = tip {
            result["tip"] = json!(tip);
        }
        crate::note_claims::note_unheld(&mut result, self.db.as_ref(), &path_ret, &caller);
        Ok(with_warnings(result, warnings))
    }
}

// ─── VaultAppendNoteTool ────────────────────────────────────────

/// Append content to a note, optionally under a specific heading.
pub struct VaultAppendNoteTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

impl VaultAppendNoteTool {
    pub fn new(vault: Arc<VaultClient>, db: Option<Arc<Database>>) -> Self {
        Self { vault, db }
    }
}

#[async_trait]
impl HqTool for VaultAppendNoteTool {
    fn name(&self) -> &str {
        "vault_append_note"
    }

    fn description(&self) -> &str {
        "Append text to a vault note, optionally targeted under a specific heading. Avoids full file rewrites."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "content": { "type": "string", "description": "Text content to append" },
                "heading": { "type": "string", "description": "Optional section heading title under which to append" },
                "reason": { "type": "string" },
                "if_hash": { "type": "string", "description": "content_hash from your read; refused if the note changed since" },
                "lease": { "type": "string" }
            },
            "required": ["path", "content"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let heading = args
            .get("heading")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        validate_write_path(self.vault.vault_path(), &path)?;

        let vault = self.vault.clone();
        let db = self.db.clone();
        let path_owned = path.clone();
        let content_owned = content.clone();
        let heading_owned = heading.clone();
        let caller = args.clone();

        let heading_added = tokio::task::spawn_blocking(move || {
            crate::provenance::locked_tool_write(
                db.as_ref(),
                vault.vault_path(),
                &path_owned,
                &args,
                || vault.append_to_note(&path_owned, &content_owned, heading_owned.as_deref()),
            )
        })
        .await??;

        let warnings =
            link_warnings(self.vault.clone(), self.db.clone(), path.clone(), content).await;
        let content_hash = crate::provenance::note_hash(self.vault.vault_path(), &path);
        let mut out = json!({ "ok": true, "path": path, "target_heading": heading, "content_hash": content_hash });
        if heading_added {
            out["heading_added"] =
                json!("the note had no such heading, so it was added at the end");
        }
        crate::note_claims::note_unheld(&mut out, self.db.as_ref(), &path, &caller);
        Ok(with_warnings(out, warnings))
    }
}

// ─── VaultPatchSectionTool ──────────────────────────────────────

/// Replace content under a heading without modifying surrounding sections or frontmatter.
pub struct VaultPatchSectionTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

impl VaultPatchSectionTool {
    pub fn new(vault: Arc<VaultClient>, db: Option<Arc<Database>>) -> Self {
        Self { vault, db }
    }
}

#[async_trait]
impl HqTool for VaultPatchSectionTool {
    fn name(&self) -> &str {
        "vault_patch_section"
    }

    fn description(&self) -> &str {
        "Replace body text under a targeted section heading, preserving frontmatter and all other sections."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "heading": { "type": "string", "description": "Section heading title to patch" },
                "content": { "type": "string", "description": "New body content for this section" },
                "reason": { "type": "string" },
                "if_hash": { "type": "string", "description": "content_hash from your read, or `none` to create only; refused if the note changed since" },
                "lease": { "type": "string" }
            },
            "required": ["path", "heading", "content"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let heading = args
            .get("heading")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        validate_write_path(self.vault.vault_path(), &path)?;

        let vault = self.vault.clone();
        let db = self.db.clone();
        let path_owned = path.clone();
        let heading_owned = heading.clone();
        let content_owned = content.clone();
        let caller = args.clone();

        tokio::task::spawn_blocking(move || {
            crate::provenance::locked_tool_write(
                db.as_ref(),
                vault.vault_path(),
                &path_owned,
                &args,
                || {
                    vault.patch_section(&path_owned, &heading_owned, &content_owned)?;
                    Ok(())
                },
            )
        })
        .await??;

        let warnings =
            link_warnings(self.vault.clone(), self.db.clone(), path.clone(), content).await;
        let content_hash = crate::provenance::note_hash(self.vault.vault_path(), &path);
        let mut out = json!({ "ok": true, "path": path, "patched_heading": heading, "content_hash": content_hash });
        crate::note_claims::note_unheld(&mut out, self.db.as_ref(), &path, &caller);
        Ok(with_warnings(out, warnings))
    }
}

#[cfg(test)]
mod note_parts_tests {
    use super::*;

    #[tokio::test]
    async fn frontmatter_inside_content_becomes_the_notes_own() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let tool = VaultWriteNoteTool::new(vault.clone());
        let content = "---\ntitle: \"Edge notes\"\nstatus: draft\ntags:\n  - edge-ai\n  - android\n---\n\n# Edge notes\n\nBody.\n";
        tool.execute(json!({
            "path": "Notebooks/x.md",
            "title": "",
            "content": content,
            "tags": ["android", "research"],
        }))
        .await
        .unwrap();

        let raw = std::fs::read_to_string(dir.path().join("Notebooks/x.md")).unwrap();
        assert_eq!(
            raw.matches("---").count(),
            2,
            "one frontmatter block:\n{raw}"
        );
        let note = vault.read_note("Notebooks/x.md").unwrap();
        assert_eq!(note.title, "Edge notes");
        assert_eq!(note.tags, ["edge-ai", "android", "research"]);
        assert_eq!(
            note.frontmatter.get("status").and_then(|v| v.as_str()),
            Some("draft")
        );
        assert!(note.content.starts_with("# Edge notes"), "{}", note.content);
    }

    #[tokio::test]
    async fn replacing_a_note_keeps_the_properties_the_caller_did_not_mention() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let rel = "Notebooks/Plan.md";
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(
            dir.path().join(rel),
            "---\n# by hand\ntitle: Plan\naudience: private\nreview_by: 2027-01-31\n---\n\nold\n",
        )
        .unwrap();
        VaultWriteNoteTool::new(vault.clone())
            .execute(json!({"path": rel, "title": "Plan", "content": "new body"}))
            .await
            .unwrap();
        let raw = std::fs::read_to_string(dir.path().join(rel)).unwrap();
        assert!(raw.contains("audience: private"), "{raw}");
        assert!(raw.contains("review_by: 2027-01-31"), "{raw}");
        assert!(raw.contains("# by hand"), "{raw}");
        assert!(raw.ends_with("new body"), "{raw}");
    }

    #[test]
    fn tags_given_as_an_argument_are_written_to_the_file() {
        let parts = hq_vault::frontmatter::merge_leading_frontmatter(
            "T".into(),
            "plain body",
            vec!["a".into()],
        );
        assert_eq!(parts.tags, ["a"]);
        assert!(parts.frontmatter.contains_key("tags"));
        assert_eq!(parts.content, "plain body");
    }

    #[test]
    fn content_whose_frontmatter_does_not_parse_is_kept_as_written() {
        let content = "---\n: : not yaml [\n---\nbody";
        let parts =
            hq_vault::frontmatter::merge_leading_frontmatter("T".into(), content, Vec::new());
        assert_eq!(parts.content, content);
    }

    #[tokio::test]
    async fn tool_write_waits_for_shared_note_lock() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let tool = Arc::new(VaultWriteNoteTool::new(vault));
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let locker = std::thread::spawn(move || {
            let _held = hq_vault::note_lock::lock_note("Notebooks/shared.md");
            locked_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        locked_rx.recv().unwrap();

        let tool_clone = tool.clone();
        let mut handle = tokio::spawn(async move {
            tool_clone
                .execute(json!({
                    "path": "Notebooks/shared.md",
                    "title": "Shared",
                    "content": "body",
                }))
                .await
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), &mut handle)
                .await
                .is_err(),
            "tool write must wait while hq_vault::note_lock is held"
        );
        release_tx.send(()).unwrap();
        locker.join().unwrap();
        handle.await.unwrap().unwrap();
    }
}

#[cfg(test)]
mod link_warning_tests {
    use super::*;
    use crate::vault::{VaultAppendNoteTool, VaultPatchSectionTool};

    fn vault() -> (tempfile::TempDir, Arc<VaultClient>) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        for (rel, text) in [
            ("Notebooks/Quarterly Review.md", "# Review"),
            ("Notebooks/A/Twin.md", ""),
            ("Notebooks/B/Twin.md", ""),
        ] {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        (dir, vault)
    }

    #[tokio::test]
    async fn a_write_with_a_link_to_nowhere_says_so_and_offers_the_near_miss() {
        let (_dir, vault) = vault();
        let out = VaultWriteNoteTool::new(vault)
            .execute(json!({
                "path": "Notebooks/New.md",
                "title": "New",
                "content": "ok [[Quarterly Review]]\nbad [[Quarterly Reveiw]] and [[Twin]]",
            }))
            .await
            .unwrap();
        assert_eq!(out["ok"], true);
        let warnings = out["warnings"].as_array().expect("warnings");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_eq!(warnings[0]["kind"], "unresolved_link");
        assert_eq!(warnings[0]["link"], "[[Quarterly Reveiw]]");
        assert_eq!(warnings[0]["line"], 2);
        assert_eq!(warnings[0]["did_you_mean"], "Quarterly Review");
        assert_eq!(warnings[1]["kind"], "ambiguous_link");
    }

    #[tokio::test]
    async fn a_write_whose_links_all_resolve_has_no_warnings_key() {
        let (_dir, vault) = vault();
        let out = VaultWriteNoteTool::new(vault)
            .execute(json!({
                "path": "Notebooks/New.md",
                "title": "New",
                "content": "see [[Quarterly Review#Goals]], `[[Not a link]]` and [[A/Twin]]",
            }))
            .await
            .unwrap();
        assert!(out.get("warnings").is_none(), "{out}");
    }

    #[tokio::test]
    async fn append_and_patch_check_only_the_text_they_add() {
        let (dir, vault) = vault();
        // An old broken link already in the note must not be repeated at every edit.
        std::fs::write(
            dir.path().join("Notebooks/Old.md"),
            "---\ntitle: Old\n---\n\n## Part\n\nold [[Long Gone]]\n",
        )
        .unwrap();
        let appended = VaultAppendNoteTool::new(vault.clone(), None)
            .execute(json!({ "path": "Notebooks/Old.md", "content": "fine [[Quarterly Review]]" }))
            .await
            .unwrap();
        assert!(appended.get("warnings").is_none(), "{appended}");

        let patched = VaultPatchSectionTool::new(vault, None)
            .execute(json!({
                "path": "Notebooks/Old.md",
                "heading": "Part",
                "content": "new [[Nowhere At All]]",
            }))
            .await
            .unwrap();
        assert_eq!(patched["warnings"].as_array().unwrap().len(), 1);
        assert_eq!(patched["warnings"][0]["link"], "[[Nowhere At All]]");
    }
}

#[cfg(test)]
mod filing_tests {
    use super::*;

    fn vault() -> (tempfile::TempDir, Arc<VaultClient>) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("Notebooks/Projects/Chamuka/Plan.md");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "# Plan").unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        (dir, vault)
    }

    #[tokio::test]
    async fn a_new_note_in_a_run_together_folder_is_refused_and_told_where_it_belongs() {
        let (dir, vault) = vault();
        let err = VaultWriteNoteTool::new(vault)
            .execute(json!({
                "path": "Notebooks/ProjectsChamuka/Pitch.md",
                "title": "Pitch",
                "content": "Body",
            }))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Notebooks/Projects/Chamuka"), "{err}");
        assert!(!dir.path().join("Notebooks/ProjectsChamuka").exists());
    }

    #[tokio::test]
    async fn rewriting_an_existing_note_has_no_filing_advice() {
        let (_dir, vault) = vault();
        let out = VaultWriteNoteTool::new(vault)
            .execute(json!({
                "path": "Notebooks/Projects/Chamuka/Plan.md",
                "title": "Plan",
                "content": "New body",
            }))
            .await
            .unwrap();
        assert!(out.get("filing").is_none(), "{out}");
    }
}
