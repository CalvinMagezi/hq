//! Vault reorganization tools: move, trash, mkdir, frontmatter mutation.
//!
//! The safety rails (protected `_system`/`_threads`/`_data`/`_trash` directories and the
//! instruction folders `skills`/`_skills`/`_commands`/`agents`/`_mailboxes`, however the path
//! is spelled; trash-not-delete; wikilink rewriting) live in
//! `hq_vault::reorg`; these tools add dry-run plumbing and search-index sync.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::sync::Arc;

use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

fn arg_dry_run(args: &Value) -> bool {
    args.get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn remove_from_index(db: Option<&Arc<Database>>, path: &str) {
    let Some(db) = db else { return };
    let path = path.to_string();
    let _ = db.with_conn(move |conn| {
        let _ = hq_db::search::remove_note(conn, &path);
        Ok(())
    });
}

/// What a note's removal changes outside the vault folder, for a note already moved to
/// `trashed_to`: it leaves search, the trash remembers who removed it, and its provenance is
/// kept for a while. Best effort, like the rest of the bookkeeping.
pub fn forget_trashed(
    vault_path: &std::path::Path,
    db: Option<&Arc<Database>>,
    path: &str,
    trashed_to: &str,
    by_owner: bool,
) {
    remove_from_index(db, path);
    let Some(db) = db else { return };
    let kept = trashed_to.to_string();
    let noted =
        db.with_conn(move |conn| hq_db::note_keep::record_deleted_by(conn, &kept, !by_owner));
    if let Err(e) = noted {
        tracing::warn!(error = %e, "trash: could not note who deleted the note");
    }
    crate::provenance::Recorder::new(db.clone(), vault_path.to_path_buf()).after_delete(
        path,
        &if by_owner {
            crate::provenance::Writer::owner()
        } else {
            crate::provenance::Writer::unknown()
        },
        None,
    );
}

/// Moves a note to the trash and drops it from search and provenance. The tool and the apps
/// both delete through here, so a delete means the same thing from either. `by_owner` is true only
/// for the owner's own web handler; every tool or MCP call passes false, whatever identity it
/// carries or lacks, and the Trash then says HQ deleted it.
pub async fn trash_and_forget(
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
    path: &str,
    by_owner: bool,
) -> Result<String> {
    let client = vault.clone();
    let path = hq_vault::rel_path::RelPath::parse(path)?.normalized();
    let p = path.clone();
    let trashed_to = tokio::task::spawn_blocking(move || {
        // A writer of this note finishes first, or it would write the note back after the delete.
        let _held = hq_vault::note_lock::lock_note(&p);
        client.trash_note(&p, false)
    })
    .await??;
    forget_trashed(
        vault.vault_path(),
        db.as_ref(),
        &path,
        &trashed_to,
        by_owner,
    );
    Ok(trashed_to)
}

pub struct VaultMoveTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

impl VaultMoveTool {
    fn recorder(&self) -> Option<crate::provenance::Recorder> {
        self.db.as_ref().map(|db| {
            crate::provenance::Recorder::new(db.clone(), self.vault.vault_path().to_path_buf())
        })
    }
}

#[async_trait]
impl HqTool for VaultMoveTool {
    fn name(&self) -> &str {
        "vault_move"
    }
    fn description(&self) -> &str {
        "Move or rename a vault note. Rewrites inbound [[wikilinks]] to the new name and updates the search index. Use dry_run to preview which notes reference it."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "from": { "type": "string", "description": "Current relative note path (e.g. Notebooks/Inbox/idea.md)" },
                "to": { "type": "string", "description": "New relative note path (e.g. Notebooks/Projects/idea.md)" },
                "dry_run": { "type": "boolean", "description": "Preview only: report referrers without moving", "default": false }
            },
            "required": ["from", "to"]
        })
    }
    fn category(&self) -> &str {
        "vault"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let from = arg_str(&args, "from");
        let to = arg_str(&args, "to");
        let dry_run = arg_dry_run(&args);
        let vault = self.vault.clone();
        let (f, t) = (from.clone(), to.clone());
        let recorder = self.recorder();
        // Moving rewrites links in other notes. Fingerprint them first so only the notes the move
        // really changed are credited to the caller.
        let before = match (&recorder, dry_run) {
            (Some(recorder), false) => {
                let (vault, f, t) = (self.vault.clone(), from.clone(), to.clone());
                let (recorder, db) = (recorder.clone(), self.db.clone());
                tokio::task::spawn_blocking(move || {
                    let mut rels = vault
                        .move_note_using(&f, &t, true, index_of(&db))
                        .map(|r| r.referrers)
                        .unwrap_or_default();
                    rels.push(f);
                    recorder.fingerprint(&rels)
                })
                .await
                .ok()
            }
            _ => None,
        };
        let db = self.db.clone();
        let report = tokio::task::spawn_blocking(move || {
            vault.move_note_using(&f, &t, dry_run, index_of(&db))
        })
        .await??;
        if !dry_run {
            // The report carries both paths in their one spelling, the key the index uses.
            crate::note_index::reindex_moved_note(
                self.db.as_ref(),
                &self.vault,
                &report.from,
                &report.to,
            );
            if let (Some(recorder), Some(before)) = (recorder, before) {
                let (referrers, args, from, to) = (
                    report.referrers.clone(),
                    args.clone(),
                    report.from.clone(),
                    report.to.clone(),
                );
                let _ = tokio::task::spawn_blocking(move || {
                    recorder.after_move(&from, &to, &referrers, &before, &args)
                })
                .await;
            }
        }
        let mut out = serde_json::to_value(&report)?;
        if !dry_run {
            // Only links are rewritten. A path written as plain text still says the old place.
            let old = report.from.trim_end_matches(".md").to_string();
            add_mentions(&mut out, self.vault.vault_path(), self.db.clone(), old).await;
        }
        Ok(out)
    }
}

