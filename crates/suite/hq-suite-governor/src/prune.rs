//! Prune: old dashboard snapshots and exact duplicate uploads.
//!
//! Two kinds of file pile up with nothing to retire them, and this module is the only thing that
//! retires them, only when asked, and only after showing what it would do:
//!
//! - **Snapshots.** `suite.dashboard_refresh` writes `Exports/<yyyy-mm>/<note>-<stamp>.pdf` and
//!   `.png` (and `.xlsx`, `.csv`, `.docx`, `.pptx` for its listed files) on every run and never
//!   overwrites. For each configured note and each format the
//!   newest [`DEFAULT_KEEP_SNAPSHOTS`] stay, and so does anything younger than
//!   [`DEFAULT_MIN_AGE_DAYS`]. Only files named after a dashboard in `suite.dashboard_refresh.notes`
//!   are looked at, so an export a person made by hand is never mistaken for a snapshot.
//! - **Duplicate uploads.** Files under `_media/<date>/` (chat relays) and `_media/web/<date>/`
//!   (the web chat) with exactly the same bytes. One copy stays: a copy something refers to, else
//!   the earliest. The others go only when nothing refers to them either.
//!
//! "Refers to" is deliberately wide: a note that names the file, or a chat message that does (the
//! caller supplies that half, since chat lives in the database). A scan that cannot be completed
//! removes nothing.
//!
//! Nothing is deleted. A removed file moves to the vault's own `_trash/<day>/`, where the 30-day
//! clean-up already applies and a person can put it back. Every move is appended to
//! [`LOG_REL`]. Dry run is the default; the caller must ask to apply.
//!
//! The clock comes in as a value; this crate never looks at it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hq_suite_store::fsx::sha256_file;
use hq_suite_store::{SuitePaths, trash};

/// Newest snapshots kept per dashboard and format.
pub const DEFAULT_KEEP_SNAPSHOTS: usize = 7;
/// Nothing younger than this is touched, whatever else is true of it.
pub const DEFAULT_MIN_AGE_DAYS: u32 = 7;
/// Where the removals are written, one JSON object per line. Under `_data`, which the vault keeps
/// from agents and its watcher.
pub const LOG_REL: &str = "_data/suite/prune-log.jsonl";

const EXPORTS_REL: &str = "Exports";
const MEDIA_REL: &str = "_media";
const WEB_UPLOADS_REL: &str = "_media/web";
/// Formats `suite.dashboard_refresh` writes: dashboard snapshots (pdf, png) and listed files.
const SNAPSHOT_EXTS: [&str; 6] = ["pdf", "png", "xlsx", "csv", "docx", "pptx"];
const NOTE_SCAN_SKIP: &[&str] = &["_media", "_trash", "_data"];
const MAX_NOTES_SCANNED: usize = 200_000;
const SECS_PER_DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct PruneSettings {
    /// Newest snapshots kept per dashboard and format.
    pub keep_snapshots: usize,
    /// Files younger than this many days are never touched.
    pub min_age_days: u32,
    /// The file stems the snapshot task gives each configured dashboard (its note's file name,
    /// cleaned). Empty means no snapshot is looked at.
    pub dashboards: Vec<String>,
}

impl Default for PruneSettings {
    fn default() -> Self {
        PruneSettings {
            keep_snapshots: DEFAULT_KEEP_SNAPSHOTS,
            min_age_days: DEFAULT_MIN_AGE_DAYS,
            dashboards: Vec::new(),
        }
    }
}

/// Whether something outside the vault's notes (the chat history) refers to a name. `None` means
/// it could not be told, which keeps the file.
pub trait Mentions {
    fn mentions(&self, needle: &str) -> Option<bool>;
}

/// For a caller with no chat history to ask, such as a test.
pub struct NoChat;

impl Mentions for NoChat {
    fn mentions(&self, _needle: &str) -> Option<bool> {
        Some(false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Snapshot,
    Duplicate,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Snapshot => "snapshot",
            Kind::Duplicate => "duplicate",
        }
    }
}

/// A file that would be (or was) moved to the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: Kind,
    pub rel: String,
    pub bytes: u64,
    /// Why it goes: the copy that stays, or the newer snapshots that do.
    pub because: String,
    /// The copy that stays, for a duplicate (compared byte for byte before the move).
    pub keeper: Option<String>,
}

