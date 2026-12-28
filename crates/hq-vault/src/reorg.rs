//! Vault self-reorganization: move, trash, mkdir, and frontmatter mutation.
//!
//! These are the primitives that let HQ restructure its own vault. Safety
//! rails live here rather than in callers: system directories are untouchable,
//! deletion is always a move into `_trash/` (30-day retention, purged by the
//! daemon), and moves rewrite inbound wikilinks via the remediation engine.

use crate::known::NoteIndex;
use anyhow::{Result, bail};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

use crate::note_lock::lock_note;
use crate::rel_path::RelPath;
use crate::relink::{self, LeftLink};

/// Directories the reorg tools may never touch, in either direction: HQ's private folders, the
/// trash, and the folders whose files become instructions (moving a note into `skills/` makes it
/// a skill; their own tools carry the approval and checks).
const PROTECTED_FOLDERS: &[&str] = &[
    "_system",
    "_threads",
    "_data",
    "_trash",
    "skills",
    "_skills",
    "_commands",
    "agents",
    "_mailboxes",
];

/// How long a deleted note stays in the trash before the daemon purges its day folder.
pub const TRASH_RETENTION_DAYS: i64 = 30;
const TRASH_DIR: &str = "_trash";
const TRASH_DAY_FORMAT: &str = "%Y-%m-%d";
/// The trash also holds repair backups (`_trash/<day>/nested-frontmatter/`); those are not notes
/// the owner deleted, so the Trash shows and restores only what came out of `Notebooks/`.
const TRASHED_NOTES_ROOT: &str = "Notebooks";
/// Most items the Trash lists at once.
pub const MAX_TRASH_LISTED: usize = 1000;

/// A deleted note as the Trash shows it.
#[derive(Debug, Clone, Serialize)]
pub struct TrashedNote {
    pub trash_path: String,
    pub original_path: String,
    pub trashed_on: String,
    pub days_left: i64,
}

/// Where a note lived before it was deleted, and where a restore put it. They differ when
/// something else has taken the old name.
#[derive(Debug, Clone, Serialize)]
pub struct RestoredNote {
    pub original_path: String,
    pub path: String,
    /// Where it went back to; a folder the owner removed is not recreated.
    pub restored_to: RestoredTo,
}

/// Where a restored note went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RestoredTo {
    /// Its own folder.
    Original,
    /// Its folder is gone but a parent folder survives: the nearest one under `Notebooks/`.
    Folder,
    /// No folder of its path survives: the top of the notes (`Notebooks/`).
    Vault,
}