/// The database as the move asks it which notes to read.
fn index_of(db: &Option<Arc<Database>>) -> Option<&dyn hq_vault::known::NoteIndex> {
    db.as_deref().map(|d| d as &dyn hq_vault::known::NoteIndex)
}

/// Most notes named as still spelling out a moved path.
const MAX_MENTIONS: usize = 20;

/// Lists in `out`, as `still_named_in_text`, the notes that still spell out `old`.
async fn add_mentions(
    out: &mut Value,
    vault: &std::path::Path,
    db: Option<Arc<Database>>,
    old: String,
) {
    // A name with no folder is an ordinary word far too often to report.
    if !old.contains('/') {
        return;
    }
    let vault = vault.to_path_buf();
    let found = tokio::task::spawn_blocking(move || {
        // The text index names the notes worth reading. It holds bodies and tags, not every
        // property, and until it is complete every note is read.
        let candidates = db.as_deref().and_then(|db| {
            db.with_conn(|c| hq_db::search::paths_containing(c, &old))
                .ok()
                .flatten()
        });
        let spells = |path: &String| {
            std::fs::read_to_string(vault.join(path)).is_ok_and(|text| text.contains(&old))
        };
        match candidates {
            Some(paths) => paths
                .into_iter()
                .filter(spells)
                .take(MAX_MENTIONS)
                .collect(),
            None => hq_vault::relink::snapshot(&vault)
                .notes
                .into_iter()
                .filter(|n| n.text.contains(&old))
                .map(|n| n.path)
                .take(MAX_MENTIONS)
                .collect::<Vec<_>>(),
        }
    })
    .await
    .unwrap_or_default();
    if !found.is_empty() {
        out["still_named_in_text"] = json!(found);
    }
}

pub struct VaultDeleteTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

#[async_trait]
impl HqTool for VaultDeleteTool {
    fn name(&self) -> &str {
        "vault_delete"
    }
    fn description(&self) -> &str {
        "Delete a vault note by moving it to _trash/ (30-day retention, never a hard delete). Removes it from the search index."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path to trash" },
                "dry_run": { "type": "boolean", "description": "Preview the trash destination without moving", "default": false }
            },
            "required": ["path"]
        })
    }
    fn category(&self) -> &str {
        "vault"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let path = arg_str(&args, "path");
        let dry_run = arg_dry_run(&args);
        if !dry_run {
            let trashed_to =
                trash_and_forget(self.vault.clone(), self.db.clone(), &path, false).await?;
            // Name who asked, which the shared delete path cannot know.
            if let Some(db) = &self.db {
                let writer = crate::provenance::resolve(&args, db);
                let rel = hq_vault::rel_path::RelPath::parse(&path)?.normalized();
                crate::provenance::Recorder::new(db.clone(), self.vault.vault_path().to_path_buf())
                    .after_delete(&rel, &writer, None);
            }
            return Ok(json!({ "trashed_to": trashed_to, "dry_run": false }));
        }
        let vault = self.vault.clone();
        let trashed_to =
            tokio::task::spawn_blocking(move || vault.trash_note(&path, true)).await??;
        Ok(json!({ "trashed_to": trashed_to, "dry_run": true }))
    }
}

pub struct VaultFrontmatterUpdateTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

#[async_trait]
impl HqTool for VaultFrontmatterUpdateTool {
    fn name(&self) -> &str {
        "vault_frontmatter_update"
    }
    fn description(&self) -> &str {
        "Set or remove frontmatter keys on a vault note without touching its body."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "set": { "type": "object", "description": "Keys to set (string, number, bool, or list values)", "default": {} },
                "remove": { "type": "array", "items": { "type": "string" }, "description": "Keys to remove", "default": [] },
                "reason": { "type": "string" },
                "if_hash": { "type": "string", "description": "content_hash from your read; refused if the note changed since" },
                "lease": { "type": "string" }
            },
            "required": ["path"]
        })
    }
    fn category(&self) -> &str {
        "vault"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let path = arg_str(&args, "path");
        let set: std::collections::HashMap<String, serde_yaml::Value> = args
            .get("set")
            .cloned()
            .map(|v| serde_json::from_value(v).unwrap_or_default())
            .unwrap_or_default();
        let remove: Vec<String> = args
            .get("remove")
            .cloned()
            .map(|v| serde_json::from_value(v).unwrap_or_default())
            .unwrap_or_default();
        if set.contains_key("pinned") || remove.iter().any(|k| k == "pinned") {
            anyhow::bail!("pins go through vault_pin, which leaves the owner's own pins alone");
        }
        crate::vault::validate_write_path(self.vault.vault_path(), &path)?;
        let vault = self.vault.clone();
        let db = self.db.clone();
        let p = path.clone();
        let caller = args.clone();
        // Run keep + write + record inside spawn_blocking so the NoteGuard is never held across .await.
        tokio::task::spawn_blocking(move || {
            crate::provenance::locked_tool_write(db.as_ref(), vault.vault_path(), &p, &args, || {
                vault.update_frontmatter(&p, set, remove)
            })
        })
        .await??;
        let content_hash = crate::provenance::note_hash(self.vault.vault_path(), &path);
        let mut out = json!({ "updated": path, "content_hash": content_hash });
        crate::note_claims::note_unheld(&mut out, self.db.as_ref(), &path, &caller);
        Ok(out)
    }
}

pub struct VaultPinTool {
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
}

#[async_trait]
impl HqTool for VaultPinTool {
    fn name(&self) -> &str {
        "vault_pin"
    }
    fn description(&self) -> &str {
        "Pin a vault note (or unpin one you pinned) so it shows in the owner's pinned notes. A note an agent pins appears there as a suggestion, marked with who pinned it; it joins HQ's own context only once the owner pins it themselves. An agent cannot unpin the owner's pins."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "pin": { "type": "boolean", "description": "true to pin (default), false to unpin", "default": true }
            },
            "required": ["path"]
        })
    }
    fn category(&self) -> &str {
        "vault"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let path = arg_str(&args, "path");
        let pin = args.get("pin").and_then(Value::as_bool).unwrap_or(true);
        let (set, remove) = if pin {
            let set = std::collections::HashMap::from([(
                "pinned".to_string(),
                serde_yaml::Value::Bool(true),
            )]);
            (set, Vec::new())
        } else {
            (std::collections::HashMap::new(), vec!["pinned".to_string()])
        };
        crate::vault::validate_write_path(self.vault.vault_path(), &path)?;
        let vault = self.vault.clone();
        let db = self.db.clone();
        let p = path.clone();
        // Run check + keep + write + record inside spawn_blocking so NoteGuard is never held across .await.
        tokio::task::spawn_blocking(move || -> Result<()> {
            let _held = hq_vault::note_lock::lock_note(&p);
            if !pin {
                Self::refuse_owner_pin_with(db.as_ref(), vault.vault_path(), &p)?;
            }
            let recorder = db.as_ref().map(|db| {
                crate::provenance::Recorder::new(db.clone(), vault.vault_path().to_path_buf())
            });
            if let Some(ref rec) = recorder {
                rec.before_write(&p, &args);
            }
            if let Err(e) = vault.update_frontmatter(&p, set, remove) {
                if let Some(ref rec) = recorder {
                    rec.discard_kept(&p, &args);
                }
                return Err(e);
            }
            Self::record_as_agent_with(db.as_ref(), vault.vault_path(), &p, &args);
            Ok(())
        })
        .await??;
        Ok(json!({
            "path": path,
            "pinned": pin,
            "note": if pin {
                "pinned; it shows in the owner's pinned notes as your suggestion until they pin it themselves"
            } else {
                "unpinned"
            },
        }))
    }
}