/// What a pass found, or did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub candidates: Vec<Candidate>,
    /// Surplus files kept anyway because a note or a chat message refers to them.
    pub kept_referenced: u32,
    pub kept_referenced_bytes: u64,
    /// Why the pass skipped something it would otherwise have looked at.
    pub skipped: Vec<String>,
    /// Filled by [`apply`]: the paths actually moved, and any that failed with the reason.
    pub moved: Vec<String>,
    pub failed: Vec<String>,
}

impl Plan {
    pub fn bytes(&self) -> u64 {
        self.candidates.iter().map(|c| c.bytes).sum()
    }

    pub fn count(&self, kind: Kind) -> usize {
        self.candidates.iter().filter(|c| c.kind == kind).count()
    }

    pub fn bytes_of(&self, kind: Kind) -> u64 {
        self.candidates
            .iter()
            .filter(|c| c.kind == kind)
            .map(|c| c.bytes)
            .sum()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PruneError {
    #[error("cannot write the removal log, so nothing was removed: {0}")]
    Log(String),
}

// ---------------------------------------------------------------- finding

/// Reads the vault and says what a prune would remove. Changes nothing.
pub fn plan(
    paths: &SuitePaths,
    settings: &PruneSettings,
    chat: &dyn Mentions,
    now: SystemTime,
) -> Plan {
    let mut out = Plan::default();
    let mut found = Vec::new();
    find_snapshots(paths, settings, now, &mut found);
    find_duplicates(paths, settings, now, &mut found, &mut out);
    if found.is_empty() {
        return out;
    }
    let Some(notes) = scan_notes(paths.vault(), &found) else {
        out.skipped
            .push("the notes could not all be read, so nothing was considered".into());
        return out;
    };
    for cand in found {
        let name = cand.rel.rsplit('/').next().unwrap_or(&cand.rel).to_string();
        let answers = [chat.mentions(&cand.rel), chat.mentions(&name)];
        if notes.contains(&cand.rel) || answers.contains(&Some(true)) {
            out.kept_referenced += 1;
            out.kept_referenced_bytes += cand.bytes;
        } else if answers.contains(&None) {
            out.skipped
                .push(format!("{}: the chat history could not be read", cand.rel));
        } else {
            out.candidates.push(cand);
        }
    }
    out.candidates.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// What [`plan`] found, moved to the trash and logged. Each file is checked again just before it
/// moves; one that no longer matches stays and is listed under `failed`.
pub fn apply(paths: &SuitePaths, plan: &Plan, day: &str, at: &str) -> Result<Plan, PruneError> {
    let log_path = paths.vault().join(LOG_REL);
    if let Some(dir) = log_path.parent() {
        fs::create_dir_all(dir).map_err(|e| PruneError::Log(e.to_string()))?;
    }
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| PruneError::Log(e.to_string()))?;
    let mut done = plan.clone();
    done.moved.clear();
    done.failed.clear();
    for c in &plan.candidates {
        if let Err(why) = still_matches(paths, c) {
            done.failed.push(format!("{}: {why}", c.rel));
            continue;
        }
        let target = match trash::trash_target(paths, &c.rel, day) {
            Ok(t) => t,
            Err(e) => {
                done.failed.push(format!("{}: {e}", c.rel));
                continue;
            }
        };
        if let Err(e) = trash::move_to(paths, &c.rel, &target) {
            done.failed.push(format!("{}: {e}", c.rel));
            continue;
        }
        let line = serde_json::json!({
            "at": at,
            "kind": c.kind.label(),
            "path": c.rel,
            "trash": target,
            "bytes": c.bytes,
            "because": c.because,
            "kept": c.keeper,
        });
        writeln!(log, "{line}").map_err(|e| PruneError::Log(e.to_string()))?;
        done.moved.push(c.rel.clone());
    }
    Ok(done)
}

fn still_matches(paths: &SuitePaths, c: &Candidate) -> Result<(), String> {
    let abs = paths.resolve(&c.rel).map_err(|e| e.to_string())?;
    let meta = fs::symlink_metadata(&abs).map_err(|_| "it is gone".to_string())?;
    if !meta.is_file() || meta.len() != c.bytes {
        return Err("it changed since the report".into());
    }
    if let Some(keeper) = &c.keeper {
        let other = paths.resolve(keeper).map_err(|e| e.to_string())?;
        if !same_bytes(&abs, &other) {
            return Err("the copy that should stay is missing or different".into());
        }
    }
    Ok(())
}

/// Byte-for-byte comparison, not a hash, so "exact" means exact.
fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else {
        return false;
    };
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let na = read_full(&mut fa, &mut ba);
        let nb = read_full(&mut fb, &mut bb);
        match (na, nb) {
            (Ok(x), Ok(y)) if x == y && ba[..x] == bb[..y] => {
                if x == 0 {
                    return true;
                }
            }
            _ => return false,
        }
    }
}

