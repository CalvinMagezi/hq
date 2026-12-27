//! A live copy of the vault and its database on a standby machine, sending only what changed
//! (`docs/plans/hub-follow-and-failover.md`, "Live copy").
//!
//! The standby says which state it holds (a hash of its manifest). The hub scans its vault and
//! reads its database inside one read transaction, and answers with the 4 KiB chunks that differ.
//! The standby sets each answer aside until a round says it is complete, and only then writes the
//! chunks into its copy, so an interrupted sync leaves the last whole copy as it was.
//!
//! Beside the files a hub may send a short text the standby keeps as it is, for what a take-over
//! needs and the vault does not hold ([`Source::carry`], [`carried`]).
//!
//! The bytes on the wire are this module's own: [`Source::answer`] takes what
//! [`Standby::request`] made, and [`Standby::accept`] takes what came back. Carrying them is the
//! bridge's job (`hq_bridge::replica`), which already encrypts and authenticates the peer.

mod source;
mod standby;
#[cfg(test)]
mod tests;

pub use source::{Answer, Source};
pub use standby::{Outcome, Standby, as_of_ms, carried, copy_of, export, hub_of};

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The unit of change. SQLite's default page, so a changed row costs a page and not a file.
pub const CHUNK: usize = 4096;
/// The most chunk bytes one round carries. A bigger change arrives over several rounds.
pub const ROUND_BYTES: usize = 8 * 1024 * 1024;
/// The wire version.
const VERSION: u16 = 1;
/// The longest reply header a standby reads: a first round names every folder.
const MAX_HEADER_BYTES: usize = 32 * 1024 * 1024;

type Hash = [u8; 16];
/// The hash of a chunk the standby does not hold. No real chunk hashes to it.
const UNKNOWN: Hash = [0; 16];

fn chunk_hash(bytes: &[u8]) -> Hash {
    let mut out = UNKNOWN;
    out.copy_from_slice(&blake3::hash(bytes).as_bytes()[..16]);
    out
}

fn chunk_count(size: u64) -> usize {
    usize::try_from(size.div_ceil(CHUNK as u64)).unwrap_or(usize::MAX)
}

/// How long chunk `index` of a file of `size` bytes is.
fn chunk_len(size: u64, index: u32) -> usize {
    let start = u64::from(index) * CHUNK as u64;
    usize::try_from(size.saturating_sub(start)).map_or(CHUNK, |rest| rest.min(CHUNK))
}

/// The index of the chunk that changes length when a file goes from one size to another.
fn edge(before: u64, after: u64) -> usize {
    usize::try_from(before.min(after) / CHUNK as u64).unwrap_or(usize::MAX)
}

/// One file as a side holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct FileState {
    size: u64,
    #[serde(serialize_with = "to_hex", deserialize_with = "from_hex")]
    chunks: Vec<Hash>,
}

fn to_hex<S: Serializer>(chunks: &[Hash], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&hex::encode(chunks.as_flattened()))
}

fn from_hex<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Hash>, D::Error> {
    let text = String::deserialize(d)?;
    let bytes = hex::decode(text).map_err(serde::de::Error::custom)?;
    let (chunks, rest) = bytes.as_chunks::<16>();
    if !rest.is_empty() {
        return Err(serde::de::Error::custom("a cut-off chunk hash"));
    }
    Ok(chunks.to_vec())
}

/// Everything one side holds: each file by its path in the vault, and the folders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    files: BTreeMap<String, FileState>,
    dirs: BTreeSet<String>,
}

impl Manifest {
    fn id(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        for (path, file) in &self.files {
            hasher.update(&(path.len() as u64).to_le_bytes());
            hasher.update(path.as_bytes());
            hasher.update(&file.size.to_le_bytes());
            hasher.update(file.chunks.as_flattened());
        }
        hasher.update(b"dirs");
        for dir in &self.dirs {
            hasher.update(&(dir.len() as u64).to_le_bytes());
            hasher.update(dir.as_bytes());
        }
        hasher.finalize().to_hex().to_string()
    }

    /// What a side holds after `delta`. Both sides run this, so both arrive at the same id.
    fn apply(&mut self, delta: &Delta) {
        for path in &delta.removed {
            self.files.remove(path);
        }
        for change in &delta.changes {
            let file = self.files.entry(change.path.clone()).or_default();
            if file.size != change.size {
                // The chunk at the shorter end changes length, so what was held of it is gone.
                if let Some(chunk) = file.chunks.get_mut(edge(file.size, change.size)) {
                    *chunk = UNKNOWN;
                }
            }
            file.size = change.size;
            file.chunks.resize(chunk_count(change.size), UNKNOWN);
            for (index, hash) in &change.chunks {
                if let Some(slot) = file.chunks.get_mut(*index as usize) {
                    *slot = hash.0;
                }
            }
        }
        if let Some(dirs) = &delta.dirs {
            self.dirs = dirs.clone();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HexHash(Hash);

impl Serialize for HexHash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(self.0))
    }
}

impl<'de> Deserialize<'de> for HexHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut out = UNKNOWN;
        hex::decode_to_slice(String::deserialize(d)?, &mut out)
            .map_err(serde::de::Error::custom)?;
        Ok(Self(out))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Change {
    path: String,
    size: u64,
    /// The chunks that follow in the body, by index, in rising order.
    chunks: Vec<(u32, HexHash)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Delta {
    /// The id of the manifest this applies to.
    base: String,
    /// Nothing differs any more once this is applied.
    complete: bool,
    removed: Vec<String>,
    /// All folders, when they differ from the standby's.
    dirs: Option<BTreeSet<String>>,
    changes: Vec<Change>,
}

impl Delta {
    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.dirs.is_none() && self.changes.is_empty()
    }
}

#[derive(Serialize, Deserialize)]
struct Request {
    v: u16,
    /// The id of what the standby holds.
    have: String,
    /// The manifest itself, after the hub said it does not know the id.
    manifest: Option<Manifest>,
    /// Which device asks, for the hub's own record of who is up to date.
    device: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
enum Reply {
    /// The delta, with its chunk bytes gzipped after the header.
    Round {
        delta: Delta,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        carried: Option<String>,
    },
    Same {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        carried: Option<String>,
    },
    NeedManifest,
    /// Nothing is sent for now, and why, as a short word.
    Held {
        why: String,
    },
    Error {
        why: String,
    },
}

/// Four bytes of header length, the header, then the body.
fn encode(reply: &Reply, body: &[u8]) -> Vec<u8> {
    let header = serde_json::to_vec(reply).unwrap_or_default();
    let mut out = Vec::with_capacity(4 + header.len() + body.len());
    out.extend_from_slice(
        &u32::try_from(header.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(&header);
    out.extend_from_slice(body);
    out
}

/// A hub's answer when it will not send now, such as on mobile data.
pub fn held(why: &str) -> Vec<u8> {
    encode(&Reply::Held { why: why.into() }, &[])
}
