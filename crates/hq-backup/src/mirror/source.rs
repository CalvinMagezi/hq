//! The hub's side: what differs from what the standby holds.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use flate2::Compression;
use flate2::write::GzEncoder;
use rusqlite::{Connection, OpenFlags};

use super::*;
use crate::DB_RELATIVE;
use crate::archive::vault_files;
use crate::error::{BackupError, Result};

/// States the hub remembers, so a standby that holds one need only send its id.
const KNOWN_STATES: usize = 4;
/// A file written this recently may change again without its time moving, so it is read again.
const SETTLE: Duration = Duration::from_secs(2);
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest manifest a hub reads from a standby.
const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;

struct Cached {
    len: u64,
    modified: SystemTime,
    state: FileState,
}

struct DbRead {
    conn: Connection,
    /// Which file the connection is on, to notice one put in its place.
    file: (u64, u64),
    /// `PRAGMA data_version` when `state` was read.
    seen: Option<(i64, FileState)>,
}

/// One answer to a standby.
pub struct Answer {
    pub bytes: Vec<u8>,
    /// When what the standby says it holds was the hub's own state, in unix milliseconds. A busy
    /// database is never quite still, so this is how a hub knows the rounds arrive.
    pub current_ms: Option<i64>,
    /// What the standby called itself.
    pub device: String,
}

/// The vault and database a hub copies out. Keeps what it has hashed, so an idle minute costs a
/// folder listing and one question to SQLite.
pub struct Source {
    vault: PathBuf,
    db: PathBuf,
    files: HashMap<String, Cached>,
    database: Option<DbRead>,
    known: VecDeque<Known>,
    carried: Option<String>,
}

struct Known {
    id: String,
    manifest: Manifest,
    /// When the hub was in this state, for a state that is whole.
    taken_ms: Option<i64>,
}

/// Gathers one file's chunks: hashes all of them and keeps the bytes of those that differ, as far
/// as the round's budget goes.
struct Collect<'a> {
    have: Option<&'a FileState>,
    /// The chunk that changes length, which is sent whatever its hash was.
    edge: Option<usize>,
    state: FileState,
    sent: Vec<(u32, HexHash)>,
    left_out: bool,
}

impl<'a> Collect<'a> {
    fn new(have: Option<&'a FileState>, size: u64) -> Self {
        Self {
            have,
            edge: have.filter(|h| h.size != size).map(|h| edge(h.size, size)),
            state: FileState {
                size,
                chunks: Vec::with_capacity(chunk_count(size)),
            },
            sent: Vec::new(),
            left_out: false,
        }
    }

    fn push(&mut self, bytes: &[u8], budget: &mut usize, body: &mut Vec<u8>) {
        let index = self.state.chunks.len();
        let hash = chunk_hash(bytes);
        self.state.chunks.push(hash);
        let held = self.have.and_then(|h| h.chunks.get(index));
        if self.edge != Some(index) && held == Some(&hash) {
            return;
        }
        match u32::try_from(index) {
            Ok(index) if *budget >= bytes.len() => {
                *budget -= bytes.len();
                body.extend_from_slice(bytes);
                self.sent.push((index, HexHash(hash)));
            }
            _ => self.left_out = true,
        }
    }

    fn change(&self, path: &str) -> Option<Change> {
        let resized = self.have.is_none_or(|h| h.size != self.state.size);
        (resized || !self.sent.is_empty()).then(|| Change {
            path: path.to_string(),
            size: self.state.size,
            chunks: self.sent.clone(),
        })
    }
}

