//! `vault_bulk`: trash, move, restore, tag or change the front matter of many notes in two steps,
//! so one confirmation covers one batch and one call takes it back.
//!
//! `preview` picks the notes (paths, or a folder, tag and quiet days) and stores a plan with the
//! hash each note had. `apply` runs that plan once: a note that changed since the preview is
//! skipped and reported, never the whole batch. `undo` reverses an applied plan for the notes
//! still as the batch left them. Each note goes through the same code a single call uses
//! (`vault_move`, the trash, a locked front matter write), so links, search and provenance behave
//! the same. Storage is `hq_db::vault_bulk`.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::ledger;
use hq_db::vault_bulk as plans;
use hq_vault::VaultClient;
use hq_vault::rel_path::{RelPath, TRASH_FOLDER, owner_only_folder, protected_folder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::provenance::{self, IF_HASH_ARG, note_hash};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

/// Most notes one plan holds.
const MAX_ITEMS: usize = 500;
/// Most paths or skipped notes a reply lists; the count says the rest.
const SHOWN: usize = 200;
const HASH_CHARS: usize = 24;
/// Where `archive` moves notes.
const ARCHIVE_FOLDER: &str = "Notebooks/Archive";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Trash,
    Move,
    Restore,
    Tag,
    Frontmatter,
    Authors,
    Annotate,
}

impl Action {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "trash" => Ok(Self::Trash),
            "move" | "archive" => Ok(Self::Move),
            "restore" => Ok(Self::Restore),
            "tag" => Ok(Self::Tag),
            "frontmatter" => Ok(Self::Frontmatter),
            "authors" => Ok(Self::Authors),
            "annotate" => Ok(Self::Annotate),
            other => bail!(
                "unknown action '{other}', expected trash, move, archive, restore, tag, frontmatter, authors or annotate"
            ),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Trash => "trash",
            Self::Move => "move",
            Self::Restore => "restore",
            Self::Tag => "tag",
            Self::Frontmatter => "frontmatter",
            Self::Authors => "authors",
            Self::Annotate => "annotate",
        }
    }
}

/// What the plan changes in each note.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Change {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    to_folder: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    add_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    remove_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    set: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    remove: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    path: String,
    hash: String,
    /// Where a move puts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    /// What `annotate` adds to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    add: Option<annotate::Addition>,
}

/// What was done to one note, enough to take it back.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Done {
    path: String,
    /// Where the note is now: the trash path, the new path, or the same path.
    now: String,
    /// Its hash after the batch.
    #[serde(default)]
    after: String,
    /// The text a tag or front matter change replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Skip {
    path: String,
    reason: String,
}

fn skip(path: &str, reason: impl Into<String>) -> Skip {
    Skip {
        path: path.to_string(),
        reason: reason.into(),
    }
}

/// Who may touch what: an outside caller stays out of HQ's own folders, and an agent-profile key
/// also out of the owner's people, money and family folders.
#[derive(Clone, Copy)]
struct Fence {
    outside: bool,
    owner_folders_read_only: bool,
}

impl Fence {
    fn of(args: &Value) -> Self {
        let restricted = args
            .get(crate::harness_session::OWNER_FOLDERS_READ_ONLY_ARG)
            .and_then(Value::as_bool)
            == Some(true);
        Self {
            outside: restricted || crate::harness_session::connector_label(args).is_some(),
            owner_folders_read_only: restricted,
        }
    }

    fn refusal(&self, path: &str) -> Option<&'static str> {
        if self.outside {
            let folders = hq_vault::rel_path::system_folders();
            // A trashed note is judged by where it came from, so restoring one is allowed.
            let real = trashed_origin(path).unwrap_or(path);
            if !matches!(protected_folder(real, &folders), Ok(None)) {
                return Some("in one of HQ's own folders");
            }
        }
        let real = trashed_origin(path).unwrap_or(path);
        if self.owner_folders_read_only && !matches!(owner_only_folder(real), Ok(None)) {
            return Some("in the owner's people, money or family folders, read only for this key");
        }
        None
    }
}

