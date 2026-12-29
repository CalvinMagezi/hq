//! The record of use: who used which item, for what kind of call, where, and whether it was let
//! through. Names only: no value, no path, no query.

use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::keys::write_private;
use crate::store::FAILED;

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

/// Lines this close together can be one thing: a call and the error it ended in, or the same look over
/// and over.
const SAME_STRETCH_SECS: i64 = 10 * 60;

/// The record as the owner reads it, newest first: a call that ended in an error is one line and not two,
/// and the same thing many times in a row is one line that says how many.
pub fn folded(uses: Vec<Use>) -> Vec<Use> {
    let same = |a: &Use, b: &Use| a.who == b.who && a.item == b.item && a.ok == b.ok;
    let near = |newer: &Use, older: &Use| newer.at - older.at <= SAME_STRETCH_SECS;
    // Newest first, so the line that says it failed comes before the line of the call.
    let mut lines: Vec<Use> = Vec::with_capacity(uses.len());
    let mut failed: Vec<Use> = Vec::new();
    for mut line in uses {
        if line.what.ends_with(FAILED) {
            failed.push(line);
            continue;
        }
        let ended = failed.iter().position(|f| {
            let call = f.what.strip_suffix(FAILED).unwrap_or(&f.what);
            same(f, &line)
                && near(f, &line)
                && line
                    .what
                    .strip_prefix(call)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(','))
        });
        if let Some(at) = ended {
            let end = failed.remove(at);
            line.at = end.at;
            line.what.push_str(FAILED);
        }
        lines.push(line);
    }
    // One whose call is older than what was read stays as it is.
    lines.extend(failed);
    lines.sort_by_key(|l| std::cmp::Reverse(l.at));
    let mut out: Vec<(Use, usize, i64)> = Vec::new();
    for line in lines {
        match out.last_mut() {
            Some((first, times, oldest))
                if same(first, &line)
                    && first.what == line.what
                    && *oldest - line.at <= SAME_STRETCH_SECS =>
            {
                *times += 1;
                *oldest = line.at;
            }
            _ => {
                let at = line.at;
                out.push((line, 1, at));
            }
        }
    }
    out.into_iter()
        .map(|(mut line, times, _)| {
            if times > 1 {
                line.what = format!("{} ({times} times)", line.what);
            }
            line
        })
        .collect()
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
