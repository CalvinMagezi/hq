//! The record of use: who used which item, for what kind of call, where, and whether it was let
//! through. Names only: no value, no path, no query.

use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::keys::write_private;

/// Past this size the older half is dropped: years of ordinary use.
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    pub at: i64,
    pub who: String,
    pub item: String,
    /// Such as `GET api.example.com`.
    pub what: String,
    /// False when it was refused.
    pub ok: bool,
}

/// Adds one line. An item is not opened when its use cannot be written down.
pub(crate) fn add(path: &Path, line: &Use) -> Result<()> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let text = std::fs::read_to_string(path)?;
        let from = text[text.floor_char_boundary(text.len() / 2)..]
            .find('\n')
            .map_or(text.len(), |i| {
                text.floor_char_boundary(text.len() / 2) + i + 1
            });
        write_private(path, &text.as_bytes()[from..])?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut text = serde_json::to_string(line).expect("serialises");
    text.push('\n');
    options.open(path)?.write_all(text.as_bytes())?;
    Ok(())
}

/// The newest `limit` uses, newest first.
pub(crate) fn latest(path: &Path, limit: usize) -> Vec<Use> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str(l).ok())
        .take(limit)
        .collect()
}
