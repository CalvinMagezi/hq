//! The standby's side: the copy on its disk.
//!
//! ```text
//! <dir>/vault/             the copy, laid out as a vault, database at _data/vault.db
//! <dir>/state.json         what the copy holds
//! <dir>/incoming/*.seg     rounds received and not yet written in
//! <dir>/as-of              when the hub last said the copy was whole
//! <dir>/hub                the machine the copy is of
//! <dir>/carried            the text the hub sent beside the files
//! <dir>/lock               held while the copy is written or read whole
//! ```
//!
//! What a hub sends is checked before it is kept: paths stay inside the copy, sizes are bounded
//! and every chunk matches its hash.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;

use super::*;
use crate::DB_RELATIVE;
use crate::error::{BackupError, Result, corrupt, refused};
use crate::fsutil;

const STATE_FILE: &str = "state.json";
const AS_OF_FILE: &str = "as-of";
const HUB_FILE: &str = "hub";
const CARRIED_FILE: &str = "carried";
/// The longest text kept from a hub beside its files.
const MAX_CARRIED_BYTES: usize = 64 * 1024;
const LOCK_FILE: &str = "lock";
const INCOMING: &str = "incoming";
const VAULT: &str = "vault";
const SEGMENT_EXTENSION: &str = "seg";
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_CHANGES: usize = 1_000_000;
const MAX_PATH_BYTES: usize = 4096;
const MAX_PATH_PARTS: usize = 64;
/// Room left free on the disk after a round is kept.
const FREE_MARGIN: u64 = 200 * 1024 * 1024;

/// What a reply did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing had changed.
    UpToDate,
    /// The copy moved to the hub's state.
    Updated,
    /// A part of a large change is set aside; ask again now.
    More,
    /// The hub does not remember what this standby holds; ask again with the manifest.
    NeedManifest,
    /// The hub is not sending for now, and why.
    Held(String),
}

pub struct Standby {
    dir: PathBuf,
    /// What the files under `vault/` hold.
    written: Manifest,
    /// `written` with every set-aside round applied: what the hub is told.
    promised: Manifest,
    segments: Vec<PathBuf>,
}

