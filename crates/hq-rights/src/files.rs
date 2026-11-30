//! The file pass: walks the given roots without following a link, reads each regular file in
//! chunks and counts the name. It opens nothing for writing.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::backup_name::{has_backup_magic, is_backup_name};
use crate::needle::{Matcher, Needle, count_in};
use crate::places::Place;
use crate::report::{PlaceCount, Skipped};
use crate::roots::Roots;

const CHUNK: usize = 64 * 1024;
pub(crate) const MAX_DEPTH: usize = 64;

/// Which place a path under the vault belongs to, from its parts below the vault root.
fn vault_place(rel: &[&OsStr]) -> Place {
    let part = |i: usize| rel.get(i).and_then(|s| s.to_str()).unwrap_or("");
    match (part(0), part(1), part(2)) {
        ("_data", "books", "exchange") => Place::BooksExchange,
        ("_data", "books", "originals") => Place::BooksOriginals,
        ("_data", "books", "customers.md" | "ledger.md") if rel.len() == 3 => Place::BooksLedger,
        ("_data", "books", _) => Place::BooksTemp,
        ("_data", "spill", _) => Place::Spill,
        ("_data", "suite", _) => Place::Suite,
        ("_data", f, _) if f.starts_with("vault.db") => Place::Database,
        ("_media", "cas", _) => Place::Suite,
        ("_media", ..) => Place::Media,
        ("_threads", ..) => Place::Threads,
        ("_system", "outputs", _) => Place::Exports,
        ("_system", ..) => Place::SystemNotes,
        ("_graph", ..) => Place::Graph,
        ("_archive", ..) => Place::Archive,
        ("_trash", ..) => Place::Trash,
        ("_mailboxes" | "_events", ..) => Place::Mailboxes,
        ("Exports", ..) => Place::Exports,
        ("_embeddings", ..) => Place::EmbeddingDbs,
        ("Notebooks", "Projects", _) if part(3) == "Branding" => Place::BrandKits,
        ("Notebooks", ..) => Place::Notes,
        _ => Place::VaultOther,
    }
}

fn home_place(rel: &[&OsStr]) -> Place {
    match rel.first().and_then(|s| s.to_str()) {
        Some("logs") => Place::HomeLogs,
        Some("run") => Place::HomeRun,
        Some("search_state.db") => Place::SearchState,
        _ => Place::HomeOther,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Vault,
    Home,
    Logs,
}

pub(crate) fn place_of(kind: Kind, rel: &[&OsStr]) -> Place {
    match kind {
        Kind::Vault => vault_place(rel),
        Kind::Home => home_place(rel),
        Kind::Logs => Place::ServiceLogs,
    }
}

/// Incremental UTF-8 check, so a file is told apart as text or binary while it streams.
#[derive(Default)]
pub(crate) struct TextCheck {
    pending: Vec<u8>,
    scratch: Vec<u8>,
    binary: bool,
}

impl TextCheck {
    pub(crate) fn feed(&mut self, chunk: &[u8]) {
        if self.binary {
            return;
        }
        if chunk.contains(&0) {
            self.binary = true;
            return;
        }
        self.scratch.clear();
        self.scratch.extend_from_slice(&self.pending);
        self.scratch.extend_from_slice(chunk);
        match std::str::from_utf8(&self.scratch) {
            Ok(_) => self.pending.clear(),
            Err(e) if e.error_len().is_none() => {
                self.pending = self.scratch[e.valid_up_to()..].to_vec();
            }
            Err(_) => self.binary = true,
        }
    }

    pub(crate) fn is_binary(&self) -> bool {
        self.binary || !self.pending.is_empty()
    }
}

/// Reads one file, returning its match count and whether it is binary.
pub(crate) fn read_file(path: &Path, needle: &Needle) -> std::io::Result<(u64, bool)> {
    let mut file = fs::File::open(path)?;
    let mut matchers: Vec<Matcher> = needle
        .byte_spellings()
        .iter()
        .map(|v| Matcher::new(v))
        .collect();
    let mut check = TextCheck::default();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for m in &mut matchers {
            m.feed(&buf[..n]);
        }
        check.feed(&buf[..n]);
    }
    Ok((matchers.iter().map(|m| m.count).sum(), check.is_binary()))
}