/// The original path inside a `_trash/<day>/<path>` entry.
fn trashed_origin(path: &str) -> Option<&str> {
    path.strip_prefix(TRASH_FOLDER)?
        .strip_prefix('/')?
        .split_once('/')
        .map(|(_, original)| original)
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn change_of(action: Action, args: &Value) -> Result<Change> {
    let mut change = Change::default();
    match action {
        Action::Move => {
            let folder = if arg_str(args, "action").trim() == "archive" {
                ARCHIVE_FOLDER.to_string()
            } else {
                arg_str(args, "to_folder")
            };
            if folder.trim().is_empty() {
                bail!("move needs to_folder");
            }
            change.to_folder = RelPath::parse(folder.trim().trim_end_matches('/'))?.normalized();
        }
        Action::Tag => {
            change.add_tags = strings(args, "add_tags");
            change.remove_tags = strings(args, "remove_tags");
            if change.add_tags.is_empty() && change.remove_tags.is_empty() {
                bail!("tag needs add_tags or remove_tags");
            }
        }
        Action::Frontmatter => {
            change.set = args
                .get("set")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default();
            change.remove = strings(args, "remove");
            if change.set.is_empty() && change.remove.is_empty() {
                bail!("frontmatter needs set or remove");
            }
            if change.set.contains_key("pinned") || change.remove.iter().any(|k| k == "pinned") {
                bail!("pins go through vault_pin, one note at a time");
            }
        }
        Action::Trash | Action::Restore | Action::Authors | Action::Annotate => {}
    }
    Ok(change)
}

fn front_matter(raw: &str) -> Option<serde_yaml::Mapping> {
    hq_core::frontmatter_utils::split_frontmatter(raw)
        .0
        .and_then(|fm| serde_yaml::from_str(fm).ok())
}

fn tags_of(raw: &str) -> Vec<String> {
    front_matter(raw)
        .map(|fm| hq_vault::frontmatter::yaml_tags(fm.get("tags")))
        .unwrap_or_default()
}

/// The notes a selector names: under `folder`, carrying `tag`, unchanged for `quiet_days`.
fn select(vault: &VaultClient, args: &Value) -> Result<Vec<String>> {
    let folder = arg_str(args, "folder");
    let folder = folder.trim().trim_end_matches('/');
    let tag = arg_str(args, "tag");
    let tag = tag.trim().trim_start_matches('#');
    let quiet_days = args.get("quiet_days").and_then(Value::as_u64);
    if folder.is_empty() && tag.is_empty() {
        bail!("say which notes: give paths, or a folder or a tag (quiet_days narrows them)");
    }
    let folder = if folder.is_empty() {
        String::new()
    } else {
        RelPath::parse(folder)?.normalized()
    };
    let cutoff = quiet_days.map(|d| {
        std::time::SystemTime::now() - std::time::Duration::from_secs(d.saturating_mul(86_400))
    });
    let root = vault.vault_path();
    let mut found = Vec::new();
    let mut pending = vec![root.join(&folder)];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Hidden files, and HQ's own folders and the trash (all start with `_` at the top).
            if name.starts_with('.') || (dir == root && name.starts_with('_')) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !kind.is_file() || !name.ends_with(".md") {
                continue;
            }
            if let Some(cutoff) = cutoff
                && !entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|m| m < cutoff)
            {
                continue;
            }
            if !tag.is_empty() {
                let has = std::fs::read_to_string(&path)
                    .is_ok_and(|raw| tags_of(&raw).iter().any(|t| t == tag));
                if !has {
                    continue;
                }
            }
            if let Ok(rel) = path.strip_prefix(root) {
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
            if found.len() > MAX_ITEMS {
                bail!(
                    "that is more than {MAX_ITEMS} notes; narrow it (a subfolder, a tag, more quiet days) or run it in parts"
                );
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The plan's items, and the notes left out of it with why.
fn build_items(
    vault: &VaultClient,
    index: &dyn hq_vault::known::NoteIndex,
    action: Action,
    change: &Change,
    fence: Fence,
    paths: &[String],
) -> Result<(Vec<Item>, Vec<Skip>)> {
    let root = vault.vault_path();
    let (mut items, mut skipped) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    let mut taken = HashSet::new();
    for raw in paths {
        let Ok(path) = RelPath::parse(raw).map(|p| p.normalized()) else {
            skipped.push(skip(raw, "not a path inside the vault"));
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Some(why) = fence.refusal(&path) {
            skipped.push(skip(&path, why));
            continue;
        }
        if !path.ends_with(".md") || !root.join(&path).is_file() {
            skipped.push(skip(&path, "no such note"));
            continue;
        }
        let trashed = trashed_origin(&path).is_some();
        if (action == Action::Restore) != trashed {
            skipped.push(skip(
                &path,
                if trashed {
                    "in the trash; restore it first"
                } else {
                    "not in the trash"
                },
            ));
            continue;
        }
        let mut to = None;
        match action {
            Action::Move => {
                let name = path.rsplit('/').next().unwrap_or(&path);
                let target = format!("{}/{name}", change.to_folder);
                if target == path {
                    skipped.push(skip(&path, "already there"));
                    continue;
                }
                if root.join(&target).exists() || !taken.insert(target.to_lowercase()) {
                    skipped.push(skip(&path, format!("{target} is taken")));
                    continue;
                }
                if let Some(why) = fence.refusal(&target) {
                    skipped.push(skip(&path, format!("the new place is {why}")));
                    continue;
                }
                // The trash's path rules are the move's, so a protected note shows in the preview.
                if let Err(e) = vault.trash_note(&path, true) {
                    skipped.push(skip(&path, e.to_string()));
                    continue;
                }
                to = Some(target);
            }
            Action::Trash => {
                if let Err(e) = vault.trash_note(&path, true) {
                    skipped.push(skip(&path, e.to_string()));
                    continue;
                }
            }
            Action::Tag | Action::Frontmatter => {
                if let Err(e) = crate::write_policy::validate_write_path(root, &path) {
                    skipped.push(skip(&path, e.to_string()));
                    continue;
                }
                if action == Action::Tag {
                    let raw = std::fs::read_to_string(root.join(&path)).unwrap_or_default();
                    if retagged(&tags_of(&raw), change) == tags_of(&raw) {
                        skipped.push(skip(&path, "already tagged that way"));
                        continue;
                    }
                }
            }
            // `preview_authors` and `preview_annotate` make their own lists.
            Action::Restore | Action::Authors | Action::Annotate => {}
        }
        items.push(Item {
            hash: note_hash(root, &path),
            path,
            to,
            add: None,
        });
    }
    // Every note of a move goes to one folder, so asking about one tells whether the folder may
    // be moved into. A dry run reads the whole vault, so it is not asked per note.
    if let Some(Item {
        path, to: Some(to), ..
    }) = items.first()
    {
        vault.move_note_using(path, to, true, Some(index))?;
    }
    Ok((items, skipped))
}

fn retagged(tags: &[String], change: &Change) -> Vec<String> {
    let mut out: Vec<String> = tags
        .iter()
        .filter(|t| !change.remove_tags.contains(t))
        .cloned()
        .collect();
    for tag in &change.add_tags {
        if !out.contains(tag) {
            out.push(tag.clone());
        }
    }
    out
}

fn plan_hash(action: Action, actor: &str, change: &str, items: &[Item]) -> String {
    let mut lines: Vec<String> = items
        .iter()
        .map(|i| format!("{}:{}", i.path, i.hash))
        .collect();
    lines.sort();
    let mut hasher = Sha256::new();
    for part in [action.as_str(), actor, change]
        .into_iter()
        .chain(lines.iter().map(String::as_str))
    {
        hasher.update(part.as_bytes());
        hasher.update(b"\n");
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex[..HASH_CHARS].to_string()
}

/// Whether this call waits for the owner: changing who notes are recorded as written by, or adding
/// drafted lines to many notes.
pub fn asks_owner(args: &Value) -> bool {
    arg_str(args, "step").trim() == "apply"
        && matches!(arg_str(args, "action").trim(), "authors" | "annotate")
}

pub struct VaultBulkTool {
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    /// `vault_move` itself, so a bulk move rewrites links and records like a single one.
    mover: Box<dyn HqTool>,
}

impl VaultBulkTool {
    fn new(vault: Arc<VaultClient>, db: Arc<Database>, mover: Box<dyn HqTool>) -> Self {
        Self { vault, db, mover }
    }

    /// Who the plan belongs to: the actor the gateway proved, the connector, or the owner.
    fn actor(args: &Value) -> Result<String> {
        if crate::harness_session::caller_session(args).is_some() {
            bail!("a launched helper changes notes one at a time; ask the owner for a bulk change");
        }
        if let Some(label) = crate::harness_session::connector_label(args) {
            return Ok(crate::harness_session::connector_actor(label));
        }
        Ok(args
            .get(hq_db::actors::ACTOR_ARG)
            .and_then(Value::as_str)
            .filter(|a| !a.trim().is_empty())
            .unwrap_or("owner")
            .to_string())
    }

    /// Whether the caller is the owner's own way in, who may undo anyone's batch.
    fn is_owner(args: &Value, actor: &str) -> bool {
        !Fence::of(args).outside
            && !matches!(
                hq_db::actors::kind_of(actor),
                Some(hq_db::actors::Kind::AgentKey | hq_db::actors::Kind::Grant)
            )
    }

    fn preview(&self, args: &Value, actor: &str) -> Result<Value> {
        let action = Action::parse(arg_str(args, "action").trim())?;
        if action == Action::Authors {
            return self.preview_authors(args, actor);
        }
        if action == Action::Annotate {
            return self.preview_annotate(args, actor);
        }
        let change = change_of(action, args)?;
        let fence = Fence::of(args);
        let mut paths = strings(args, "paths");
        let selected = ["folder", "tag", "quiet_days"]
            .iter()
            .any(|k| args.get(*k).is_some_and(|v| !v.is_null()));
        if !paths.is_empty() && selected {
            bail!("give paths, or a folder and tag, not both");
        }
        if paths.is_empty() {
            if action == Action::Restore {
                bail!("restore needs paths: the trash paths to bring back");
            }
            paths = select(&self.vault, args)?;
        }
        if paths.len() > MAX_ITEMS {
            bail!("that is more than {MAX_ITEMS} notes; run it in parts");
        }
        let (items, skipped) = build_items(
            &self.vault,
            self.db.as_ref(),
            action,
            &change,
            fence,
            &paths,
        )?;
        if items.is_empty() {
            let why = skipped
                .first()
                .map(|s| format!(" (for example {}: {})", s.path, s.reason))
                .unwrap_or_default();
            bail!("nothing to {}{why}", action.as_str());
        }
        let change_json = serde_json::to_string(&change)?;
        let hash = plan_hash(action, actor, &change_json, &items);
        let id = format!("vb-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let items_json = serde_json::to_string(&items)?;
        self.db.with_conn(|c| {
            plans::insert_plan(
                c,
                &id,
                action.as_str(),
                actor,
                &change_json,
                &hash,
                &items_json,
            )
        })?;
        let listed: Vec<Value> = items
            .iter()
            .take(SHOWN)
            .map(|i| match &i.to {
                Some(to) => json!(format!("{} -> {to}", i.path)),
                None => json!(i.path),
            })
            .collect();
        Ok(json!({
            "plan_id": id,
            "plan_hash": hash,
            "action": action.as_str(),
            "change": change,
            "count": items.len(),
            "notes": listed,
            "skipped_total": skipped.len(),
            "skipped": skipped.into_iter().take(SHOWN).collect::<Vec<_>>(),
            "next": "Nothing changed yet. Call step=apply with plan_id, plan_hash and the same action.",
        }))
    }

    /// Writes new front matter into a note that must still hash to `expect`, returning the text it
    /// replaced.
    fn edit_note(
        &self,
        path: &str,
        expect: &str,
        action: Action,
        change: &Change,
        args: &Value,
    ) -> Result<String> {
        let mut guarded = args.clone();
        guarded[IF_HASH_ARG] = json!(expect);
        let root = self.vault.vault_path();
        provenance::locked_tool_write(Some(&self.db), root, path, &guarded, || {
            let before = std::fs::read_to_string(root.join(path))?;
            let (mut set, mut remove) = (std::collections::HashMap::new(), change.remove.clone());
            if action == Action::Tag {
                let tags = retagged(&tags_of(&before), change);
                if tags.is_empty() {
                    remove.push("tags".to_string());
                } else {
                    set.insert("tags".to_string(), serde_yaml::to_value(tags)?);
                }
            } else {
                for (key, value) in &change.set {
                    set.insert(key.clone(), serde_yaml::to_value(value)?);
                }
            }
            self.vault.update_frontmatter(path, set, remove)?;
            Ok(before)
        })
    }

    /// Brings a trashed note back and returns where it landed, as the Trash screen does: restoring
    /// is not writing, so the note stays credited to whoever wrote it.
    fn restore(&self, trash_path: &str) -> Result<String> {
        let restored = self.vault.restore_note(trash_path)?;
        let (original, path) = (restored.original_path, restored.path);
        if let Err(e) = self
            .db
            .with_conn(|c| hq_db::note_keep::forget_trash_item(c, trash_path))
        {
            tracing::warn!(error = %e, "vault_bulk: could not drop the who-deleted row");
        }
        // The same re-read the move makes, with no old path to drop.
        crate::note_index::reindex_moved_note(Some(&self.db), &self.vault, trash_path, &path);
        if let Err(e) = self.db.with_conn(|c| {
            if original == path {
                hq_db::provenance::clear_deleted(c, &path).map(|_| ())
            } else {
                hq_db::provenance::move_path(c, &original, &path).map(|_| ())
            }
        }) {
            tracing::warn!(error = %e, "vault_bulk: could not revive the note's provenance");
        }
        Ok(path)
    }

    /// One note of a plan.
    async fn apply_one(
        &self,
        action: Action,
        change: &Change,
        item: &Item,
        args: &Value,
    ) -> Result<Done> {
        let mut done = Done {
            path: item.path.clone(),
            now: item.path.clone(),
            after: String::new(),
            before: None,
        };
        match action {
            Action::Trash => {
                done.now = crate::vault_reorg::trash_and_forget(
                    self.vault.clone(),
                    Some(self.db.clone()),
                    &item.path,
                    false,
                )
                .await?;
            }
            Action::Move => {
                let to = item
                    .to
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("the plan has no new place for this note"))?;
                self.move_one(&item.path, &to, args).await?;
                done.now = to;
            }
            Action::Restore => done.now = self.restore(&item.path)?,
            Action::Authors => done.before = Some(self.give_back(&item.path)?.to_string()),
            Action::Annotate => {
                let add = item.add.clone().unwrap_or_default();
                done.before = Some(self.annotate_note(&item.path, &item.hash, &add, args)?);
                done.after = note_hash(self.vault.vault_path(), &item.path);
            }
            Action::Tag | Action::Frontmatter => {
                done.before = Some(self.edit_note(&item.path, &item.hash, action, change, args)?);
                // Nothing else in the batch touches this note, so its hash is final: a batch cut
                // short still has what undo checks against.
                done.after = note_hash(self.vault.vault_path(), &item.path);
            }
        }
        Ok(done)
    }

    async fn move_one(&self, from: &str, to: &str, args: &Value) -> Result<()> {
        let mut inner = json!({ "from": from, "to": to });
        provenance::pass_on_attestation(args, &mut inner);
        self.mover.execute(inner).await?;
        Ok(())
    }

    /// One ledger row per note, all under one batch id (the gateway's for this call, else the
    /// plan id), so `trace` can say what a bulk call did. Names only. Best effort.
    fn record_in_ledger(
        &self,
        args: &Value,
        actor: &str,
        plan_id: &str,
        action: &str,
        notes: &[&str],
    ) {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        let fresh = ledger::new_trace_id();
        let written = self.db.with_conn(|c| {
            for note in notes {
                ledger::append(
                    c,
                    &ledger::Entry {
                        kind: ledger::Kind::Write,
                        actor: text(hq_db::actors::ACTOR_ARG).unwrap_or(actor),
                        agent_session: text(hq_db::actors::SESSION_ARG),
                        client: text(hq_db::actors::CLIENT_ARG),
                        trace_id: text(hq_db::actors::TRACE_ARG).unwrap_or(&fresh),
                        span_id: &ledger::new_span_id(),
                        parent_span_id: None,
                        batch_id: text("batch_id").or(Some(plan_id)),
                        tool: Some("vault_bulk"),
                        subject: Some((ledger::SubjectKind::Note, note)),
                        ok: true,
                        detail: Some(json!({ "action": action, "plan": plan_id })),
                    },
                )?;
            }
            Ok(())
        });
        if let Err(e) = written {
            tracing::debug!(error = %e, "vault_bulk: ledger rows not written");
        }
    }

    fn save(&self, plan_id: &str, done: &[Done]) -> Result<()> {
        let results = serde_json::to_string(done)?;
        self.db
            .with_conn(|c| plans::set_results(c, plan_id, &results))
    }

    fn load(&self, args: &Value) -> Result<plans::VaultPlan> {
        let id = arg_str(args, "plan_id");
        self.db
            .with_conn(|c| plans::get_plan(c, id.trim()))?
            .ok_or_else(|| anyhow::anyhow!("no plan '{}'; preview first", id.trim()))
    }

    async fn apply(&self, args: &Value, actor: &str) -> Result<Value> {
        let plan = self.load(args)?;
        let action = Action::parse(&plan.action)?;
        if plan.state != "previewed" {
            bail!(
                "plan {} was already {}; plans run once",
                plan.id,
                plan.state
            );
        }
        if plan.expired {
            bail!(
                "plan {} is older than {} minutes; preview again",
                plan.id,
                plans::PLAN_TTL_MINUTES
            );
        }
        if plan.actor != actor {
            bail!("plan {} was made by someone else", plan.id);
        }
        if plan.plan_hash != arg_str(args, "plan_hash").trim() {
            bail!(
                "the hash does not match plan {}; apply the plan you previewed",
                plan.id
            );
        }
        let asked = arg_str(args, "action");
        if !asked.trim().is_empty() && Action::parse(asked.trim())? != action {
            bail!(
                "plan {} is a {}, not a {}",
                plan.id,
                action.as_str(),
                asked.trim()
            );
        }
        if matches!(action, Action::Authors | Action::Annotate) && asked.trim() != plan.action {
            bail!("pass action={}, so the owner is asked first", plan.action);
        }
        let change: Change = serde_json::from_str(&plan.change)?;
        let items: Vec<Item> = serde_json::from_str(&plan.items)?;
        if !self
            .db
            .with_conn(|c| plans::move_state(c, &plan.id, "previewed", "applied"))?
        {
            bail!("plan {} is already running", plan.id);
        }
        // Every note is checked before any is touched: moving one rewrites links in others, and
        // that must not read as somebody else's change.
        let root = self.vault.vault_path();
        let (ready, changed): (Vec<&Item>, Vec<&Item>) = items
            .iter()
            .partition(|i| note_hash(root, &i.path) == i.hash);
        let mut skipped: Vec<Skip> = changed
            .iter()
            .map(|i| skip(&i.path, "changed since the preview"))
            .collect();
        let mut done: Vec<Done> = Vec::new();
        for item in ready {
            match self.apply_one(action, &change, item, args).await {
                Ok(one) => done.push(one),
                Err(e) => skipped.push(skip(&item.path, e.to_string())),
            }
            self.save(&plan.id, &done)?;
        }
        for one in &mut done {
            one.after = note_hash(root, &one.now);
        }
        self.save(&plan.id, &done)?;
        let notes: Vec<&str> = done.iter().map(|d| d.path.as_str()).collect();
        self.record_in_ledger(args, actor, &plan.id, action.as_str(), &notes);
        Ok(json!({
            "plan_id": plan.id,
            "action": action.as_str(),
            "changed": done.len(),
            "skipped_total": skipped.len(),
            "skipped": skipped.into_iter().take(SHOWN).collect::<Vec<_>>(),
            "next": "step=undo with this plan_id takes the whole batch back.",
        }))
    }

    async fn undo_one(&self, action: Action, one: &Done, args: &Value) -> Result<()> {
        let root = self.vault.vault_path();
        if matches!(action, Action::Trash | Action::Move) && root.join(&one.path).exists() {
            bail!("{} is taken again", one.path);
        }
        match action {
            Action::Trash => {
                let landed = self.restore(&one.now)?;
                if landed != one.path {
                    bail!("restored to {landed}, not to where it was");
                }
            }
            Action::Move => self.move_one(&one.now, &one.path, args).await?,
            Action::Restore => {
                crate::vault_reorg::trash_and_forget(
                    self.vault.clone(),
                    Some(self.db.clone()),
                    &one.now,
                    false,
                )
                .await?;
            }
            Action::Authors => {
                let before = one.before.as_deref().unwrap_or_default();
                self.take_back(&one.path, &one.after, before)?;
            }
            Action::Tag | Action::Frontmatter | Action::Annotate => {
                let before = one
                    .before
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("its earlier text was not kept"))?;
                let mut guarded = args.clone();
                guarded[IF_HASH_ARG] = json!(one.after);
                provenance::locked_tool_write(Some(&self.db), root, &one.now, &guarded, || {
                    hq_core::fs_atomic::write_atomic(&root.join(&one.now), before.as_bytes())?;
                    Ok(())
                })?;
                crate::note_index::reindex_moved_note(
                    Some(&self.db),
                    &self.vault,
                    &one.now,
                    &one.now,
                );
            }
        }
        Ok(())
    }

    async fn undo(&self, args: &Value, actor: &str) -> Result<Value> {
        let plan = self.load(args)?;
        let action = Action::parse(&plan.action)?;
        if plan.actor != actor && !Self::is_owner(args, actor) {
            bail!(
                "only whoever applied plan {} or the owner can undo it",
                plan.id
            );
        }
        let done: Vec<Done> = match &plan.results {
            Some(results) if plan.state == "applied" => serde_json::from_str(results)?,
            _ => bail!(
                "plan {} is {}; only an applied plan can be undone",
                plan.id,
                plan.state
            ),
        };
        let fence = Fence::of(args);
        if !self
            .db
            .with_conn(|c| plans::move_state(c, &plan.id, "applied", "undone"))?
        {
            bail!("plan {} is already being undone", plan.id);
        }
        // As for apply: checked before any note is touched.
        let root = self.vault.vault_path();
        let (ready, changed): (Vec<&Done>, Vec<&Done>) = done
            .iter()
            .partition(|d| d.after.is_empty() || note_hash(root, &d.now) == d.after);
        let mut skipped: Vec<Skip> = changed
            .iter()
            .map(|d| skip(&d.now, "changed or gone since the batch"))
            .collect();
        let mut restored: Vec<&str> = Vec::new();
        for one in ready.into_iter().rev() {
            if let Some(why) = fence.refusal(&one.path) {
                skipped.push(skip(&one.path, why));
                continue;
            }
            match self.undo_one(action, one, args).await {
                Ok(()) => restored.push(&one.path),
                Err(e) => skipped.push(skip(&one.now, e.to_string())),
            }
        }
        self.record_in_ledger(args, actor, &plan.id, "undo", &restored);
        Ok(json!({
            "plan_id": plan.id,
            "action": action.as_str(),
            "undone": restored.len(),
            "skipped_total": skipped.len(),
            "skipped": skipped.into_iter().take(SHOWN).collect::<Vec<_>>(),
        }))
    }
}

#[async_trait]
impl HqTool for VaultBulkTool {
    fn name(&self) -> &str {
        "vault_bulk"
    }
    fn description(&self) -> &str {
        "Trash, move, archive, restore, tag or set front matter on up to 500 notes in two steps. \
         step=preview picks them (paths, or folder/tag/quiet_days) and returns plan_id, plan_hash \
         and the list; nothing changes. step=apply runs that plan once: pass plan_id, plan_hash and \
         action. A note changed since the preview is skipped and reported; the rest run. step=undo \
         takes the whole batch back, for 30 days. Trashed notes stay in the trash, never deleted. \
         action=authors gives notes back the writer the old auto-tagger lost, where a kept version \
         proves it; no text changes. action=annotate adds a summary, answers and a status line a note \
         lacks, from ```yaml lists of {path, summary, answers, status} in the from= notes; with no \
         from it names the notes to draft for."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "step": { "type": "string", "enum": ["preview", "apply", "undo"] },
                "action": { "type": "string", "enum": ["trash", "move", "archive", "restore", "tag", "frontmatter", "authors", "annotate"], "description": "preview: what to do; apply: repeat it" },
                "paths": { "type": "array", "items": { "type": "string" }, "description": "Note paths (restore: trash paths). Or use folder/tag instead" },
                "from": { "type": "array", "items": { "type": "string" }, "description": "annotate: the draft notes" },
                "folder": { "type": "string" },
                "tag": { "type": "string", "description": "Notes carrying this tag" },
                "quiet_days": { "type": "integer", "description": "With folder or tag: only notes unchanged this many days" },
                "to_folder": { "type": "string", "description": "move: the folder to move into" },
                "add_tags": { "type": "array", "items": { "type": "string" } },
                "remove_tags": { "type": "array", "items": { "type": "string" } },
                "set": { "type": "object", "description": "frontmatter: keys to set" },
                "remove": { "type": "array", "items": { "type": "string" }, "description": "frontmatter: keys to remove" },
                "plan_id": { "type": "string", "description": "apply and undo" },
                "plan_hash": { "type": "string", "description": "apply: the hash preview returned" }
            },
            "required": ["step"]
        })
    }
    fn category(&self) -> &str {
        "vault"
    }
    fn search_hint(&self) -> Option<&str> {
        Some(
            "delete, move, archive or tag many notes at once, clean up a folder, bulk note changes",
        )
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let actor = Self::actor(&args)?;
        match arg_str(&args, "step").trim() {
            "preview" => self.preview(&args, &actor),
            "apply" => self.apply(&args, &actor).await,
            "undo" => self.undo(&args, &actor).await,
            other => bail!("step must be preview, apply or undo, not '{other}'"),
        }
    }
}

/// `vault_bulk` for a registry that has a database to keep its plans in.
pub fn create_vault_bulk_tools(
    vault_path: &Path,
    db: Option<Arc<Database>>,
) -> Vec<Box<dyn HqTool>> {
    let Some(db) = db else { return Vec::new() };
    let vault = match VaultClient::new(vault_path.to_path_buf()) {
        Ok(vault) => Arc::new(vault),
        Err(e) => {
            tracing::warn!("create_vault_bulk_tools: could not open VaultClient: {e}");
            return Vec::new();
        }
    };
    crate::vault_reorg::create_vault_reorg_tools(vault.clone(), Some(db.clone()))
        .into_iter()
        .find(|tool| tool.name() == "vault_move")
        .map(|mover| Box::new(VaultBulkTool::new(vault, db, mover)) as Box<dyn HqTool>)
        .into_iter()
        .collect()
}

mod annotate;
mod authors;

#[cfg(test)]
mod tests;