#[cfg(unix)]
fn file_identity(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_identity(path: &Path) -> io::Result<(u64, u64)> {
    fs::metadata(path)?;
    Ok((0, 0))
}

fn database(e: rusqlite::Error) -> BackupError {
    BackupError::Database(e.to_string())
}

impl Source {
    pub fn new(vault: &Path, db: &Path) -> Self {
        Self {
            vault: vault.to_path_buf(),
            db: db.to_path_buf(),
            files: HashMap::new(),
            database: None,
            known: VecDeque::new(),
            carried: None,
        }
    }

    /// The text sent with the answers from here on, for the standby to keep ([`super::carried`]).
    pub fn carry(&mut self, text: Option<String>) {
        self.carried = text;
    }

    /// Answers one request. A failure is told to the standby, not raised.
    pub fn answer(&mut self, request: &[u8], now_ms: i64) -> Answer {
        let mut answer = Answer {
            bytes: Vec::new(),
            current_ms: None,
            device: String::new(),
        };
        answer.bytes = self
            .respond(request, now_ms, &mut answer)
            .unwrap_or_else(|e| encode(&Reply::Error { why: e.to_string() }, &[]));
        answer
    }

    fn respond(&mut self, request: &[u8], now_ms: i64, answer: &mut Answer) -> Result<Vec<u8>> {
        if request.len() > MAX_REQUEST_BYTES {
            return Err(BackupError::Refused("the request is too long".into()));
        }
        let request: Request = serde_json::from_slice(request)
            .map_err(|e| BackupError::Refused(format!("not a standby's request: {e}")))?;
        if request.v != VERSION {
            return Err(BackupError::Refused(format!(
                "copy version {} is not spoken here",
                request.v
            )));
        }
        answer.device = request
            .device
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(64)
            .collect();
        let remembered = self.known.iter().find(|k| k.id == request.have);
        answer.current_ms = remembered.and_then(|k| k.taken_ms);
        let empty = Manifest::default();
        let have = match request.manifest {
            Some(sent) => sent,
            None if request.have == empty.id() => empty,
            None => match remembered {
                Some(known) => known.manifest.clone(),
                None => return Ok(encode(&Reply::NeedManifest, &[])),
            },
        };
        let (delta, body) = self.scan(&have)?;
        if delta.is_empty() {
            // Nothing to send but not complete: something was changing under the read.
            if !delta.complete {
                return Ok(held("busy"));
            }
            answer.current_ms = Some(now_ms);
            self.remember(have, Some(now_ms));
            let carried = self.carried.clone();
            return Ok(encode(&Reply::Same { carried }, &[]));
        }
        let mut after = have;
        after.apply(&delta);
        self.remember(after, delta.complete.then_some(now_ms));
        let mut zip = GzEncoder::new(Vec::new(), Compression::fast());
        zip.write_all(&body)?;
        let carried = self.carried.clone();
        Ok(encode(&Reply::Round { delta, carried }, &zip.finish()?))
    }

    fn remember(&mut self, manifest: Manifest, taken_ms: Option<i64>) {
        let id = manifest.id();
        self.known.retain(|k| k.id != id);
        self.known.push_front(Known {
            id,
            manifest,
            taken_ms,
        });
        self.known.truncate(KNOWN_STATES);
    }

    fn scan(&mut self, have: &Manifest) -> Result<(Delta, Vec<u8>)> {
        let vault = fs::canonicalize(&self.vault)?;
        let found = vault_files(&vault, &self.db)?;
        let dirs: BTreeSet<String> = found.dirs.into_iter().collect();
        let mut delta = Delta {
            base: have.id(),
            complete: true,
            dirs: (dirs != have.dirs).then_some(dirs),
            ..Delta::default()
        };
        let mut body = Vec::new();
        let mut budget = ROUND_BYTES;
        let mut present = BTreeSet::new();
        let mut cache = BTreeMap::new();
        for (path, source) in found.files {
            let held = have.files.get(&path);
            let meta = match fs::metadata(&source) {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let (len, modified) = (meta.len(), meta.modified()?);
            present.insert(path.clone());
            let known = self
                .files
                .remove(&path)
                .filter(|c| c.len == len && c.modified == modified);
            if let Some(known) = known.as_ref().filter(|k| held == Some(&k.state)) {
                cache.insert(
                    path,
                    Cached {
                        state: known.state.clone(),
                        ..*known
                    },
                );
                continue;
            }
            if budget < CHUNK.min(usize::try_from(len).unwrap_or(CHUNK)) {
                delta.complete = false;
                if let Some(known) = known {
                    cache.insert(path, known);
                }
                continue;
            }
            let mut collect = Collect::new(held, len);
            let before = body.len();
            match read_chunks(&source, len, |chunk| {
                collect.push(chunk, &mut budget, &mut body)
            }) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    present.remove(&path);
                    continue;
                }
                // Cut short while being read, or unreadable: the standby keeps what it has.
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::PermissionDenied
                    ) =>
                {
                    body.truncate(before);
                    delta.complete &= e.kind() == io::ErrorKind::PermissionDenied;
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
            delta.complete &= !collect.left_out;
            delta.changes.extend(collect.change(&path));
            if settled(modified) {
                cache.insert(
                    path,
                    Cached {
                        len,
                        modified,
                        state: collect.state,
                    },
                );
            }
        }
        self.files = cache.into_iter().collect();
        self.scan_database(have, &mut delta, &mut budget, &mut body)?;
        present.insert(DB_RELATIVE.to_string());
        delta.removed = have
            .files
            .keys()
            .filter(|path| !present.contains(*path))
            .cloned()
            .collect();
        Ok((delta, body))
    }

    /// Reads every page inside one read transaction, so what is sent is a database that existed.
    fn scan_database(
        &mut self,
        have: &Manifest,
        delta: &mut Delta,
        budget: &mut usize,
        body: &mut Vec<u8>,
    ) -> Result<()> {
        let file = file_identity(&self.db)?;
        if self.database.as_ref().is_none_or(|d| d.file != file) {
            let conn = Connection::open_with_flags(
                &self.db,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(database)?;
            conn.busy_timeout(BUSY_TIMEOUT).map_err(database)?;
            self.database = Some(DbRead {
                conn,
                file,
                seen: None,
            });
        }
        let Some(read) = self.database.as_mut() else {
            return Ok(());
        };
        let held = have.files.get(DB_RELATIVE);
        let version: i64 = read
            .conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .map_err(database)?;
        if let Some((seen, state)) = &read.seen
            && *seen == version
            && held == Some(state)
        {
            return Ok(());
        }
        read.conn.execute_batch("BEGIN").map_err(database)?;
        let collected = read_pages(&read.conn, held, budget, body);
        read.conn.execute_batch("ROLLBACK").map_err(database)?;
        let collect = collected?;
        delta.complete &= !collect.left_out;
        delta.changes.extend(collect.change(DB_RELATIVE));
        read.seen = Some((version, collect.state));
        Ok(())
    }
}

fn settled(modified: SystemTime) -> bool {
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= SETTLE)
}

/// Calls `each` with every chunk of the first `len` bytes of a file.
fn read_chunks(path: &Path, len: u64, mut each: impl FnMut(&[u8])) -> io::Result<()> {
    let mut file = File::open(path)?;
    let mut buffer = [0u8; CHUNK];
    let mut left = len;
    while left > 0 {
        let take = usize::try_from(left).map_or(CHUNK, |l| l.min(CHUNK));
        file.read_exact(&mut buffer[..take])?;
        each(&buffer[..take]);
        left -= take as u64;
    }
    Ok(())
}

fn read_pages<'a>(
    conn: &Connection,
    held: Option<&'a FileState>,
    budget: &mut usize,
    body: &mut Vec<u8>,
) -> Result<Collect<'a>> {
    let pragma = |name: &str| -> Result<u64> {
        conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0))
            .map(|n| u64::try_from(n).unwrap_or(0))
            .map_err(database)
    };
    let page_size = usize::try_from(pragma("page_size")?).unwrap_or(0);
    let size = page_size as u64 * pragma("page_count")?;
    let mut collect = Collect::new(held, size);
    let mut pending = Vec::with_capacity(CHUNK + page_size);
    let mut read = 0u64;
    let mut statement = conn
        .prepare("SELECT data FROM sqlite_dbpage")
        .map_err(database)?;
    let mut rows = statement.query([]).map_err(database)?;
    while let Some(row) = rows.next().map_err(database)? {
        // The page SQLite keeps for locking, past 1 GiB, has no content.
        match row.get_ref(0).map_err(database)?.as_blob_or_null() {
            Ok(Some(page)) => pending.extend_from_slice(page),
            Ok(None) => pending.resize(pending.len() + page_size, 0),
            Err(e) => return Err(BackupError::Database(e.to_string())),
        }
        read += page_size as u64;
        while pending.len() >= CHUNK {
            collect.push(&pending[..CHUNK], budget, body);
            pending.drain(..CHUNK);
        }
    }
    if !pending.is_empty() {
        collect.push(&pending, budget, body);
    }
    if read != size {
        return Err(BackupError::Database(format!(
            "the database gave {read} bytes of {size}"
        )));
    }
    Ok(collect)
}