fn read_full(f: &mut fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

fn old_enough(modified: SystemTime, now: SystemTime, min_age_days: u32) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age >= Duration::from_secs(u64::from(min_age_days) * SECS_PER_DAY))
}

// -------------------------------------------------------------- snapshots

/// `<stem>-<stamp>[-<n>].<ext>` as the snapshot task names it, split into the dashboard's stem
/// and a sort key (date, time of day, counter).
fn parse_snapshot(file_name: &str) -> Option<(String, String, (String, String, u32))> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    if !SNAPSHOT_EXTS.contains(&ext.as_str()) {
        return None;
    }
    let (core, counter) = match stem.rsplit_once('-') {
        Some((head, n))
            if (1..=3).contains(&n.len())
                && n.bytes().all(|b| b.is_ascii_digit())
                && split_stamp(head).is_some() =>
        {
            (head, n.parse().ok()?)
        }
        _ => (stem, 1u32),
    };
    let (dashboard, date, time) = split_stamp(core)?;
    Some((dashboard.to_string(), ext, (date, time, counter)))
}

/// `name-2026-11-20` or `name-2026-11-20-1530` into (`name`, date, time).
fn split_stamp(s: &str) -> Option<(&str, String, String)> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let (head, time) = match s.rsplit_once('-') {
        Some((h, t)) if t.len() == 4 && digits(t) && ends_with_date(h) => (h, t),
        _ => (s, "0000"),
    };
    if !ends_with_date(head) {
        return None;
    }
    let cut = head.len() - 10;
    let name = head[..cut].strip_suffix('-')?;
    (!name.is_empty()).then(|| (name, head[cut..].to_string(), time.to_string()))
}

