//! A read-only list a person can act on: where a name sits, as something they can open, edit or
//! delete themselves. Nothing is changed. The list holds the name's surroundings (paths contain
//! the name), so it is returned in memory only: no `Serialize`, a `Debug` that prints counts, and
//! nothing here writes it anywhere.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::backup_name::{has_backup_magic, is_backup_name};
use crate::error::Result;
use crate::files::{MAX_DEPTH, TextCheck, place_of, read_file, resolve_roots};
use crate::locate_db;
use crate::needle::{Needle, word_hits};
use crate::places::Place;
use crate::report::{DatabaseCount, Skipped};
use crate::roots::Roots;

/// Most items kept in the list. Past it the list is cut and says so.
pub const MAX_ITEMS: usize = 200;
/// Text files up to this size are read whole so word boundaries can be checked.
const MAX_TEXT_BYTES: u64 = 8 * 1024 * 1024;

/// What the person can open or delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Thing {
    /// A file or folder: `path` is relative to its root.
    File,
    /// A note in the vault: `id` is its vault-relative path.
    Note,
    /// A chat thread: `id` is the thread id.
    ChatThread,
    /// A memory: `id` is its number.
    Memory,
    /// A task: `id` is its display id.
    Task,
    /// A reminder: `id` is its id.
    Reminder,
}

/// Which root a relative path is under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootKind {
    Vault,
    HqHome,
    LogFolder,
}

/// One thing that holds the name. Sensitive: the path or id can contain it.
#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub thing: Thing,
    pub place: Place,
    root: Option<RootKind>,
    path: Option<PathBuf>,
    id: Option<String>,
    /// The file is binary: the name was found as raw bytes, not as words.
    pub binary: bool,
    /// Only the file's own name holds it, not its content.
    pub name_only: bool,
}