impl RestoredTo {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Folder => "folder",
            Self::Vault => "vault",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MoveReport {
    pub from: String,
    pub to: String,
    pub dry_run: bool,
    /// Other notes that link to the moved note, by the path they have now. Some need no change
    /// (a bare `[[Name]]` survives a move to another folder).
    pub referrers: Vec<String>,
    /// Number of files whose links were rewritten (0 on dry runs).
    pub links_rewritten: u32,
    /// Links the move could not keep pointing at the note, and why. Empty when all held.
    pub left: Vec<LeftLink>,
}

/// The path in its one spelling, refused when it is not a plain path inside the vault or when
/// it is in a protected folder however it is written (`./_system/x`, `_System/x`).
fn guard_rel_path(rel: &str) -> Result<String> {
    let parsed = RelPath::parse(rel)?;
    if parsed.is_root() {
        bail!("invalid vault path '{rel}': names no note");
    }
    if let Some(p) = parsed.top_in(PROTECTED_FOLDERS) {
        bail!("'{rel}' is protected: {p}/ cannot be reorganized by tools");
    }
    Ok(parsed.normalized())
}

fn require_md(rel: &str) -> Result<()> {
    if Path::new(rel)
        .extension()
        .map(|e| e != "md")
        .unwrap_or(true)
    {
        bail!("'{rel}' is not a markdown (.md) note");
    }
    Ok(())
}

/// Whether something other than `src` is at `dst`. On a disk that ignores case (a Mac's), `plan.md`
/// is already "there" when it is being renamed to `Plan.md`, and that rename must go through.
fn is_taken(src: &Path, dst: &Path) -> bool {
    if std::fs::symlink_metadata(dst).is_err() {
        return false;
    }
    let only_case_differs =
        src != dst && src.to_string_lossy().to_lowercase() == dst.to_string_lossy().to_lowercase();
    let same_file = || matches!((src.canonicalize(), dst.canonicalize()), (Ok(a), Ok(b)) if a == b);
    !(only_case_differs && same_file())
}

/// Move a note and keep every link in the vault pointing at it.
///
/// Wikilinks, markdown links and embeds are rewritten wherever a move would change what they
/// reach (see [`relink`]), and links the move cannot keep are listed in the report instead of
/// guessed at. With `dry_run`, nothing changes on disk; the report shows what would move, which
/// notes reference it and which links would be left.
pub(crate) fn move_note(
    vault_path: &Path,
    from: &str,
    to: &str,
    dry_run: bool,
    index: Option<&dyn NoteIndex>,
) -> Result<MoveReport> {
    let from = &guard_rel_path(from)?;
    let to = &guard_rel_path(to)?;
    require_md(from)?;
    require_md(to)?;
    let src = vault_path.join(from);
    let dst = vault_path.join(to);
    require_safe_parent(vault_path, &src)?;
    require_safe_parent(vault_path, &dst)?;
    if !src.is_file() {
        bail!("source note '{from}' does not exist");
    }
    if is_taken(&src, &dst) {
        bail!("destination '{to}' already exists");
    }

    let moves = HashMap::from([(from.clone(), to.clone())]);
    let snap = index
        .and_then(|i| {
            relink::snapshot_for_move(vault_path, i, &|_| vec![(from.clone(), to.clone())])
        })
        .unwrap_or_else(|| relink::snapshot(vault_path));
    let plan = relink::plan_moves(&snap, &moves);
    let mut report = MoveReport {
        from: from.to_string(),
        to: to.to_string(),
        dry_run,
        referrers: plan.referrers.clone(),
        links_rewritten: 0,
        left: plan.left.clone(),
    };
    if dry_run {
        return Ok(report);
    }

    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    {
        // Held so a writer of this note finishes first. Without it, one that read the note before
        // the move would write it back at the old path and leave two of it. Let go before the
        // links are rewritten, which takes one note lock at a time.
        let _held = lock_note(from);
        if is_taken(&src, &dst) {
            bail!("destination '{to}' already exists");
        }
        std::fs::rename(&src, &dst)?;
    }

    let applied = relink::apply(vault_path, &plan);
    report.links_rewritten = applied.rewritten.len() as u32;
    report.left.extend(applied.left);
    Ok(report)
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderMoveReport {
    pub from: String,
    pub to: String,
    pub dry_run: bool,
    /// The notes under the folder, by their old paths.
    pub notes: Vec<String>,
    /// Notes outside the folder that link into it, by their path now.
    pub referrers: Vec<String>,
    /// The notes whose links were rewritten, by their new paths: the referrers that needed it,
    /// and moved notes whose own relative links changed. Empty on a dry run.
    pub rewritten: Vec<String>,
    /// Links the move could not keep pointing at their note, and why.
    pub left: Vec<LeftLink>,
}

/// Move a whole folder of notes to a new place under `Notebooks/`.
///
/// Both paths must be inside `Notebooks/` and out of the protected folders, the destination must not exist,
/// and a folder cannot move into itself. Links that name a note by its bare name keep working on their
/// own; path-qualified wikilinks and markdown links into the folder are rewritten, as are the relative
/// links of the moved notes that reach outside it. The caller reindexes the notes the report lists.
/// With `dry_run` nothing changes.
pub(crate) fn move_folder(
    vault_path: &Path,
    from: &str,
    to: &str,
    dry_run: bool,
    index: Option<&dyn NoteIndex>,
) -> Result<FolderMoveReport> {
    let from = &guard_rel_path(from)?;
    let to = &guard_rel_path(to)?;
    let inside = |p: &str| p.starts_with("Notebooks/");
    if !inside(from) || !inside(to) {
        bail!("only folders inside Notebooks/ can be moved");
    }
    let src = vault_path.join(from);
    let dst = vault_path.join(to);
    require_safe_parent(vault_path, &src)?;
    require_safe_parent(vault_path, &dst)?;
    if !src.is_dir() {
        bail!("source folder '{from}' does not exist");
    }
    if to == from || to.starts_with(&format!("{from}/")) {
        bail!("a folder cannot be moved into itself");
    }
    if is_taken(&src, &dst) {
        bail!("destination '{to}' already exists");
    }
    let notes: Vec<String> = {
        let mut n = notes_under(vault_path, from);
        n.sort();
        n
    };

    // Every note and attachment under the folder moves with it.
    let prefix = format!("{from}/");
    let shifted = |old: &str| format!("{to}/{}", &old[prefix.len()..]);
    let moving = |attachments: &[String]| -> Vec<(String, String)> {
        notes
            .iter()
            .chain(attachments)
            .filter(|p| p.starts_with(&prefix))
            .map(|p| (p.clone(), shifted(p)))
            .collect()
    };
    let snap = index
        .and_then(|i| {
            relink::snapshot_for_move(vault_path, i, &|walked| moving(&walked.attachments))
        })
        .unwrap_or_else(|| relink::snapshot(vault_path));
    let moves: HashMap<String, String> = moving(&snap.attachments).into_iter().collect();
    let plan = relink::plan_moves(&snap, &moves);

    let mut report = FolderMoveReport {
        from: from.to_string(),
        to: to.to_string(),
        dry_run,
        notes,
        referrers: plan.referrers.clone(),
        rewritten: Vec::new(),
        left: plan.left.clone(),
    };
    if !dry_run {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&src, &dst)?;
        let applied = relink::apply(vault_path, &plan);
        report.rewritten = applied.rewritten;
        report.left.extend(applied.left);
    }
    Ok(report)
}

/// Move a note into `_trash/YYYY-MM-DD/<original path>`. Never a hard delete.
/// Returns the trash-relative destination path.
pub(crate) fn trash_note(vault_path: &Path, rel: &str, dry_run: bool) -> Result<String> {
    let rel = &guard_rel_path(rel)?;
    require_md(rel)?;
    let src = vault_path.join(rel);
    require_safe_parent(vault_path, &src)?;
    if !src.is_file() {
        bail!("note '{rel}' does not exist");
    }
    let date = chrono::Local::now().format(TRASH_DAY_FORMAT);
    let dest_rel = format!("{TRASH_DIR}/{date}/{rel}");
    if dry_run {
        return Ok(dest_rel);
    }
    let dst = vault_path.join(&dest_rel);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A same-day re-trash of a same-named note gets a numeric suffix instead
    // of clobbering the earlier trashed copy.
    let mut final_dst = dst.clone();
    let mut final_rel = dest_rel.clone();
    let mut n = 1;
    while final_dst.exists() {
        final_rel = format!("{}.{n}.md", dest_rel.trim_end_matches(".md"));
        final_dst = vault_path.join(&final_rel);
        n += 1;
    }
    std::fs::rename(&src, &final_dst)?;
    Ok(final_rel)
}

/// The notes in the trash, newest day first.
pub(crate) fn list_trash(vault_path: &Path) -> Result<Vec<TrashedNote>> {
    let Ok(days) = std::fs::read_dir(vault_path.join(TRASH_DIR)) else {
        return Ok(Vec::new());
    };
    let today = chrono::Local::now().date_naive();
    let mut notes = Vec::new();
    for day in days.filter_map(|e| e.ok()) {
        let name = day.file_name().to_string_lossy().into_owned();
        let Ok(date) = chrono::NaiveDate::parse_from_str(&name, TRASH_DAY_FORMAT) else {
            continue;
        };
        let day_dir = day.path();
        let days_left = (date + chrono::Duration::days(TRASH_RETENTION_DAYS) - today).num_days();
        for inner in notes_under(&day_dir, TRASHED_NOTES_ROOT) {
            notes.push(TrashedNote {
                trash_path: format!("{TRASH_DIR}/{name}/{inner}"),
                original_path: original_of(&day_dir, &inner),
                trashed_on: name.clone(),
                days_left: days_left.max(0),
            });
        }
    }
    notes.sort_by(|a, b| {
        b.trashed_on
            .cmp(&a.trashed_on)
            .then_with(|| a.original_path.cmp(&b.original_path))
    });
    notes.truncate(MAX_TRASH_LISTED);
    Ok(notes)
}

/// Paths of the `.md` files below `base/sub`, relative to `base`. Symlinks are not followed.
fn notes_under(base: &Path, sub: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![base.join(sub)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && path.extension().is_some_and(|e| e == "md")
                && let Ok(rel) = path.strip_prefix(base)
            {
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found
}

/// Where a trashed file came from. `trash_note` numbers a copy only when the plain name is taken
/// that day, so a number with no plain sibling is part of the note's real name. Once the plain
/// copy is restored, a numbered one comes back with its number, which loses nothing.
fn original_of(day_dir: &Path, inner: &str) -> String {
    let plain = inner
        .strip_suffix(".md")
        .and_then(|s| s.rsplit_once('.'))
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(|(base, _)| format!("{base}.md"));
    match plain {
        Some(plain) if day_dir.join(&plain).exists() => plain,
        _ => inner.to_string(),
    }
}

/// A checked trash path: its one spelling and the part below the day folder. Refuses anything
/// that is not a real file under `_trash/<day>/Notebooks/`, so a link planted in the trash
/// cannot be read or restored.
fn checked_trash_path(vault_path: &Path, rel: &str) -> Result<(String, String, String)> {
    let normalized = RelPath::parse(rel)?.normalized();
    let mut parts = normalized.splitn(3, '/');
    let (Some(TRASH_DIR), Some(day), Some(inner)) = (parts.next(), parts.next(), parts.next())
    else {
        bail!("'{rel}' is not a note in the trash");
    };
    if chrono::NaiveDate::parse_from_str(day, TRASH_DAY_FORMAT).is_err()
        || !inner.starts_with(&format!("{TRASHED_NOTES_ROOT}/"))
    {
        bail!("'{rel}' is not a note in the trash");
    }
    require_md(inner)?;
    let src = vault_path.join(&normalized);
    if !std::fs::symlink_metadata(&src)?.is_file() {
        bail!("'{rel}' is not a note in the trash");
    }
    let trash_root = vault_path.join(TRASH_DIR).canonicalize()?;
    if !src.canonicalize()?.starts_with(&trash_root) {
        bail!("'{rel}' is not a note in the trash");
    }
    let (day, inner) = (day.to_string(), inner.to_string());
    Ok((normalized, day, inner))
}

/// The text of a note in the trash.
pub(crate) fn read_trashed(vault_path: &Path, trash_rel: &str) -> Result<String> {
    let (normalized, _, _) = checked_trash_path(vault_path, trash_rel)?;
    Ok(std::fs::read_to_string(vault_path.join(normalized))?)
}

/// Delete one note in the trash for good, and the folders it leaves empty up to its day folder.
/// Returns where the note lived before it was deleted. Nothing outside `_trash/<day>/Notebooks/`
/// can be removed this way.
pub(crate) fn purge_trashed(vault_path: &Path, trash_rel: &str) -> Result<String> {
    let (normalized, day, inner) = checked_trash_path(vault_path, trash_rel)?;
    let day_dir = vault_path.join(TRASH_DIR).join(&day);
    let original = original_of(&day_dir, &inner);
    let file = vault_path.join(&normalized);
    // Looked at again right before removing, so a link put in its place since the first check is
    // refused. A window of a few instructions remains between this and the removal.
    if !std::fs::symlink_metadata(&file)?.file_type().is_file() {
        bail!("'{trash_rel}' is not a note in the trash");
    }
    std::fs::remove_file(&file)?;
    let mut dir = file.parent().map(Path::to_path_buf);
    while let Some(d) = dir.filter(|d| d.starts_with(&day_dir)) {
        // `remove_dir` only removes an empty folder, which is the point.
        if std::fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    Ok(original)
}

/// Refuses a note whose real folder is outside the vault or in a protected one, however a symlink
/// inside the vault spells it: where a move takes it from and where it, or a restore, puts it.
fn require_safe_parent(vault_path: &Path, note: &Path) -> Result<()> {
    let root = vault_path.canonicalize()?;
    let no_folder = || anyhow::anyhow!("that path has no folder");
    let mut probe = note.parent().ok_or_else(no_folder)?;
    while !probe.exists() {
        probe = probe.parent().ok_or_else(no_folder)?;
    }
    let real = probe.canonicalize()?;
    let inside = real
        .strip_prefix(&root)
        .map_err(|_| anyhow::anyhow!("that folder leads outside the vault"))?;
    let top = inside
        .components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    if top.is_some_and(|t| PROTECTED_FOLDERS.iter().any(|p| p.to_lowercase() == t)) {
        bail!("that folder leads into a protected one");
    }
    Ok(())
}

/// `rel`, or the first "<name> (restored).md" that is free, so a restore never replaces a note.
fn free_restore_path(vault_path: &Path, rel: &str) -> String {
    let taken = |p: &str| std::fs::symlink_metadata(vault_path.join(p)).is_ok();
    if !taken(rel) {
        return rel.to_string();
    }
    let base = rel.trim_end_matches(".md");
    let mut candidate = format!("{base} (restored).md");
    let mut n = 2;
    while taken(&candidate) {
        candidate = format!("{base} (restored {n}).md");
        n += 1;
    }
    candidate
}

/// Where a note whose path was `original` goes back to: its folder if it exists, else the nearest
/// surviving folder below `Notebooks/`, else the top of the notes.
fn restore_target(vault_path: &Path, original: &str) -> (String, RestoredTo) {
    let original_path = Path::new(original);
    let Some(name) = original_path.file_name() else {
        return (original.to_string(), RestoredTo::Original);
    };
    let notes_root = Path::new(TRASHED_NOTES_ROOT);
    let mut folder = original_path.parent();
    let mut first = true;
    while let Some(dir) = folder {
        if dir == notes_root || dir.as_os_str().is_empty() {
            break;
        }
        if vault_path.join(dir).is_dir() {
            let kind = if first {
                RestoredTo::Original
            } else {
                RestoredTo::Folder
            };
            let path = dir.join(name).to_string_lossy().replace('\\', "/");
            return (path, kind);
        }
        first = false;
        folder = dir.parent();
    }
    if original_path.parent() == Some(notes_root) {
        return (original.to_string(), RestoredTo::Original);
    }
    (
        format!("{TRASHED_NOTES_ROOT}/{}", name.to_string_lossy()),
        RestoredTo::Vault,
    )
}

/// Put a trashed note back where it was.
pub(crate) fn restore_note(vault_path: &Path, trash_rel: &str) -> Result<RestoredNote> {
    let (normalized, day, inner) = checked_trash_path(vault_path, trash_rel)?;
    let day_dir = vault_path.join(TRASH_DIR).join(day);
    let original = guard_rel_path(&original_of(&day_dir, &inner))?;
    let (wanted, restored_to) = restore_target(vault_path, &original);
    let dest_rel = free_restore_path(vault_path, &wanted);
    let dest = vault_path.join(&dest_rel);
    require_safe_parent(vault_path, &dest)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(vault_path.join(normalized), &dest)?;
    Ok(RestoredNote {
        original_path: original,
        path: dest_rel,
        restored_to,
    })
}

/// Adds a tag, leaving the ones already there as they are, numbers and all.
fn add_tag(fm: &mut HashMap<String, serde_yaml::Value>, tag: &str) {
    let value = serde_yaml::Value::from(tag);
    if let Some(serde_yaml::Value::Sequence(items)) = fm.get_mut("tags") {
        if !items.contains(&value) {
            items.push(value);
        }
        return;
    }
    let mut tags = crate::frontmatter::yaml_tags(fm.get("tags"));
    if !tags.iter().any(|t| t == tag) {
        tags.push(tag.to_string());
    }
    fm.insert(
        "tags".to_string(),
        serde_yaml::Value::Sequence(tags.into_iter().map(Into::into).collect()),
    );
}

/// Set frontmatter keys, add `tag` to the note's tags and put `prefix` above the body of `raw`,
/// in one atomic write, so a failure leaves the note as it was.
pub(crate) fn prepend_to_note(
    vault_path: &Path,
    rel: &str,
    raw: &str,
    set: HashMap<String, serde_yaml::Value>,
    tag: &str,
    prefix: &str,
) -> Result<()> {
    let rel = &guard_rel_path(rel)?;
    require_md(rel)?;
    let (mut fm, body) = crate::frontmatter::parse(raw)?;
    fm.extend(set);
    add_tag(&mut fm, tag);
    let out = crate::frontmatter::serialize_over(raw, &fm, &format!("{prefix}{body}"))?;
    crate::notes::write_atomic(&vault_path.join(rel), out.as_bytes())
}

/// Set and/or remove frontmatter keys on a note, preserving the body.
pub(crate) fn update_frontmatter(
    vault_path: &Path,
    rel: &str,
    set: HashMap<String, serde_yaml::Value>,
    remove: Vec<String>,
) -> Result<()> {
    let rel = &guard_rel_path(rel)?;
    require_md(rel)?;
    let path = vault_path.join(rel);
    if !path.is_file() {
        bail!("note '{rel}' does not exist");
    }
    let raw = std::fs::read_to_string(&path)?;
    let (mut fm, body) = crate::frontmatter::parse(&raw)?;
    for key in &remove {
        fm.remove(key);
    }
    for (key, value) in set {
        fm.insert(key, value);
    }
    let out = crate::frontmatter::serialize_over(&raw, &fm, &body)?;
    hq_core::fs_atomic::write_atomic(&path, out.as_bytes())?;
    // Verify the write actually landed — `std::fs::write` returning `Ok`
    // is not proof the bytes on disk match what was requested (see
    // FEATURE-REQUESTS.md FR-007, which hit this same silent-write-loss
    // shape in `file_edit_batch`).
    let verify = std::fs::read_to_string(&path)?;
    if verify != out {
        bail!("frontmatter update to '{rel}' did not persist (read-back mismatch)");
    }
    Ok(())
}

/// Delete `_trash/YYYY-MM-DD/` folders older than `retention_days`.
/// Returns the number of dated folders removed.
pub fn purge_trash(vault_path: &Path, retention_days: i64) -> Result<u32> {
    let trash = vault_path.join(TRASH_DIR);
    let Ok(entries) = std::fs::read_dir(&trash) else {
        return Ok(0);
    };
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(retention_days);
    let mut removed = 0u32;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(date) = chrono::NaiveDate::parse_from_str(name, TRASH_DAY_FORMAT) else {
            continue;
        };
        if date >= cutoff {
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => removed += 1,
            Err(e) => tracing::warn!("could not empty old trash {}: {e}", path.display()),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(vault: &Path, rel: &str, text: &str) {
        let path = vault.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn setup() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let nb = tmp.path().join("Notebooks/Projects");
        std::fs::create_dir_all(&nb).unwrap();
        std::fs::write(
            nb.join("Alpha.md"),
            "# Alpha\n\nSee [[Beta]] and [[Gamma|the gamma note]].",
        )
        .unwrap();
        std::fs::write(nb.join("Beta.md"), "# Beta\n\nBody.").unwrap();
        tmp
    }

    #[test]
    fn a_note_can_change_only_its_case_where_the_disk_ignores_case() {
        let tmp = setup();
        let dir = tmp.path().join("Notebooks/Projects");
        let (beta, upper) = (dir.join("Beta.md"), dir.join("BETA.md"));
        assert!(!is_taken(&beta, &upper) || upper.exists());
        // Another note, and the note itself, are taken.
        assert!(is_taken(&beta, &dir.join("Alpha.md")));
        assert!(is_taken(&beta, &beta));
        // A second file that differs only in case is another note.
        if !upper.exists() {
            std::fs::write(&upper, "another").unwrap();
            assert!(is_taken(&beta, &upper));
        }
    }

    #[test]
    fn a_move_waits_for_a_writer_of_the_note() {
        let tmp = setup();
        let vault = tmp.path().to_path_buf();
        let rel = "Notebooks/Projects/Beta.md";
        let held = lock_note(rel);
        let mover = std::thread::spawn({
            let vault = vault.clone();
            move || move_note(&vault, rel, "Notebooks/Beta.md", false, None).unwrap()
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(vault.join(rel), "written under the lock").unwrap();
        drop(held);
        mover.join().unwrap();
        assert!(!vault.join(rel).exists());
        let moved = std::fs::read_to_string(vault.join("Notebooks/Beta.md")).unwrap();
        assert_eq!(moved, "written under the lock");
    }

    #[test]
    fn move_rewrites_inbound_wikilinks() {
        let tmp = setup();
        let report = move_note(
            tmp.path(),
            "Notebooks/Projects/Beta.md",
            "Notebooks/Projects/Archive/BetaRenamed.md",
            false,
            None,
        )
        .unwrap();
        assert_eq!(report.referrers, vec!["Notebooks/Projects/Alpha.md"]);
        assert_eq!(report.links_rewritten, 1);
        assert!(
            tmp.path()
                .join("Notebooks/Projects/Archive/BetaRenamed.md")
                .is_file()
        );
        let alpha =
            std::fs::read_to_string(tmp.path().join("Notebooks/Projects/Alpha.md")).unwrap();
        assert!(alpha.contains("[[BetaRenamed]]"));
    }

    fn read(vault: &Path, rel: &str) -> String {
        std::fs::read_to_string(vault.join(rel)).unwrap()
    }

    #[test]
    fn a_move_keeps_heading_path_markdown_and_embed_links() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        write(r, "Notebooks/Projects/Old.md", "# Old");
        write(
            r,
            "Notebooks/Linker.md",
            "[[Old#Goals|goals]] [[Projects/Old]] ![[Old]] [t](Projects/Old.md#Part) [[Other]]",
        );
        let report = move_note(
            r,
            "Notebooks/Projects/Old.md",
            "Notebooks/Archive/New Name.md",
            false,
            None,
        )
        .unwrap();
        assert_eq!(report.links_rewritten, 1);
        assert!(report.left.is_empty());
        assert_eq!(
            read(r, "Notebooks/Linker.md"),
            "[[New Name#Goals|goals]] [[Archive/New Name]] ![[New Name]] \
             [t](Archive/New%20Name.md#Part) [[Other]]"
        );
    }

    #[test]
    fn a_name_two_notes_share_is_left_alone_and_reported_not_mass_rewritten() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        write(r, "Notebooks/A/Plan.md", "a");
        write(r, "Notebooks/B/Plan.md", "b");
        write(r, "Notebooks/Linker.md", "see [[Plan]] and [[A/Plan]]");
        let report = move_note(
            r,
            "Notebooks/A/Plan.md",
            "Notebooks/A/Plan v2.md",
            false,
            None,
        )
        .unwrap();
        assert_eq!(
            read(r, "Notebooks/Linker.md"),
            "see [[Plan]] and [[A/Plan v2]]"
        );
        assert_eq!(report.left.len(), 1);
        assert_eq!(report.left[0].text, "[[Plan]]");
    }

    #[test]
    fn a_dry_run_lists_the_links_it_would_leave_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        write(r, "Notebooks/A/Plan.md", "a");
        write(r, "Notebooks/B/Plan.md", "b");
        write(r, "Notebooks/Linker.md", "see [[Plan]]");
        let report = move_note(
            r,
            "Notebooks/A/Plan.md",
            "Notebooks/A/Plan v2.md",
            true,
            None,
        )
        .unwrap();
        assert!(report.dry_run);
        assert_eq!(report.left.len(), 1);
        assert_eq!(read(r, "Notebooks/Linker.md"), "see [[Plan]]");
        assert!(r.join("Notebooks/A/Plan.md").is_file());
    }

    #[test]
    fn moving_a_folder_fixes_links_into_it_and_the_relative_links_of_what_moved() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        write(
            r,
            "Notebooks/Old/One.md",
            "[a](Two.md) [b](../Out.md) ![](pic.png)",
        );
        write(r, "Notebooks/Old/Two.md", "two");
        write(r, "Notebooks/Old/pic.png", "png");
        write(r, "Notebooks/Out.md", "[[Old/One]] [c](Old/Two.md) [[Two]]");
        write(r, "Notebooks/Deep/Er/Inside.md", "[x](../../Out.md)");
        let report = move_folder(r, "Notebooks/Old", "Notebooks/Deep/Er/New", false, None).unwrap();
        assert!(r.join("Notebooks/Deep/Er/New/One.md").is_file());
        assert!(r.join("Notebooks/Deep/Er/New/pic.png").is_file());
        assert_eq!(
            read(r, "Notebooks/Out.md"),
            "[[New/One]] [c](Deep/Er/New/Two.md) [[Two]]"
        );
        // `[[Old/One]]` was written with two segments, so `[[New/One]]` keeps that style.
        // One moved three folders down, so its `../Out.md` must climb four.
        assert_eq!(
            read(r, "Notebooks/Deep/Er/New/One.md"),
            "[a](Two.md) [b](../../../Out.md) ![](pic.png)"
        );
        assert_eq!(read(r, "Notebooks/Deep/Er/Inside.md"), "[x](../../Out.md)");
        assert_eq!(report.referrers, ["Notebooks/Out.md"]);
        assert_eq!(report.rewritten.len(), 2);
        assert!(report.left.is_empty());
    }

    #[test]
    fn dry_run_changes_nothing() {
        let tmp = setup();
        let report = move_note(
            tmp.path(),
            "Notebooks/Projects/Beta.md",
            "Notebooks/Beta2.md",
            true,
            None,
        )
        .unwrap();
        assert!(report.dry_run);
        assert_eq!(report.links_rewritten, 0);
        assert!(tmp.path().join("Notebooks/Projects/Beta.md").is_file());
        assert!(!tmp.path().join("Notebooks/Beta2.md").exists());
    }

    #[test]
    fn protected_prefixes_are_denied() {
        let tmp = setup();
        for bad in [
            "_system/SOUL.md",
            "_threads/cli.jsonl.md",
            "_data/x.md",
            "_trash/2026-01-01/x.md",
        ] {
            assert!(move_note(tmp.path(), bad, "Notebooks/x.md", true, None).is_err());
            assert!(trash_note(tmp.path(), bad, true).is_err());
        }
        assert!(guard_rel_path("../escape.md").is_err());
    }

    /// The same protected file written another way is still protected: a model that could
    /// replace `_system/SOUL.md` through `./_system/SOUL.md` would rewrite the system prompt of
    /// every later session.
    #[test]
    fn protected_folders_hold_however_the_path_is_spelled() {
        let tmp = setup();
        let sys = tmp.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("SOUL.md"), "# Soul").unwrap();
        for bad in [
            "./_system/SOUL.md",
            ".//./_system/SOUL.md",
            "_system//SOUL.md",
            "_System/SOUL.md",
            "./skills/x/SKILL.md",
            "Skills/x/SKILL.md",
            "_commands/deploy.md",
            "Agents/coder.md",
            "_mailboxes/relay/m.md",
        ] {
            assert!(
                move_note(tmp.path(), "Notebooks/Projects/Beta.md", bad, true, None).is_err(),
                "move to {bad}"
            );
            assert!(
                move_note(tmp.path(), bad, "Notebooks/x.md", true, None).is_err(),
                "move from {bad}"
            );
            assert!(trash_note(tmp.path(), bad, true).is_err(), "trash {bad}");
            assert!(
                update_frontmatter(tmp.path(), bad, HashMap::new(), vec![]).is_err(),
                "frontmatter {bad}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(sys.join("SOUL.md")).unwrap(),
            "# Soul"
        );
        // Ordinary notes still move however they are written.
        let report = move_note(
            tmp.path(),
            "./Notebooks/Projects/Beta.md",
            "Notebooks//Beta.md",
            false,
            None,
        )
        .unwrap();
        assert_eq!(report.from, "Notebooks/Projects/Beta.md");
        assert_eq!(report.to, "Notebooks/Beta.md");
        assert!(tmp.path().join("Notebooks/Beta.md").is_file());
    }

    #[test]
    fn restore_brings_a_note_back_and_never_replaces_one() {
        let tmp = setup();
        let trash = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        let listed = list_trash(tmp.path()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].original_path, "Notebooks/Projects/Beta.md");
        assert_eq!(listed[0].trash_path, trash);
        assert_eq!(listed[0].days_left, TRASH_RETENTION_DAYS);
        assert!(read_trashed(tmp.path(), &trash).is_ok());

        write(
            tmp.path(),
            "Notebooks/Projects/Beta.md",
            "a new note took the name",
        );
        let back = restore_note(tmp.path(), &trash).unwrap();
        assert_eq!(back.path, "Notebooks/Projects/Beta (restored).md");
        assert_eq!(back.original_path, "Notebooks/Projects/Beta.md");
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("Notebooks/Projects/Beta.md")).unwrap(),
            "a new note took the name"
        );
        assert!(list_trash(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn restore_goes_to_the_top_of_the_notes_when_its_folder_is_gone() {
        let tmp = setup();
        let trash = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        std::fs::remove_dir_all(tmp.path().join("Notebooks/Projects")).unwrap();
        let back = restore_note(tmp.path(), &trash).unwrap();
        assert_eq!(back.restored_to, RestoredTo::Vault);
        assert_eq!(back.path, "Notebooks/Beta.md");
        assert_eq!(back.original_path, "Notebooks/Projects/Beta.md");
        assert!(tmp.path().join("Notebooks/Beta.md").is_file());
        assert!(!tmp.path().join("Notebooks/Projects").exists());
    }

    #[test]
    fn restore_goes_to_the_nearest_surviving_folder() {
        let tmp = setup();
        write(tmp.path(), "Notebooks/Area/Deep/Gamma.md", "g");
        let trash = trash_note(tmp.path(), "Notebooks/Area/Deep/Gamma.md", false).unwrap();
        std::fs::remove_dir_all(tmp.path().join("Notebooks/Area/Deep")).unwrap();
        let back = restore_note(tmp.path(), &trash).unwrap();
        assert_eq!(back.restored_to, RestoredTo::Folder);
        assert_eq!(back.path, "Notebooks/Area/Gamma.md");
        assert_eq!(back.original_path, "Notebooks/Area/Deep/Gamma.md");
        assert!(!tmp.path().join("Notebooks/Area/Deep").exists());
    }

    #[test]
    fn restore_to_a_folder_that_exists_says_so() {
        let tmp = setup();
        let trash = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        let back = restore_note(tmp.path(), &trash).unwrap();
        assert_eq!(back.restored_to, RestoredTo::Original);
        assert_eq!(back.path, "Notebooks/Projects/Beta.md");
    }

    #[test]
    fn a_numbered_copy_restores_under_its_plain_name_and_a_real_number_stays() {
        let tmp = setup();
        trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        write(tmp.path(), "Notebooks/Projects/Beta.md", "second");
        let numbered = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        assert!(numbered.ends_with("Beta.1.md"));
        write(tmp.path(), "Notebooks/v2.1.md", "real number");
        let real = trash_note(tmp.path(), "Notebooks/v2.1.md", false).unwrap();

        assert_eq!(
            restore_note(tmp.path(), &numbered).unwrap().path,
            "Notebooks/Projects/Beta.md"
        );
        assert_eq!(
            restore_note(tmp.path(), &real).unwrap().path,
            "Notebooks/v2.1.md"
        );
    }

    #[test]
    fn restore_refuses_anything_but_a_real_note_from_notebooks_in_the_trash() {
        let tmp = setup();
        let day = chrono::Local::now().format(TRASH_DAY_FORMAT).to_string();
        write(tmp.path(), &format!("_trash/{day}/skills/evil.md"), "x");
        write(
            tmp.path(),
            &format!("_trash/{day}/nested-frontmatter/Notebooks/a.md"),
            "x",
        );
        write(tmp.path(), "Notebooks/live.md", "x");
        for bad in [
            "Notebooks/live.md".to_string(),
            format!("_trash/{day}/skills/evil.md"),
            format!("_trash/{day}/nested-frontmatter/Notebooks/a.md"),
            format!("_trash/{day}/../../Notebooks/live.md"),
            "_trash/not-a-day/Notebooks/live.md".to_string(),
            "/etc/hosts".to_string(),
            "../outside.md".to_string(),
            format!("_trash/{day}/Notebooks/missing.md"),
        ] {
            assert!(restore_note(tmp.path(), &bad).is_err(), "restore {bad}");
            assert!(read_trashed(tmp.path(), &bad).is_err(), "read {bad}");
        }
        assert!(list_trash(tmp.path()).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn restore_will_not_follow_a_link_into_a_protected_folder_or_out_of_the_trash() {
        let tmp = setup();
        let day = chrono::Local::now().format(TRASH_DAY_FORMAT).to_string();
        std::fs::create_dir_all(tmp.path().join("skills")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("skills"), tmp.path().join("Notebooks/link"))
            .unwrap();
        write(
            tmp.path(),
            &format!("_trash/{day}/Notebooks/link/evil.md"),
            "x",
        );
        let trash = format!("_trash/{day}/Notebooks/link/evil.md");
        assert!(restore_note(tmp.path(), &trash).is_err());
        assert!(!tmp.path().join("skills/evil.md").exists());

        write(tmp.path(), "Notebooks/secret.md", "x");
        let planted = format!("_trash/{day}/Notebooks/planted.md");
        std::os::unix::fs::symlink(
            tmp.path().join("Notebooks/secret.md"),
            tmp.path().join(&planted),
        )
        .unwrap();
        assert!(read_trashed(tmp.path(), &planted).is_err());
        assert!(restore_note(tmp.path(), &planted).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_move_or_a_delete_does_not_follow_a_link_out_of_the_vault() {
        let tmp = setup();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(outside.path().join("sub")).unwrap();
        std::fs::write(outside.path().join("theirs.md"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Notebooks/link")).unwrap();
        write(tmp.path(), "Notebooks/mine.md", "x");
        write(tmp.path(), "Notebooks/dir/n.md", "x");
        let (root, theirs) = (tmp.path(), "Notebooks/link/theirs.md");
        assert!(move_note(root, theirs, "Notebooks/got.md", false, None).is_err());
        assert!(
            move_note(
                root,
                "Notebooks/mine.md",
                "Notebooks/link/new.md",
                false,
                None
            )
            .is_err()
        );
        assert!(move_folder(root, "Notebooks/link/sub", "Notebooks/sub", false, None).is_err());
        assert!(move_folder(root, "Notebooks/dir", "Notebooks/link/dir", false, None).is_err());
        assert!(trash_note(root, theirs, false).is_err());
        assert!(outside.path().join("theirs.md").exists());
        assert!(!outside.path().join("new.md").exists() && !outside.path().join("dir").exists());
        assert!(root.join("Notebooks/mine.md").exists());
    }

    #[test]
    fn prepend_writes_body_and_keys_together_and_refuses_protected_folders() {
        let tmp = setup();
        write(tmp.path(), "Notebooks/n.md", "---\nkept: 1\n---\nbody");
        let raw = std::fs::read_to_string(tmp.path().join("Notebooks/n.md")).unwrap();
        let set = HashMap::from([("source_url".to_string(), "https://example.com".into())]);
        prepend_to_note(
            tmp.path(),
            "Notebooks/n.md",
            &raw,
            set.clone(),
            "saved",
            "top\n\n",
        )
        .unwrap();
        let out = std::fs::read_to_string(tmp.path().join("Notebooks/n.md")).unwrap();
        assert!(
            out.contains("kept: 1") && out.contains("source_url"),
            "{out}"
        );
        assert!(out.contains("top\n\nbody"), "{out}");
        assert!(out.contains("- saved"), "{out}");
        let mut fm: HashMap<String, serde_yaml::Value> =
            serde_yaml::from_str("tags: [2024, foo]").unwrap();
        add_tag(&mut fm, "saved");
        assert_eq!(
            fm["tags"],
            serde_yaml::from_str::<serde_yaml::Value>("[2024, foo, saved]").unwrap()
        );
        assert!(prepend_to_note(tmp.path(), "skills/x.md", "", set, "s", "t").is_err());
    }

    #[test]
    fn trash_moves_and_suffixes_duplicates() {
        let tmp = setup();
        let dest = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        assert!(tmp.path().join(&dest).is_file());
        assert!(!tmp.path().join("Notebooks/Projects/Beta.md").exists());

        std::fs::write(
            tmp.path().join("Notebooks/Projects/Beta.md"),
            "# Beta again",
        )
        .unwrap();
        let dest2 = trash_note(tmp.path(), "Notebooks/Projects/Beta.md", false).unwrap();
        assert_ne!(dest, dest2);
        assert!(tmp.path().join(&dest2).is_file());
    }

    #[test]
    fn frontmatter_set_and_remove_roundtrip() {
        let tmp = setup();
        let rel = "Notebooks/Projects/Beta.md";
        let mut set = HashMap::new();
        set.insert(
            "status".to_string(),
            serde_yaml::Value::String("active".into()),
        );
        update_frontmatter(tmp.path(), rel, set, vec![]).unwrap();
        let raw = std::fs::read_to_string(tmp.path().join(rel)).unwrap();
        assert!(raw.contains("status: active"));
        assert!(raw.contains("# Beta"));

        update_frontmatter(tmp.path(), rel, HashMap::new(), vec!["status".into()]).unwrap();
        let raw = std::fs::read_to_string(tmp.path().join(rel)).unwrap();
        assert!(!raw.contains("status: active"));
    }

    #[test]
    fn purge_removes_only_old_dated_folders() {
        let tmp = setup();
        let old = tmp.path().join("_trash/2020-01-01");
        let recent_date = chrono::Local::now().date_naive().format("%Y-%m-%d");
        let recent = tmp.path().join(format!("_trash/{recent_date}"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&recent).unwrap();
        let removed = purge_trash(tmp.path(), 30).unwrap();
        assert_eq!(removed, 1);
        assert!(!old.exists());
        assert!(recent.exists());
    }
}