fn ends_with_date(s: &str) -> bool {
    let Some(tail) = s.len().checked_sub(10).and_then(|i| s.get(i..)) else {
        return false;
    };
    let b = tail.as_bytes();
    b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn list_files(dir: &Path) -> Vec<(String, fs::Metadata)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let ft = e.file_type().ok()?;
            (ft.is_file() && !ft.is_symlink())
                .then(|| (e.file_name().to_string_lossy().into_owned(), m))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn subdirs(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn find_snapshots(
    paths: &SuitePaths,
    settings: &PruneSettings,
    now: SystemTime,
    found: &mut Vec<Candidate>,
) {
    if settings.dashboards.is_empty() {
        return;
    }
    let wanted: HashSet<&str> = settings.dashboards.iter().map(String::as_str).collect();
    type Key = (String, String);
    type Snap = ((String, String, u32), String, u64, SystemTime);
    let mut groups: BTreeMap<Key, Vec<Snap>> = BTreeMap::new();
    let root = paths.vault().join(EXPORTS_REL);
    for month in subdirs(&root) {
        for (name, meta) in list_files(&root.join(&month)) {
            let Some((dash, ext, order)) = parse_snapshot(&name) else {
                continue;
            };
            if !wanted.contains(dash.as_str()) {
                continue;
            }
            let rel = format!("{EXPORTS_REL}/{month}/{name}");
            let modified = meta.modified().unwrap_or(now);
            groups
                .entry((dash, ext))
                .or_default()
                .push((order, rel, meta.len(), modified));
        }
    }
    for ((dash, ext), mut snaps) in groups {
        // Newest first by the stamp in the name, which survives a restore that resets file times.
        snaps.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        if snaps.len() <= settings.keep_snapshots {
            continue;
        }
        let newest = snaps[0].1.clone();
        for (_, rel, bytes, modified) in snaps.into_iter().skip(settings.keep_snapshots) {
            if !old_enough(modified, now, settings.min_age_days) {
                continue;
            }
            found.push(Candidate {
                kind: Kind::Snapshot,
                rel,
                bytes,
                because: format!(
                    "older than the newest {} {dash} .{ext} snapshots (newest: {newest})",
                    settings.keep_snapshots
                ),
                keeper: None,
            });
        }
    }
}

// ------------------------------------------------------------- duplicates

struct Upload {
    rel: String,
    bytes: u64,
    modified: SystemTime,
}

fn is_day_dir(name: &str) -> bool {
    ends_with_date(name) && name.len() == 10
}

fn upload_files(paths: &SuitePaths) -> Vec<Upload> {
    let vault = paths.vault();
    let mut folders = Vec::new();
    for base in [MEDIA_REL, WEB_UPLOADS_REL] {
        for day in subdirs(&vault.join(base)) {
            if is_day_dir(&day) {
                folders.push(format!("{base}/{day}"));
            }
        }
    }
    let mut files = Vec::new();
    for folder in folders {
        for (name, meta) in list_files(&vault.join(&folder)) {
            if meta.len() == 0 {
                continue;
            }
            files.push(Upload {
                rel: format!("{folder}/{name}"),
                bytes: meta.len(),
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }
    files
}

fn find_duplicates(
    paths: &SuitePaths,
    settings: &PruneSettings,
    now: SystemTime,
    found: &mut Vec<Candidate>,
    out: &mut Plan,
) {
    let mut by_size: HashMap<u64, Vec<Upload>> = HashMap::new();
    for u in upload_files(paths) {
        by_size.entry(u.bytes).or_default().push(u);
    }
    let mut sizes: Vec<u64> = by_size
        .iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(s, _)| *s)
        .collect();
    sizes.sort_unstable();
    for size in sizes {
        let mut by_hash: BTreeMap<String, Vec<Upload>> = BTreeMap::new();
        for u in by_size.remove(&size).unwrap_or_default() {
            match paths.resolve(&u.rel).map(|p| sha256_file(&p)) {
                Ok(Ok((sha, _))) => by_hash.entry(sha).or_default().push(u),
                _ => out.skipped.push(format!("{}: it could not be read", u.rel)),
            }
        }
        for (_, mut group) in by_hash {
            if group.len() < 2 {
                continue;
            }
            // The earliest upload is the copy that stays; the rest are the extras.
            group.sort_by(|a, b| a.modified.cmp(&b.modified).then_with(|| a.rel.cmp(&b.rel)));
            let keeper = group[0].rel.clone();
            for extra in group.into_iter().skip(1) {
                if !old_enough(extra.modified, now, settings.min_age_days) {
                    continue;
                }
                found.push(Candidate {
                    kind: Kind::Duplicate,
                    rel: extra.rel,
                    bytes: extra.bytes,
                    because: format!("same bytes as {keeper}"),
                    keeper: Some(keeper.clone()),
                });
            }
        }
    }
}

// ---------------------------------------------------------------- notes

/// Every note's text, checked for the candidates' paths and file names. Returns the set of
/// candidate paths some note refers to, or `None` when any note or folder could not be read, in
/// which case nothing may be removed.
fn scan_notes(vault: &Path, found: &[Candidate]) -> Option<HashSet<String>> {
    let mut needles: Vec<(&str, &str)> = Vec::new();
    for c in found {
        let name = c.rel.rsplit('/').next().unwrap_or(&c.rel);
        needles.push((&c.rel, name));
    }
    let mut referenced = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![vault.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir).ok()?;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().ok()?;
            if ft.is_symlink() {
                return None;
            }
            if ft.is_dir() {
                let top = dir == vault && NOTE_SCAN_SKIP.contains(&name.as_str());
                if !top && !name.starts_with('.') && name != "node_modules" {
                    stack.push(e.path());
                }
            } else if ft.is_file() && name.ends_with(".md") {
                seen += 1;
                if seen > MAX_NOTES_SCANNED {
                    return None;
                }
                let text = fs::read_to_string(e.path()).ok()?;
                for (rel, short) in &needles {
                    if text.contains(short) || text.contains(rel) {
                        referenced.insert((*rel).to_string());
                    }
                }
            }
        }
    }
    Some(referenced)
}

#[cfg(test)]
mod tests;
