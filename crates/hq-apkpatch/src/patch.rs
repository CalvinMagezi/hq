//! The patch: how to write the new APK out of the old one.
//!
//! `HQAP1\n`, the new file's size, then steps until `END`: copy bytes of the old APK, write bytes carried in the
//! patch, or rebuild an entry (inflate the old one, apply a binary diff, deflate the result).

use std::collections::HashMap;
use std::io::{self, Write};

use anyhow::{Context, Result, ensure};
use qbsdiff::{Bsdiff, Bspatch};
use sha2::{Digest, Sha256};

use crate::deflate::{self, Deflater};
use crate::zip::{DEFLATED, Entry, entries, inflate};
use crate::{MAX_BYTES, PATCH_MIN_BYTES};

const MAGIC: &[u8] = b"HQAP1\n";
const COPY: u8 = 0;
const LITERAL: u8 = 1;
const REBUILD: u8 = 2;
const END: u8 = 255;

fn put(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v as u64).to_le_bytes());
}

fn literal(out: &mut Vec<u8>, bytes: &[u8]) {
    if !bytes.is_empty() {
        out.push(LITERAL);
        put(out, bytes.len());
        out.extend_from_slice(bytes);
    }
}

/// The step that rebuilds `new`'s entry from the old one of the same name, or `None` when it cannot: an entry the
/// release did not repack would come out as other bytes on the phone.
fn rebuild(old: &[u8], was: &Entry, new: &[u8], e: &Entry) -> Result<Option<Vec<u8>>> {
    if was.method != DEFLATED || e.method != DEFLATED || e.size < PATCH_MIN_BYTES {
        return Ok(None);
    }
    let now = inflate(&new[e.data..e.data + e.len], e.size)?;
    if deflate::compress(&now)? != new[e.data..e.data + e.len] {
        return Ok(None);
    }
    let before = inflate(&old[was.data..was.data + was.len], was.size)?;
    let mut diff = Vec::new();
    Bsdiff::new(&before, &now).compare(&mut diff)?;
    let mut step = vec![REBUILD];
    put(&mut step, was.data);
    put(&mut step, was.len);
    put(&mut step, before.len());
    put(&mut step, now.len());
    put(&mut step, diff.len());
    step.extend_from_slice(&diff);
    Ok(Some(step))
}

/// The patch that turns `old` into `new`.
pub fn make(old: &[u8], new: &[u8]) -> Result<Vec<u8>> {
    ensure!(new.len() as u64 <= MAX_BYTES, "the APK is too large");
    let before = entries(old)?;
    let same: HashMap<&[u8], usize> = before
        .iter()
        .map(|e| (&old[e.data..e.data + e.len], e.data))
        .collect();
    let named: HashMap<&[u8], &Entry> = before.iter().map(|e| (e.name.as_slice(), e)).collect();
    let mut after = entries(new)?;
    after.sort_by_key(|e| e.data);
    let mut out = MAGIC.to_vec();
    put(&mut out, new.len());
    let mut done = 0;
    for e in &after {
        ensure!(e.data >= done, "two entries overlap");
        let bytes = &new[e.data..e.data + e.len];
        // Short entries are cheaper carried than pointed at.
        let step = match same.get(bytes) {
            Some(&at) if e.len > 64 => {
                let mut step = vec![COPY];
                put(&mut step, at);
                put(&mut step, e.len);
                Some(step)
            }
            _ => match named.get(e.name.as_slice()) {
                Some(was) => rebuild(old, was, new, e)?,
                None => None,
            },
        };
        if let Some(step) = step {
            literal(&mut out, &new[done..e.data]);
            out.extend_from_slice(&step);
            done = e.data + e.len;
        }
    }
    literal(&mut out, &new[done..]);
    out.push(END);
    Ok(out)
}

/// Counts and hashes what is written, and refuses to go past the size the patch named.
struct Checked<W: Write> {
    out: W,
    hash: Sha256,
    written: u64,
    limit: u64,
}

impl<W: Write> Write for Checked<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.written + data.len() as u64 > self.limit {
            return Err(io::Error::other("the patch writes more than it says"));
        }
        let n = self.out.write(data)?;
        self.hash.update(&data[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(n <= self.0.len(), "the patch ends early");
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn number(&mut self) -> Result<usize> {
        let v = u64::from_le_bytes(self.take(8)?.try_into()?);
        ensure!(v <= MAX_BYTES, "a number in the patch is too large");
        Ok(v as usize)
    }
}

fn part(old: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    at.checked_add(len)
        .and_then(|end| old.get(at..end))
        .context("the patch reads past the installed APK")
}

/// Writes the new APK to `out` from `old` and `patch`, and returns its size and SHA-256 (lower case hex). The
/// caller compares both with the signed manifest before the file is used.
pub fn apply(old: &[u8], patch: &[u8], out: impl Write) -> Result<(u64, String)> {
    let mut r = Reader(patch);
    ensure!(
        r.take(MAGIC.len())? == MAGIC,
        "not a patch this build reads"
    );
    let limit = r.number()? as u64;
    let mut out = Checked {
        out,
        hash: Sha256::new(),
        written: 0,
        limit,
    };
    loop {
        match r.byte()? {
            COPY => {
                let (at, len) = (r.number()?, r.number()?);
                out.write_all(part(old, at, len)?)?;
            }
            LITERAL => {
                let len = r.number()?;
                out.write_all(r.take(len)?)?;
            }
            REBUILD => {
                let (at, len, was, now) = (r.number()?, r.number()?, r.number()?, r.number()?);
                let diff_len = r.number()?;
                let diff = r.take(diff_len)?;
                let before = inflate(part(old, at, len)?, was as u64)?;
                let mut entry = Deflater::new(&mut out);
                let made = Bspatch::new(diff)?.apply(&before, &mut entry)?;
                entry.finish()?;
                ensure!(made == now as u64, "a rebuilt entry has the wrong size");
            }
            END => break,
            other => anyhow::bail!("an unknown step {other} in the patch"),
        }
    }
    ensure!(out.written == limit, "the patch stopped short");
    out.flush()?;
    let sum = out.hash.finalize();
    Ok((
        out.written,
        sum.iter().map(|b| format!("{b:02x}")).collect(),
    ))
}