pub(crate) struct FileScan {
    pub counts: BTreeMap<Place, PlaceCount>,
    pub backups_skipped: u64,
    pub skipped: Skipped,
}

/// The roots that exist, resolved, each once. A missing one is counted in `skipped`.
pub(crate) fn resolve_roots(roots: &Roots, skipped: &mut Skipped) -> Vec<(Kind, PathBuf)> {
    let mut jobs: Vec<(Kind, &Path)> = vec![(Kind::Vault, roots.vault.as_path())];
    if let Some(h) = &roots.hq_home {
        jobs.push((Kind::Home, h));
    }
    jobs.extend(roots.log_dirs.iter().map(|d| (Kind::Logs, d.as_path())));
    let mut resolved: Vec<(Kind, PathBuf)> = Vec::new();
    for (kind, root) in jobs {
        match fs::canonicalize(root) {
            Ok(c) if resolved.iter().any(|(_, r)| *r == c) => {}
            Ok(c) => resolved.push((kind, c)),
            Err(_) => skipped.roots_missing += 1,
        }
    }
    resolved
}

pub(crate) fn scan_files(roots: &Roots, needle: &Needle, counted: &[Place]) -> FileScan {
    let mut out = FileScan {
        counts: counted.iter().map(|p| (*p, PlaceCount::new(*p))).collect(),
        backups_skipped: 0,
        skipped: Skipped::default(),
    };
    let resolved = resolve_roots(roots, &mut out.skipped);
    // A root inside another is walked on its own, and left out of the outer walk, so nothing is
    // counted twice and memory does not grow with the number of files.
    let all: Vec<PathBuf> = resolved.iter().map(|(_, r)| r.clone()).collect();
    for (kind, root) in resolved {
        walk(kind, root, &all, needle, &mut out);
    }
    out
}

fn walk(kind: Kind, root: PathBuf, roots: &[PathBuf], needle: &Needle, out: &mut FileScan) {
    let mut stack: Vec<(PathBuf, Vec<std::ffi::OsString>, usize)> = vec![(root, Vec::new(), 0)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            out.skipped.dirs_unreadable += 1;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                out.skipped.entries_unreadable += 1;
                continue;
            };
            let name = entry.file_name();
            let mut child_rel = rel.clone();
            child_rel.push(name.clone());
            let parts: Vec<&OsStr> = child_rel.iter().map(|s| s.as_os_str()).collect();
            let place = place_of(kind, &parts);
            let path = dir.join(&name);
            // Skipped only when it really is a backup archive: a file merely named like one is read.
            if name.to_str().is_some_and(is_backup_name) && has_backup_magic(&path) {
                out.backups_skipped += 1;
                continue;
            }
            let count = out
                .counts
                .entry(place)
                .or_insert_with(|| PlaceCount::new(place));
            if count_in(needle, &name.to_string_lossy()) > 0 {
                count.names_with_name += 1;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                out.skipped.entries_unreadable += 1;
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                count.links_not_followed += 1;
            } else if ft.is_dir() {
                if roots.contains(&path) {
                    continue;
                }
                if depth < MAX_DEPTH {
                    stack.push((path, child_rel, depth + 1));
                } else {
                    out.skipped.depth_cut += 1;
                }
            } else if ft.is_file() {
                count.files_scanned += 1;
                match read_file(&path, needle) {
                    Ok((0, _)) => {}
                    Ok((n, false)) => {
                        count.text_files_with_name += 1;
                        count.text_matches += n;
                    }
                    Ok((n, true)) => {
                        count.binary_files_with_name += 1;
                        count.binary_matches += n;
                    }
                    Err(_) => count.files_unreadable += 1,
                }
            } else {
                out.skipped.not_regular += 1;
            }
        }
    }
}
