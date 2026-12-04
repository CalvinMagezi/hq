//! A read-only look at the storage the governor does not manage: `Exports/` and the uploads in
//! `_media/<date>/` and `_media/web/<date>/`.
//!
//! [`storage_report`] counts them by folder, finds exact duplicates by hash and finds dashboard
//! snapshots beyond the newest [`KEEP_SNAPSHOTS`] per note. It deletes nothing and moves nothing;
//! pruning and removing duplicates are separate decisions for the owner. The picture store
//! (`_media/cas`) is the governor's own and is left out here, because [`crate::Report`] counts it.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use hq_suite_store::SuitePaths;
use hq_suite_store::fsx::sha256_file;
use serde::Serialize;

use crate::{Report, mib, report};

/// Dashboard snapshots kept per note and format before the report calls the rest surplus.
pub const KEEP_SNAPSHOTS: usize = 7;

const EXPORTS: &str = "Exports";
const MEDIA: &str = "_media";
/// The picture store, inside `_media`, which `Report::media_bytes` already counts.
const CAS: &str = "cas";
const WEB: &str = "web";

/// Which kind of storage a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    /// `Exports/`: files made for the owner to keep or send.
    Exports,
    /// `_media/<date>/`: attachments that arrived through a chat relay.
    ChatUploads,
    /// `_media/web/`: uploads from the web or phone app.
    WebUploads,
}

/// What one folder holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderUse {
    pub folder: String,
    pub area: Area,
    pub files: u64,
    pub bytes: u64,
}

/// Files with the same bytes. `files` is sorted by path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DuplicateGroup {
    pub sha256: String,
    pub bytes_each: u64,
    pub files: Vec<String>,
}

impl DuplicateGroup {
    /// What removing all but one copy would free.
    pub fn extra_bytes(&self) -> u64 {
        self.bytes_each * (self.files.len() as u64 - 1)
    }
}

/// The snapshots of one note in one format that are older than the newest [`KEEP_SNAPSHOTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SnapshotGroup {
    /// The note's file name stem as the snapshots carry it.
    pub note: String,
    /// `pdf` or `png`.
    pub format: String,
    /// How many snapshots of it exist.
    pub total: usize,
    /// The surplus, oldest first.
    pub surplus: Vec<String>,
    pub surplus_bytes: u64,
}

/// What the storage report found. Nothing in it has been changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StorageReport {
    /// What the governor manages (the same numbers its budget uses).
    pub managed: Report,
    pub exports_bytes: u64,
    pub chat_upload_bytes: u64,
    pub web_upload_bytes: u64,
    /// Every folder with files in it, biggest first.
    pub folders: Vec<FolderUse>,
    pub duplicates: Vec<DuplicateGroup>,
    /// What removing every duplicate but one per group would free.
    pub duplicate_bytes: u64,
    pub snapshots: Vec<SnapshotGroup>,
    /// What removing the surplus snapshots would free.
    pub snapshot_bytes: u64,
    /// False if a folder or file could not be read, so the numbers may be short.
    pub complete: bool,
}

impl StorageReport {
    /// Everything the governor does not manage, in bytes.
    pub fn unmanaged_bytes(&self) -> u64 {
        self.exports_bytes + self.chat_upload_bytes + self.web_upload_bytes
    }

    fn bytes_of(&self, area: Area) -> u64 {
        match area {
            Area::Exports => self.exports_bytes,
            Area::ChatUploads => self.chat_upload_bytes,
            Area::WebUploads => self.web_upload_bytes,
        }
    }
}

struct Entry {
    rel: String,
    bytes: u64,
    area: Area,
}

fn area_of(rel: &str) -> Area {
    if rel.starts_with(&format!("{EXPORTS}/")) {
        Area::Exports
    } else if rel.starts_with(&format!("{MEDIA}/{WEB}/")) {
        Area::WebUploads
    } else {
        Area::ChatUploads
    }
}