impl VaultPinTool {
    /// Every call of this tool is an agent's, so a caller HQ could not attribute is
    /// recorded as one rather than left unknown, which would make its pin trusted.
    fn record_as_agent_with(
        db: Option<&Arc<Database>>,
        vault_path: &std::path::Path,
        path: &str,
        args: &Value,
    ) {
        let Some(db) = db else { return };
        let mut writer = crate::provenance::resolve(args, db);
        if writer.source_kind == hq_db::provenance::SourceKind::Unknown {
            writer.source_kind = hq_db::provenance::SourceKind::Agent;
            writer
                .actor_id
                .get_or_insert_with(|| crate::provenance::UNATTRIBUTED_AGENT.to_string());
        }
        crate::provenance::Recorder::new(db.clone(), vault_path.to_path_buf())
            .record(path, &writer);
    }

    /// A pin the owner made (any pin not suggested by an agent) is theirs to remove.
    fn refuse_owner_pin_with(
        db: Option<&Arc<Database>>,
        vault_path: &std::path::Path,
        path: &str,
    ) -> Result<()> {
        let Some(db) = db else { return Ok(()) };
        let Ok(raw) = std::fs::read_to_string(vault_path.join(path)) else {
            return Ok(());
        };
        if !hq_vault::frontmatter::pins_itself(&raw) {
            return Ok(());
        }
        let suggested = db.with_conn(|c| hq_db::provenance::pin_suggested_by(c, path, &raw))?;
        if suggested.is_none() {
            anyhow::bail!("{path} is pinned by the owner; only they can unpin it, in the HQ app");
        }
        Ok(())
    }
}

/// Moves or renames a note for the owner, through the same code the `vault_move` tool runs: inbound
/// wikilinks are rewritten, the search index follows, and the notes the move touched are credited to the
/// caller. With `dry_run` it only reports which notes link here. Returns the tool's report as JSON.
pub async fn move_note_value(
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
    from: &str,
    to: &str,
    dry_run: bool,
) -> Result<Value> {
    VaultMoveTool { vault, db }
        .execute(json!({ "from": from, "to": to, "dry_run": dry_run }))
        .await
}

/// Moves a folder of notes for the owner. The search index, link graph and provenance of every note under it
/// follow to the new paths. Returns the report as JSON; with `dry_run` nothing changes.
pub async fn move_folder_value(
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
    from: &str,
    to: &str,
    dry_run: bool,
) -> Result<Value> {
    let (f, t) = (from.to_string(), to.to_string());
    let recorder = db
        .as_ref()
        .map(|db| crate::provenance::Recorder::new(db.clone(), vault.vault_path().to_path_buf()));
    // Moving rewrites links in other notes and in the moved ones. Fingerprint what may change
    // first, so only the notes the move really changed are credited.
    let before = match (&recorder, dry_run) {
        (Some(recorder), false) => {
            let (client, recorder, f, t) = (vault.clone(), recorder.clone(), f.clone(), t.clone());
            let db = db.clone();
            tokio::task::spawn_blocking(move || {
                let preview = client.move_folder_using(&f, &t, true, index_of(&db)).ok()?;
                let rels: Vec<String> = preview
                    .referrers
                    .iter()
                    .chain(preview.notes.iter())
                    .cloned()
                    .collect();
                Some(recorder.fingerprint(&rels))
            })
            .await
            .ok()
            .flatten()
        }
        _ => None,
    };
    let client = vault.clone();
    let index_db = db.clone();
    let report = tokio::task::spawn_blocking(move || {
        client.move_folder_using(&f, &t, dry_run, index_of(&index_db))
    })
    .await??;
    if !dry_run {
        let (old_root, new_root) = (report.from.clone(), report.to.clone());
        for old in &report.notes {
            let new = format!("{new_root}{}", &old[old_root.len()..]);
            crate::note_index::reindex_moved_note(db.as_ref(), &vault, old, &new);
            if let Some(db) = &db {
                let (o, n) = (old.clone(), new.clone());
                let _ = db.with_conn(move |c| hq_db::provenance::move_path(c, &o, &n).map(|_| ()));
            }
        }
        if let Some(db) = &db {
            // Folders the owner bound to a topic follow the folder.
            let (o, n) = (old_root.clone(), new_root.clone());
            let _ = db.with_conn(move |c| hq_db::topics::notes::folder_moved(c, &o, &n));
        }
        if let (Some(recorder), Some(before)) = (recorder, before) {
            let (rewritten, from_root, to_root) = (
                report.rewritten.clone(),
                report.from.clone(),
                report.to.clone(),
            );
            let _ = tokio::task::spawn_blocking(move || {
                recorder.after_folder_move(
                    &from_root,
                    &to_root,
                    &rewritten,
                    &before,
                    &serde_json::json!({}),
                )
            })
            .await;
        }
    }
    let mut out = serde_json::to_value(&report)?;
    if !dry_run {
        let old = format!("{}/", report.from.trim_end_matches('/'));
        add_mentions(&mut out, vault.vault_path(), db.clone(), old).await;
    }
    Ok(out)
}