/// When the copy in `dir` was last known whole and current, in unix milliseconds. Reads only.
pub fn as_of_ms(dir: &Path) -> Option<i64> {
    fs::read_to_string(dir.join(AS_OF_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Which hub the copy in `dir` is of. Reads only.
pub fn hub_of(dir: &Path) -> Option<String> {
    let id = fs::read_to_string(dir.join(HUB_FILE)).ok()?;
    Some(id.trim().to_string()).filter(|id| !id.is_empty())
}

/// The text the hub of the copy in `dir` last sent beside its files. Reads only.
pub fn carried(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(CARRIED_FILE)).ok()
}

/// Says the copy in `dir` is of `hub` from here on. A copy of another hub stays on the disk as
/// the base for this one, but it no longer counts as current until this hub has said so.
pub fn copy_of(dir: &Path, hub: &str) -> Result<()> {
    if hub_of(dir).as_deref() == Some(hub) {
        return Ok(());
    }
    fsutil::create_private_dir(dir)?;
    let _lock = lock(dir)?;
    gone(fs::remove_file(dir.join(AS_OF_FILE)))?;
    gone(fs::remove_file(dir.join(CARRIED_FILE)))?;
    write_whole(&dir.join(HUB_FILE), hub.as_bytes())
}

/// One process at a time, also between the bridge that writes the copy and a take-over that reads
/// it. Held until the returned file is dropped.
fn lock(dir: &Path) -> Result<File> {
    let file = open_private(&dir.join(LOCK_FILE))?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: flock on a descriptor this function owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(file)
}

/// Writes the copy in `dir` out as a new vault at `into`, for a take-over. Every chunk is checked
/// against what the hub said it holds, and the database must be sound and not from a newer HQ. Its
/// connections are held (`hq_db::copy_hold`), since a copy cannot know what was disconnected since.
/// Returns when the copy was current, in unix milliseconds. Leaves nothing at `into` on failure.
pub fn export(dir: &Path, into: &Path) -> Result<i64> {
    let none = "no whole copy of the hub is kept here yet";
    if fs::symlink_metadata(into).is_ok() {
        return refused(format!("{} is already there", into.display()));
    }
    if as_of_ms(dir).is_none() {
        return refused(none);
    }
    let _lock = lock(dir)?;
    let standby = Standby::open_locked(dir)?;
    let Some(as_of) = as_of_ms(dir) else {
        return refused(none);
    };
    if !standby.written.files.contains_key(DB_RELATIVE) {
        return refused(none);
    }
    let need: u64 = standby.written.files.values().map(|f| f.size).sum();
    let parent = into.parent().unwrap_or(into);
    if crate::free_bytes(parent).is_some_and(|free| free < need + FREE_MARGIN) {
        return refused("not enough free space for the copy");
    }
    fsutil::create_private_dir_new(into)?;
    let done = standby.write_out(into);
    if done.is_err() {
        let _ = fs::remove_dir_all(into);
    }
    done.map(|()| as_of)
}

fn safe_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES
        && path.split('/').count() <= MAX_PATH_PARTS
        && path.split('/').all(|part| {
            let mut parts = Path::new(part).components();
            matches!(
                (parts.next(), parts.next()),
                (Some(Component::Normal(name)), None) if name == OsStr::new(part)
            )
        })
}

fn check(delta: &Delta) -> Result<u64> {
    if delta.changes.len() > MAX_CHANGES || delta.removed.len() > MAX_CHANGES {
        return refused("the hub sent too many changes at once");
    }
    let named = delta
        .removed
        .iter()
        .chain(delta.dirs.iter().flatten())
        .chain(delta.changes.iter().map(|c| &c.path));
    if let Some(bad) = named.into_iter().find(|p| !safe_path(p)) {
        return refused(format!("the hub named a path outside the copy: {bad:?}"));
    }
    let mut bytes = 0u64;
    for change in &delta.changes {
        if change.size > MAX_FILE_BYTES {
            return refused("the hub named a file too large to copy");
        }
        let mut next = 0u64;
        for (index, _) in &change.chunks {
            if u64::from(*index) < next || chunk_len(change.size, *index) == 0 {
                return refused("the hub sent chunks that do not fit their file");
            }
            next = u64::from(*index) + 1;
            bytes += chunk_len(change.size, *index) as u64;
        }
    }
    if bytes > ROUND_BYTES as u64 {
        return refused("the hub sent more than one round holds");
    }
    Ok(bytes)
}

/// The chunk bytes of a round, checked against the hashes in `delta`.
fn unpack(delta: &Delta, zipped: &[u8]) -> Result<Vec<u8>> {
    let expected = check(delta)?;
    let mut bytes = Vec::new();
    GzDecoder::new(zipped)
        .take(expected + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != expected {
        return corrupt("a round's bytes do not add up");
    }
    let mut at = 0;
    for change in &delta.changes {
        for (index, hash) in &change.chunks {
            let len = chunk_len(change.size, *index);
            if chunk_hash(&bytes[at..at + len]) != hash.0 {
                return corrupt(format!("a chunk of {} arrived changed", change.path));
            }
            at += len;
        }
    }
    Ok(bytes)
}

/// Replaces `path` with `body` in one step.
fn write_whole(path: &Path, body: &[u8]) -> Result<()> {
    let part = path.with_extension("part");
    match fs::remove_file(&part) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let mut file = fsutil::create_private_file(&part)?;
    file.write_all(body)?;
    file.sync_all()?;
    fs::rename(&part, path)?;
    Ok(())
}

fn read_segment(path: &Path) -> Result<(Delta, Vec<u8>)> {
    let all = fs::read(path)?;
    let (header, body) = split(&all)?;
    let delta = serde_json::from_slice(header)
        .map_err(|e| BackupError::Corrupt(format!("a set-aside round: {e}")))?;
    Ok((delta, body.to_vec()))
}

fn split(bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    let Some((len, rest)) = bytes.split_first_chunk::<4>() else {
        return corrupt("a round is cut off");
    };
    let len = u32::from_be_bytes(*len) as usize;
    if len > MAX_HEADER_BYTES || len > rest.len() {
        return corrupt("a round is cut off");
    }
    Ok(rest.split_at(len))
}

fn gone(result: io::Result<()>) -> Result<()> {
    match result {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

impl Standby {
    /// Opens the copy in `dir`, making it if it is new, and finishes a write that was cut short.
    pub fn open(dir: &Path) -> Result<Self> {
        fsutil::create_private_dir(dir)?;
        let _lock = lock(dir)?;
        Self::open_locked(dir)
    }

    /// [`Self::open`] for a caller that already holds the lock.
    fn open_locked(dir: &Path) -> Result<Self> {
        fsutil::create_private_dir(&dir.join(VAULT))?;
        fsutil::create_private_dir(&dir.join(INCOMING))?;
        let written: Manifest = match fs::read(dir.join(STATE_FILE)) {
            Ok(body) => serde_json::from_slice(&body)
                .map_err(|e| BackupError::Corrupt(format!("the copy's state: {e}")))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Manifest::default(),
            Err(e) => return Err(e.into()),
        };
        let mut segments = Vec::new();
        for entry in fs::read_dir(dir.join(INCOMING))? {
            let path = entry?.path();
            if path.extension() == Some(OsStr::new(SEGMENT_EXTENSION)) {
                segments.push(path);
            }
        }
        segments.sort();
        let mut standby = Self {
            dir: dir.to_path_buf(),
            promised: written.clone(),
            written,
            segments: Vec::new(),
        };
        let mut whole = false;
        for path in segments {
            // A round that does not follow from what is held was already written in, or is bad.
            let next = read_segment(&path)
                .ok()
                .filter(|(delta, _)| delta.base == standby.promised.id());
            match next {
                Some((delta, _)) => {
                    standby.promised.apply(&delta);
                    whole = delta.complete;
                    standby.segments.push(path);
                }
                None => gone(fs::remove_file(&path))?,
            }
        }
        if whole {
            standby.write_in()?;
        }
        Ok(standby)
    }

    /// The copy, laid out as a vault. Empty until a first round is complete.
    pub fn vault(&self) -> PathBuf {
        self.dir.join(VAULT)
    }

    /// The next request. `with_manifest` after [`Outcome::NeedManifest`].
    pub fn request(&self, device: &str, with_manifest: bool) -> Vec<u8> {
        let request = Request {
            v: VERSION,
            have: self.promised.id(),
            manifest: with_manifest.then(|| self.promised.clone()),
            device: device.to_string(),
        };
        serde_json::to_vec(&request).unwrap_or_default()
    }

    /// Takes a hub's reply at time `now_ms`.
    pub fn accept(&mut self, reply: &[u8], now_ms: i64) -> Result<Outcome> {
        let (header, body) = split(reply)?;
        let reply: Reply = serde_json::from_slice(header)
            .map_err(|e| BackupError::Corrupt(format!("not a hub's reply: {e}")))?;
        match reply {
            Reply::NeedManifest => Ok(Outcome::NeedManifest),
            Reply::Held { why } => Ok(Outcome::Held(why)),
            Reply::Error { why } => refused(format!("the hub could not copy: {why}")),
            Reply::Same { carried } => {
                let _lock = lock(&self.dir)?;
                self.keep_carried(carried)?;
                if !self.segments.is_empty() {
                    self.write_in()?;
                }
                self.stamp(now_ms)?;
                Ok(Outcome::UpToDate)
            }
            Reply::Round { delta, carried } => {
                if delta.base != self.promised.id() {
                    return refused("the hub answered for a state this copy does not hold");
                }
                let bytes = unpack(&delta, body)?;
                let free = crate::free_bytes(&self.dir);
                if free.is_some_and(|free| free < bytes.len() as u64 + FREE_MARGIN) {
                    return refused("not enough free space for the copy");
                }
                let _lock = lock(&self.dir)?;
                self.keep_carried(carried)?;
                self.set_aside(&delta, body)?;
                if !delta.complete {
                    return Ok(Outcome::More);
                }
                self.write_in()?;
                self.stamp(now_ms)?;
                Ok(Outcome::Updated)
            }
        }
    }

    /// Kept when it differs. A hub that sends none leaves what is held.
    fn keep_carried(&self, text: Option<String>) -> Result<()> {
        match text {
            Some(text) if text.len() <= MAX_CARRIED_BYTES => {
                if carried(&self.dir).as_ref() != Some(&text) {
                    write_whole(&self.dir.join(CARRIED_FILE), text.as_bytes())?;
                }
                Ok(())
            }
            Some(_) => refused("the hub sent too much beside the files"),
            None => Ok(()),
        }
    }

    fn stamp(&self, now_ms: i64) -> Result<()> {
        write_whole(&self.dir.join(AS_OF_FILE), now_ms.to_string().as_bytes())
    }

    fn set_aside(&mut self, delta: &Delta, zipped: &[u8]) -> Result<()> {
        let header =
            serde_json::to_vec(delta).map_err(|e| BackupError::Corrupt(format!("a round: {e}")))?;
        let mut segment = u32::try_from(header.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes()
            .to_vec();
        segment.extend_from_slice(&header);
        segment.extend_from_slice(zipped);
        let path = self
            .dir
            .join(INCOMING)
            .join(format!("{:08}.{SEGMENT_EXTENSION}", self.segments.len()));
        write_whole(&path, &segment)?;
        self.promised.apply(delta);
        self.segments.push(path);
        Ok(())
    }

    /// Copies what is written in, file by file, into the empty folder `into`, and checks it.
    fn write_out(&self, into: &Path) -> Result<()> {
        for dir in &self.written.dirs {
            fsutil::create_private_dir(&into.join(dir))?;
        }
        let mut chunk = vec![0u8; CHUNK];
        for (path, state) in &self.written.files {
            let target = into.join(path);
            if let Some(parent) = target.parent() {
                fsutil::create_private_dir(parent)?;
            }
            let mut from = File::open(self.vault().join(path))?;
            let mut to = fsutil::create_private_file(&target)?;
            for (index, hash) in state.chunks.iter().enumerate() {
                let index = u32::try_from(index).unwrap_or(u32::MAX);
                let part = &mut chunk[..chunk_len(state.size, index)];
                from.read_exact(part)?;
                if chunk_hash(part) != *hash {
                    return corrupt(format!("{path} in the copy is not what the hub sent"));
                }
                to.write_all(part)?;
            }
            to.sync_all()?;
        }
        let db = into.join(DB_RELATIVE);
        crate::snapshot::check_integrity(&db)?;
        let newer = crate::snapshot::newer_migrations(&db)?;
        if !newer.is_empty() {
            return Err(BackupError::Newer(format!(
                "the copy's database is from a newer HQ (it has {}); update HQ first",
                newer.join(", ")
            )));
        }
        // The hub may have disconnected something after this copy was made.
        hq_db::copy_hold::hold_file(&db)
            .map_err(|e| BackupError::Database(format!("holding its connections: {e:#}")))?;
        Ok(())
    }

    /// Writes every set-aside round into the copy. Safe to run again after a stop part way: each
    /// write names its own place, and the rounds are kept until the new state is recorded.
    fn write_in(&mut self) -> Result<()> {
        let vault = self.vault();
        let mut dirs = self.written.dirs.clone();
        // A database opened on the copy leaves a log that would be read over what is written now.
        for sidecar in ["-wal", "-shm", "-journal"] {
            gone(fs::remove_file(
                vault.join(format!("{DB_RELATIVE}{sidecar}")),
            ))?;
        }
        for path in &self.segments {
            let (delta, zipped) = read_segment(path)?;
            let bytes = unpack(&delta, &zipped)?;
            for removed in &delta.removed {
                gone(fs::remove_file(vault.join(removed)))?;
            }
            if let Some(next) = &delta.dirs {
                // Deepest first, and only when empty, so a folder that became a file has room.
                for dir in dirs.iter().rev().filter(|d| !next.contains(*d)) {
                    let _ = fs::remove_dir(vault.join(dir));
                }
                for dir in next {
                    fsutil::create_private_dir(&vault.join(dir))?;
                }
                dirs = next.clone();
            }
            let mut at = 0;
            for change in &delta.changes {
                let target = vault.join(&change.path);
                if let Some(parent) = target.parent() {
                    fsutil::create_private_dir(parent)?;
                }
                let mut file = open_private(&target)?;
                for (index, _) in &change.chunks {
                    let len = chunk_len(change.size, *index);
                    file.seek(SeekFrom::Start(u64::from(*index) * CHUNK as u64))?;
                    file.write_all(&bytes[at..at + len])?;
                    at += len;
                }
                file.set_len(change.size)?;
                file.sync_all()?;
            }
        }
        let state = serde_json::to_vec(&self.promised)
            .map_err(|e| BackupError::Corrupt(format!("the copy's state: {e}")))?;
        write_whole(&self.dir.join(STATE_FILE), &state)?;
        self.written = self.promised.clone();
        for path in self.segments.drain(..) {
            gone(fs::remove_file(path))?;
        }
        Ok(())
    }
}

fn open_private(path: &Path) -> Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    Ok(options.open(path)?)
}