/// Every regular file under `Exports/` and `_media/` (except the picture store). Links are not
/// followed. A part that cannot be read makes the second value false.
fn walk(vault: &Path) -> (Vec<Entry>, bool) {
    let mut out = Vec::new();
    let mut complete = true;
    for root in [EXPORTS, MEDIA] {
        // `read_dir` follows a link, so a linked root is refused here, as the folders below are.
        match fs::symlink_metadata(vault.join(root)) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                complete = false;
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        }
        let mut stack = vec![(vault.join(root), root.to_string())];
        while let Some((dir, rel_dir)) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                // A vault that has no such folder yet is not a problem.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            for e in entries {
                let Ok(e) = e else {
                    complete = false;
                    continue;
                };
                let name = e.file_name().to_string_lossy().into_owned();
                let rel = format!("{rel_dir}/{name}");
                if rel == format!("{MEDIA}/{CAS}") {
                    continue;
                }
                let Ok(meta) = fs::symlink_metadata(e.path()) else {
                    complete = false;
                    continue;
                };
                if meta.is_dir() {
                    stack.push((e.path(), rel));
                } else if meta.is_file() {
                    out.push(Entry {
                        area: area_of(&rel),
                        rel,
                        bytes: meta.len(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    (out, complete)
}

fn folders(entries: &[Entry]) -> Vec<FolderUse> {
    let mut by_folder: BTreeMap<&str, FolderUse> = BTreeMap::new();
    for e in entries {
        let folder = e.rel.rsplit_once('/').map_or(e.rel.as_str(), |(f, _)| f);
        let slot = by_folder.entry(folder).or_insert_with(|| FolderUse {
            folder: folder.to_string(),
            area: e.area,
            files: 0,
            bytes: 0,
        });
        slot.files += 1;
        slot.bytes += e.bytes;
    }
    let mut v: Vec<FolderUse> = by_folder.into_values().collect();
    v.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.folder.cmp(&b.folder)));
    v
}

/// Groups of files with identical content. Only files of equal size are read, so a vault with
/// few look-alikes costs few reads.
fn duplicates(paths: &SuitePaths, entries: &[Entry], complete: &mut bool) -> Vec<DuplicateGroup> {
    let mut by_size: BTreeMap<u64, Vec<&Entry>> = BTreeMap::new();
    for e in entries.iter().filter(|e| e.bytes > 0) {
        by_size.entry(e.bytes).or_default().push(e);
    }
    let mut by_hash: BTreeMap<String, DuplicateGroup> = BTreeMap::new();
    for (size, same) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
        for e in same {
            let Ok(path) = paths.resolve(&e.rel) else {
                *complete = false;
                continue;
            };
            match sha256_file(&path) {
                // A file that changed while it was read is not compared.
                Ok((sha, len)) if len == size => by_hash
                    .entry(sha.clone())
                    .or_insert_with(|| DuplicateGroup {
                        sha256: sha,
                        bytes_each: size,
                        files: Vec::new(),
                    })
                    .files
                    .push(e.rel.clone()),
                _ => *complete = false,
            }
        }
    }
    let mut groups: Vec<DuplicateGroup> = by_hash
        .into_values()
        .filter(|g| g.files.len() > 1)
        .collect();
    groups.sort_by(|a, b| {
        b.extra_bytes()
            .cmp(&a.extra_bytes())
            .then_with(|| a.sha256.cmp(&b.sha256))
    });
    groups
}

/// A snapshot's name taken apart: the note's stem and the order key (date, time, repeat number).
type SnapshotKey = (String, (String, u32, u32));

fn all_digits(s: &str, len: std::ops::RangeInclusive<usize>) -> bool {
    len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// `<note>-<yyyy-mm-dd>[-<hhmm>][-<n>]`, which is how the dashboard refresh and the unique-name
/// rule write a snapshot, with the extension already removed.
fn parse_snapshot_stem(stem: &str) -> Option<SnapshotKey> {
    let parts: Vec<&str> = stem.split('-').collect();
    // How many parts follow the date: none, a time or a repeat number, or both.
    for extra in 0..=2usize {
        let end = parts.len().checked_sub(extra)?;
        let (tail, date) = (&parts[end..], end.checked_sub(3)?);
        let (time, repeat) = match tail {
            [] => (0, 1),
            [t] if all_digits(t, 4..=4) => (t.parse().ok()?, 1),
            [r] if all_digits(r, 1..=3) => (0, r.parse().ok()?),
            [t, r] if all_digits(t, 4..=4) && all_digits(r, 1..=3) => {
                (t.parse().ok()?, r.parse().ok()?)
            }
            _ => continue,
        };
        let d = &parts[date..end];
        if date >= 1
            && all_digits(d[0], 4..=4)
            && all_digits(d[1], 2..=2)
            && all_digits(d[2], 2..=2)
        {
            let note = parts[..date].join("-");
            return Some((note, (d.join("-"), time, repeat)));
        }
    }
    None
}

fn snapshots(entries: &[Entry]) -> Vec<SnapshotGroup> {
    type Member<'a> = ((String, u32, u32), &'a Entry);
    let mut groups: BTreeMap<(String, String), Vec<Member<'_>>> = BTreeMap::new();
    for e in entries.iter().filter(|e| e.area == Area::Exports) {
        let Some(file) = e.rel.rsplit('/').next() else {
            continue;
        };
        let Some((stem, ext)) = file.rsplit_once('.') else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if ext != "pdf" && ext != "png" {
            continue;
        }
        if let Some((note, key)) = parse_snapshot_stem(stem) {
            groups.entry((note, ext)).or_default().push((key, e));
        }
    }
    let mut out = Vec::new();
    for ((note, format), mut members) in groups {
        if members.len() <= KEEP_SNAPSHOTS {
            continue;
        }
        // Oldest first; the newest KEEP_SNAPSHOTS stay out of the surplus.
        members.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.rel.cmp(&b.1.rel)));
        let total = members.len();
        let surplus: Vec<&Entry> = members[..total - KEEP_SNAPSHOTS]
            .iter()
            .map(|(_, e)| *e)
            .collect();
        out.push(SnapshotGroup {
            note,
            format,
            total,
            surplus_bytes: surplus.iter().map(|e| e.bytes).sum(),
            surplus: surplus.iter().map(|e| e.rel.clone()).collect(),
        });
    }
    out.sort_by(|a, b| {
        b.surplus_bytes
            .cmp(&a.surplus_bytes)
            .then_with(|| a.note.cmp(&b.note))
    });
    out
}