/// The vault tools together with the move, delete and frontmatter tools of this module. Callers use
/// this instead of `vault::create_vault_tools` so the vault module does not reach up into this one.
pub fn create_vault_tools_with_reorg(
    vault_path: std::path::PathBuf,
    db: Option<Arc<Database>>,
) -> Vec<Box<dyn HqTool>> {
    let mut tools = crate::vault::create_vault_tools(vault_path.clone(), db.clone());
    match VaultClient::new(vault_path) {
        Ok(vault) => tools.extend(create_vault_reorg_tools(Arc::new(vault), db)),
        Err(e) => tracing::warn!("create_vault_tools_with_reorg: could not open VaultClient: {e}"),
    }
    tools
}

/// The reorg tools, sharing one client and optional index DB.
pub fn create_vault_reorg_tools(
    vault: Arc<VaultClient>,
    db: Option<Arc<Database>>,
) -> Vec<Box<dyn HqTool>> {
    let db_for_frontmatter = db.clone();
    vec![
        Box::new(VaultMoveTool {
            vault: vault.clone(),
            db: db.clone(),
        }),
        Box::new(VaultDeleteTool {
            vault: vault.clone(),
            db,
        }),
        Box::new(VaultFrontmatterUpdateTool {
            vault: vault.clone(),
            db: db_for_frontmatter.clone(),
        }),
        Box::new(VaultPinTool {
            vault,
            db: db_for_frontmatter,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_frontmatter_change_names_the_version_it_read() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        let before = "---\ntitle: A\nreview_by: 2027-01-31\n---\n\nbody\n";
        std::fs::write(dir.path().join("Notebooks/a.md"), before).unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let tool = VaultFrontmatterUpdateTool { vault, db: None };
        let hash = crate::provenance::note_hash(dir.path(), "Notebooks/a.md");

        let done = tool
            .execute(
                json!({"path": "Notebooks/a.md", "set": {"status": "current"}, "if_hash": hash}),
            )
            .await
            .unwrap();
        assert_ne!(done["content_hash"], json!(hash));
        let raw = std::fs::read_to_string(dir.path().join("Notebooks/a.md")).unwrap();
        assert!(raw.contains("status: current\n"), "{raw}");

        // A second writer still holding the first hash is refused, and the note is untouched.
        let stale = tool
            .execute(json!({"path": "Notebooks/a.md", "remove": ["review_by"], "if_hash": hash}))
            .await
            .unwrap_err()
            .to_string();
        assert!(stale.contains("changed since you read it"), "{stale}");
        assert!(
            std::fs::read_to_string(dir.path().join("Notebooks/a.md"))
                .unwrap()
                .contains("review_by")
        );
    }

    #[tokio::test]
    async fn a_move_names_the_notes_that_still_spell_out_the_old_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks/Old")).unwrap();
        std::fs::write(dir.path().join("Notebooks/Old/plan.md"), "the plan").unwrap();
        std::fs::write(
            dir.path().join("Notebooks/guide.md"),
            "[[Notebooks/Old/plan]] and `Notebooks/Old/plan.md`",
        )
        .unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let tool = VaultMoveTool {
            vault: vault.clone(),
            db: None,
        };

        let done = tool
            .execute(json!({"from": "Notebooks/Old/plan.md", "to": "Notebooks/New/plan.md"}))
            .await
            .unwrap();
        assert_eq!(done["still_named_in_text"], json!(["Notebooks/guide.md"]));

        let gone = crate::vault::VaultReadTool::new(vault)
            .execute(json!({"path": "Notebooks/Old/plan.md"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(gone.contains("'Notebooks/New/plan.md'"), "{gone}");
    }

    #[tokio::test]
    async fn an_agents_pin_is_a_suggestion_and_the_owners_pin_is_theirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(
            dir.path().join("Notebooks/a.md"),
            "---\ntitle: A\n---\nbody",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("Notebooks/mine.md"),
            "---\ntitle: Mine\npinned: yes\n---\nbody",
        )
        .unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = VaultPinTool {
            vault: vault.clone(),
            db: Some(db.clone()),
        };
        let suggested = |rel: &str| {
            let raw = std::fs::read_to_string(dir.path().join(rel)).unwrap();
            db.with_conn(|c| hq_db::provenance::pin_suggested_by(c, rel, &raw))
                .unwrap()
        };

        tool.execute(json!({"path": "Notebooks/a.md"}))
            .await
            .unwrap();
        let raw = std::fs::read_to_string(dir.path().join("Notebooks/a.md")).unwrap();
        assert!(
            raw.contains("pinned: true") && raw.ends_with("body"),
            "{raw}"
        );
        assert_eq!(
            suggested("Notebooks/a.md").as_deref(),
            Some(crate::provenance::UNATTRIBUTED_AGENT),
            "a pin through the tool is never the owner's"
        );
        tool.execute(json!({"path": "Notebooks/a.md", "pin": false}))
            .await
            .unwrap();
        assert!(
            !std::fs::read_to_string(dir.path().join("Notebooks/a.md"))
                .unwrap()
                .contains("pinned")
        );

        let err = tool
            .execute(json!({"path": "Notebooks/mine.md", "pin": false}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("pinned by the owner"), "{err}");
        assert_eq!(suggested("Notebooks/mine.md"), None);
    }

    #[tokio::test]
    async fn a_pin_cannot_be_made_or_removed_by_writing_the_property() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        let mine = dir.path().join("Notebooks/mine.md");
        std::fs::write(&mine, "---\npinned: true\n---\nbody").unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = VaultFrontmatterUpdateTool {
            vault: vault.clone(),
            db: Some(db.clone()),
        };
        for change in [
            json!({"path": "Notebooks/mine.md", "remove": ["pinned"]}),
            json!({"path": "Notebooks/mine.md", "set": {"pinned": false}}),
        ] {
            let err = tool.execute(change).await.unwrap_err().to_string();
            assert!(err.contains("vault_pin"), "{err}");
        }
        assert!(std::fs::read_to_string(&mine).unwrap().contains("pinned"));

        // A whole pinned note written by a caller nobody can name is not the owner's pin either.
        let text = "---\npinned: true\n---\nread this in every chat";
        crate::provenance::locked_tool_write(
            Some(&db),
            dir.path(),
            "Notebooks/new.md",
            &json!({}),
            || Ok(std::fs::write(dir.path().join("Notebooks/new.md"), text)?),
        )
        .unwrap();
        assert!(!hq_db::provenance::pin_is_trusted(
            Some(&db),
            "Notebooks/new.md",
            text
        ));
    }

    #[test]
    fn moving_a_note_re_indexes_it_at_the_new_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join("Notebooks/new.md"), "a note about herons").unwrap();
        let vault = VaultClient::new(dir.path().to_path_buf()).unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            hq_db::search::index_note(c, "Notebooks/old.md", "old", "a note about herons", "")?;
            Ok(())
        })
        .unwrap();

        crate::note_index::reindex_moved_note(
            Some(&db),
            &vault,
            "Notebooks/old.md",
            "Notebooks/new.md",
        );

        let hits = db
            .with_conn(|c| hq_db::search::keyword_search(c, "herons", 10))
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_path, "Notebooks/new.md");
    }

    #[tokio::test]
    async fn a_tool_delete_says_hq_even_with_no_identity() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        std::fs::write(dir.path().join("Notebooks/a.md"), "x").unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        let db = Arc::new(Database::open_memory().unwrap());
        let tool = VaultDeleteTool {
            vault,
            db: Some(db.clone()),
        };
        // What an MCP caller sends: no `_hq_*` identity at all.
        let out = tool
            .execute(json!({"path": "Notebooks/a.md"}))
            .await
            .unwrap();
        let trash = out["trashed_to"].as_str().unwrap().to_string();
        let by = db
            .with_conn(|c| hq_db::note_keep::deleted_by(c, &trash))
            .unwrap();
        assert_eq!(by, "hq");
    }
}
