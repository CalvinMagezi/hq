//! Who links to a note, answered from the link index (`hq_db::note_index::links`).
//!
//! The index only says which notes a link could mean. What it does mean is decided here by the
//! grammar and resolution every other part of HQ uses (`hq_vault::links`), over every note's path
//! and aliases, so the answer is the one a read of the whole vault gives. The difference is what
//! gets read: the notes the index points at, and any file that changed since it was indexed.
//! Without a finished index (no database, or before the first full pass) every note is read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use hq_db::Database;
use hq_db::note_index::links as index;
use hq_vault::links::{NoteInput, NoteSet, Resolution, Syntax, aliases_of, extract};
use hq_vault::relink::{Backlink, MAX_NOTE_BYTES, links_from};
use hq_vault::walk::walk;

/// The vault's notes as they are now, ready to resolve names and find links.
pub(crate) struct Linked {
    set: NoteSet,
    files: BTreeMap<String, PathBuf>,
    /// Files the index is behind on, or has never seen. Their text was read to learn their
    /// aliases, and it is searched for links whatever the index says.
    unindexed: BTreeMap<String, String>,
}

/// A file written this recently may change again within the same second at the same size.
const RACY_SECS: i64 = 2;

impl Linked {
    pub(crate) fn open(vault: &Path, db: Option<&Database>) -> Result<Self> {
        let (stamps, mut aliases) = match db {
            Some(db) => db.with_conn(|c| {
                Ok(if index::filled(c) {
                    (index::stamps(c)?, index::all_aliases(c)?)
                } else {
                    (HashMap::new(), HashMap::new())
                })
            })?,
            None => (HashMap::new(), HashMap::new()),
        };
        let walked = walk(vault, false);
        let now = chrono::Utc::now().timestamp();
        let mut files = BTreeMap::new();
        let mut unindexed = BTreeMap::new();
        let mut inputs = Vec::with_capacity(walked.notes.len());
        for note in walked.notes {
            if note.size > MAX_NOTE_BYTES {
                continue;
            }
            let mtime = note
                .modified
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok());
            let current = stamps.get(&note.rel).is_some_and(|&(at, size)| {
                Some(at) == mtime && u64::try_from(size) == Ok(note.size) && at + RACY_SECS <= now
            });
            let names = if current {
                aliases.remove(&note.rel).unwrap_or_default()
            } else {
                let Ok(text) = std::fs::read_to_string(&note.abs) else {
                    continue;
                };
                let names = aliases_of(&text);
                unindexed.insert(note.rel.clone(), text);
                names
            };
            inputs.push(NoteInput {
                path: note.rel.clone(),
                aliases: names,
            });
            files.insert(note.rel, note.abs);
        }
        Ok(Self {
            set: NoteSet::new(inputs, walked.attachments),
            files,
            unindexed,
        })
    }

    /// The note `asked` names: its path (with or without `.md`) or the name a link would use.
    /// `None` when there is no such note; an error when the name fits several.
    pub(crate) fn find(&self, asked: &str) -> Result<Option<String>> {
        let asked = asked.trim();
        let with_md = if asked.to_lowercase().ends_with(".md") {
            asked.to_string()
        } else {
            format!("{asked}.md")
        };
        if self.files.contains_key(&with_md) {
            return Ok(Some(with_md));
        }
        match self.set.resolve_target("", Syntax::Wiki, asked) {
            Resolution::Unique(p) => Ok(Some(p)),
            Resolution::Ambiguous(paths) => anyhow::bail!(
                "'{asked}' names more than one note, use a path: {}",
                paths.join(", ")
            ),
            _ => Ok(None),
        }
    }

    pub(crate) fn text(&self, path: &str) -> Option<String> {
        match self.unindexed.get(path) {
            Some(text) => Some(text.clone()),
            None => std::fs::read_to_string(self.files.get(path)?).ok(),
        }
    }

    /// The links in other notes that reach `target`, sorted by note, then line.
    pub(crate) fn backlinks(&self, db: Option<&Database>, target: &str) -> Result<Vec<Backlink>> {
        let mut keys = vec![index::stem_of(target)];
        if let Some(text) = self.text(target) {
            keys.extend(
                aliases_of(&text)
                    .iter()
                    .filter_map(|a| index::target_key(a)),
            );
        }
        let mut candidates: BTreeSet<String> = self.unindexed.keys().cloned().collect();
        if let Some(db) = db {
            candidates.extend(db.with_conn(|c| index::sources_of(c, &keys))?);
        }
        let mut out: Vec<Backlink> = Vec::new();
        for source in candidates.iter().filter(|s| self.files.contains_key(*s)) {
            let Some(text) = self.text(source) else {
                continue;
            };
            out.extend(
                links_from(&self.set, source, &text)
                    .into_iter()
                    .filter(|(to, _)| to == target)
                    .map(|(_, link)| link),
            );
        }
        out.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        Ok(out)
    }

    /// The notes `path` links to, in the order it names them.
    pub(crate) fn outlinks(&self, path: &str, text: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for link in extract(text) {
            if let Resolution::Unique(to) = self.set.resolve(path, &link)
                && to != path
                && !out.contains(&to)
            {
                out.push(to);
            }
        }
        out
    }
}