impl Item {
    pub fn root(&self) -> Option<RootKind> {
        self.root
    }
    /// For a file: its path relative to `root()`.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
    /// For a database thing: what to open or delete (a note path, thread id, memory number...).
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Item")
            .field("thing", &self.thing)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

#[derive(PartialEq, Eq, Hash)]
struct Key(Thing, Place, Option<RootKind>, String);

/// Collects what the two passes find.
#[derive(Default)]
pub(crate) struct Sink {
    items: Vec<Item>,
    index: HashMap<Key, usize>,
    truncated: bool,
    pub(crate) listed_hits: u64,
    pub(crate) inside_word_hits: u64,
    pub(crate) not_editable_hits: u64,
}

impl Sink {
    /// A hit in a place the person can edit. Whole-word hits make or extend an item; hits inside a
    /// longer word are counted only.
    pub(crate) fn editable(&mut self, item: Item, whole: u64, inside: u64) {
        self.inside_word_hits += inside;
        if whole == 0 {
            return;
        }
        self.listed_hits += whole;
        let key = Key(
            item.thing,
            item.place,
            item.root,
            item.id
                .clone()
                .or_else(|| item.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
                .unwrap_or_default(),
        );
        if let Some(&i) = self.index.get(&key) {
            let have = &mut self.items[i];
            have.name_only &= item.name_only;
            have.binary |= item.binary;
            return;
        }
        if self.items.len() >= MAX_ITEMS {
            self.truncated = true;
            return;
        }
        self.index.insert(key, self.items.len());
        self.items.push(item);
    }

    /// A hit in a row or file nobody can edit: counted, never listed.
    pub(crate) fn not_editable(&mut self, whole: u64, inside: u64) {
        self.not_editable_hits += whole;
        self.inside_word_hits += inside;
    }
}

pub(crate) fn db_item(thing: Thing, place: Place, id: String) -> Item {
    Item {
        thing,
        place,
        root: None,
        path: None,
        id: Some(id),
        binary: false,
        name_only: false,
    }
}

/// Where a name is, as a list to act on. Held in memory only.
pub struct Located {
    items: Vec<Item>,
    truncated: bool,
    listed_hits: u64,
    inside_word_hits: u64,
    not_editable_hits: u64,
    /// Backup archives met and not opened (real ones, by their header).
    pub backup_files: u64,
    /// What the file walk did not look at.
    pub skipped: Skipped,
    /// Files that could not be read.
    pub files_unreadable: u64,
    /// Links met and not followed: whatever they lead to was not looked at.
    pub links_not_followed: u64,
    /// The table pass: what was and was not read.
    pub database: DatabaseCount,
}

impl Located {
    /// Things the person can open or delete that hold the name as a whole word, at most
    /// [`MAX_ITEMS`]. A cut list ([`Located::truncated`]) is never complete.
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn truncated(&self) -> bool {
        self.truncated
    }
    /// Whole-word occurrences in places the person can edit, including those past the cut.
    pub fn listed_hits(&self) -> u64 {
        self.listed_hits
    }
    /// Occurrences inside longer words ("Ann" in "annual"), anywhere. Not listed, never dropped.
    pub fn inside_word_hits(&self) -> u64 {
        self.inside_word_hits
    }
    /// Whole-word occurrences in rows or files nobody can edit (indexes, embeddings, audit rows).
    pub fn not_editable_hits(&self) -> u64 {
        self.not_editable_hits
    }
    pub fn total_found(&self) -> u64 {
        self.listed_hits + self.inside_word_hits + self.not_editable_hits
    }
    /// True when every root, folder, file and table was looked at, ignoring any cut of the list.
    pub fn looked_everywhere(&self) -> bool {
        self.skipped == Skipped::default() && self.files_unreadable == 0 && self.database.complete()
    }
    /// A cut list is never complete.
    pub fn complete(&self) -> bool {
        self.looked_everywhere() && !self.truncated
    }
}

impl fmt::Debug for Located {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Located")
            .field("items", &self.items.len())
            .field("truncated", &self.truncated)
            .field("listed_hits", &self.listed_hits)
            .field("inside_word_hits", &self.inside_word_hits)
            .field("not_editable_hits", &self.not_editable_hits)
            .finish_non_exhaustive()
    }
}

/// Databases, indexes, logs and run state are not something the person edits: counted only.
fn file_editable(place: Place) -> bool {
    !matches!(
        place,
        Place::Database
            | Place::EmbeddingDbs
            | Place::SearchState
            | Place::ServiceLogs
            | Place::HomeLogs
            | Place::HomeRun
    )
}

fn root_kind(kind: crate::files::Kind) -> RootKind {
    match kind {
        crate::files::Kind::Vault => RootKind::Vault,
        crate::files::Kind::Home => RootKind::HqHome,
        crate::files::Kind::Logs => RootKind::LogFolder,
    }
}

/// Lists where `name` is under `roots`. Read only; see the module comment for what it holds.
pub fn locate(roots: &Roots, name: &str) -> Result<Located> {
    let needle = Needle::new(name)?;
    let mut sink = Sink::default();
    let mut skipped = Skipped::default();
    let mut backup_files = 0;
    let mut files_unreadable = 0;
    let mut links = 0;
    let resolved = resolve_roots(roots, &mut skipped);
    let all: Vec<PathBuf> = resolved.iter().map(|(_, r)| r.clone()).collect();
    for (kind, root) in resolved {
        walk(
            kind,
            root,
            &all,
            &needle,
            &mut sink,
            &mut skipped,
            &mut backup_files,
            &mut files_unreadable,
            &mut links,
        );
    }
    let database = match &roots.database {
        Some(path) => locate_db::locate_database(path, &needle, &mut sink)?,
        None => DatabaseCount::default(),
    };
    Ok(Located {
        items: sink.items,
        truncated: sink.truncated,
        listed_hits: sink.listed_hits,
        inside_word_hits: sink.inside_word_hits,
        not_editable_hits: sink.not_editable_hits,
        backup_files,
        skipped,
        files_unreadable,
        links_not_followed: links,
        database,
    })
}

#[allow(clippy::too_many_arguments)]
fn walk(
    kind: crate::files::Kind,
    root: PathBuf,
    roots: &[PathBuf],
    needle: &Needle,
    sink: &mut Sink,
    skipped: &mut Skipped,
    backups: &mut u64,
    unreadable: &mut u64,
    links: &mut u64,
) {
    let mut stack: Vec<(PathBuf, Vec<OsString>, usize)> = vec![(root, Vec::new(), 0)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            skipped.dirs_unreadable += 1;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                skipped.entries_unreadable += 1;
                continue;
            };
            let name = entry.file_name();
            let mut child_rel = rel.clone();
            child_rel.push(name.clone());
            let parts: Vec<&std::ffi::OsStr> = child_rel.iter().map(|s| s.as_os_str()).collect();
            let place = place_of(kind, &parts);
            let path = dir.join(&name);
            if name.to_str().is_some_and(is_backup_name) && has_backup_magic(&path) {
                *backups += 1;
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                skipped.entries_unreadable += 1;
                continue;
            };
            let ft = meta.file_type();
            let rel_path: PathBuf = child_rel.iter().collect();
            let mut item = Item {
                thing: Thing::File,
                place,
                root: Some(root_kind(kind)),
                path: Some(rel_path),
                id: None,
                binary: false,
                name_only: true,
            };
            let (whole, inside) = word_hits(needle, &name.to_string_lossy());
            if file_editable(place) {
                sink.editable(item.clone(), whole, inside);
            } else {
                sink.not_editable(whole, inside);
            }
            if ft.is_symlink() {
                *links += 1;
                continue;
            }
            if ft.is_dir() {
                if roots.contains(&path) {
                    continue;
                }
                if depth < MAX_DEPTH {
                    stack.push((path, child_rel, depth + 1));
                } else {
                    skipped.depth_cut += 1;
                }
            } else if ft.is_file() {
                match file_hits(&path, meta.len(), needle) {
                    Ok(None) => {}
                    Ok(Some((whole, inside, binary))) => {
                        item.name_only = false;
                        item.binary = binary;
                        if file_editable(place) {
                            sink.editable(item, whole, inside);
                        } else {
                            sink.not_editable(whole, inside);
                        }
                    }
                    Err(_) => *unreadable += 1,
                }
            } else {
                skipped.not_regular += 1;
            }
        }
    }
}

/// (whole-word hits, inside-word hits, binary) for one file, or `None` when it holds nothing.
/// A binary or large file is read as raw bytes with no word check, so every hit counts as whole.
fn file_hits(path: &Path, len: u64, needle: &Needle) -> std::io::Result<Option<(u64, u64, bool)>> {
    if len <= MAX_TEXT_BYTES {
        let bytes = fs::read(path)?;
        let mut check = TextCheck::default();
        check.feed(&bytes);
        if !check.is_binary() {
            let text = String::from_utf8_lossy(&bytes);
            let (whole, inside) = word_hits(needle, &text);
            return Ok((whole + inside > 0).then_some((whole, inside, false)));
        }
    }
    let (n, binary) = read_file(path, needle)?;
    Ok((n > 0).then_some((n, 0, binary)))
}