/// Counts `Exports/` and the uploads by folder and finds what could be freed. Changes nothing.
pub fn storage_report(paths: &SuitePaths) -> StorageReport {
    let (entries, mut complete) = walk(paths.vault());
    let mut r = StorageReport {
        managed: report(paths),
        ..StorageReport::default()
    };
    for e in &entries {
        match e.area {
            Area::Exports => r.exports_bytes += e.bytes,
            Area::ChatUploads => r.chat_upload_bytes += e.bytes,
            Area::WebUploads => r.web_upload_bytes += e.bytes,
        }
    }
    r.folders = folders(&entries);
    r.duplicates = duplicates(paths, &entries, &mut complete);
    r.duplicate_bytes = r.duplicates.iter().map(DuplicateGroup::extra_bytes).sum();
    r.snapshots = snapshots(&entries);
    r.snapshot_bytes = r.snapshots.iter().map(|g| g.surplus_bytes).sum();
    r.complete = complete;
    r
}

const FOLDERS_SHOWN: usize = 5;
const SETS_SHOWN: usize = 5;

fn files_word(n: u64) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    }
}

/// The report in the words shown to a person.
pub fn describe_storage(r: &StorageReport) -> String {
    let mut lines = Vec::new();
    let count = |area: Area| {
        r.folders
            .iter()
            .filter(|f| f.area == area)
            .map(|f| f.files)
            .sum::<u64>()
    };
    lines.push(
        "Also in your vault, and not counted against the limit above or removed by tidying:".into(),
    );
    for (label, area) in [
        ("Exports", Area::Exports),
        ("Chat uploads (_media/<date>)", Area::ChatUploads),
        ("Web uploads (_media/web)", Area::WebUploads),
    ] {
        lines.push(format!(
            "  {label}: {}, {}",
            files_word(count(area)),
            mib(r.bytes_of(area))
        ));
    }
    if !r.folders.is_empty() {
        lines.push("Biggest folders:".into());
        for f in r.folders.iter().take(FOLDERS_SHOWN) {
            lines.push(format!(
                "  {}: {}, {}",
                f.folder,
                files_word(f.files),
                mib(f.bytes)
            ));
        }
        if r.folders.len() > FOLDERS_SHOWN {
            lines.push(format!(
                "  and {} more folders",
                r.folders.len() - FOLDERS_SHOWN
            ));
        }
    }
    if r.duplicates.is_empty() {
        lines.push("Exact duplicates: none found.".into());
    } else {
        let copies: usize = r.duplicates.iter().map(|g| g.files.len() - 1).sum();
        lines.push(format!(
            "Exact duplicates: {} set(s) with {copies} extra copies. Removing the extras would free {}.",
            r.duplicates.len(),
            mib(r.duplicate_bytes)
        ));
        for g in r.duplicates.iter().take(SETS_SHOWN) {
            lines.push(format!(
                "  {} each: {}",
                mib(g.bytes_each),
                g.files.join(", ")
            ));
        }
        if r.duplicates.len() > SETS_SHOWN {
            lines.push(format!(
                "  and {} more sets",
                r.duplicates.len() - SETS_SHOWN
            ));
        }
    }
    if r.snapshots.is_empty() {
        lines.push(format!(
            "Dashboard snapshots: no note has more than {KEEP_SNAPSHOTS} of one format."
        ));
    } else {
        let surplus: usize = r.snapshots.iter().map(|g| g.surplus.len()).sum();
        lines.push(format!(
            "Dashboard snapshots beyond the newest {KEEP_SNAPSHOTS} per note: {surplus} file(s). Removing them would free {}.",
            mib(r.snapshot_bytes)
        ));
        for g in r.snapshots.iter().take(SETS_SHOWN) {
            lines.push(format!(
                "  {} ({}): {} kept of {}",
                g.note, g.format, KEEP_SNAPSHOTS, g.total
            ));
        }
    }
    if !r.complete {
        lines
            .push("Some folders or files could not be read, so these numbers may be short.".into());
    }
    lines.push("Nothing was removed. Only you decide whether any of it goes.".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests;
