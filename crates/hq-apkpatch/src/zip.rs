//! The little of the zip format an APK needs: list the entries, and rewrite some of them recompressed.

use anyhow::{Context, Result, bail, ensure};

use crate::{MAX_BYTES, PATCH_MIN_BYTES, deflate};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const END_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;
/// General purpose bit 3: sizes follow the data instead of sitting in the local header.
const DESCRIPTOR: u16 = 1 << 3;
pub(crate) const DEFLATED: u16 = 8;

pub(crate) struct Entry {
    pub(crate) name: Vec<u8>,
    pub(crate) method: u16,
    pub(crate) flags: u16,
    /// Where the entry's compressed bytes start and how many there are.
    pub(crate) data: usize,
    pub(crate) len: usize,
    /// The entry's size once inflated.
    pub(crate) size: u64,
    crc: u32,
    local: usize,
    central: usize,
    central_len: usize,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16> {
    let s = b.get(at..at + 2).context("the zip ends early")?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    let s = b.get(at..at + 4).context("the zip ends early")?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn end_record(b: &[u8]) -> Result<usize> {
    let last = b.len().checked_sub(END_LEN).context("not a zip")?;
    (last.saturating_sub(u16::MAX as usize)..=last)
        .rev()
        .find(|&at| u32_at(b, at).is_ok_and(|v| v == END))
        .context("not a zip")
}

/// Every entry of the zip, in the central directory's order.
pub(crate) fn entries(b: &[u8]) -> Result<Vec<Entry>> {
    let end = end_record(b)?;
    let count = u16_at(b, end + 10)? as usize;
    let mut at = u32_at(b, end + 16)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        ensure!(u32_at(b, at)? == CENTRAL, "a bad central directory");
        let flags = u16_at(b, at + 8)?;
        let method = u16_at(b, at + 10)?;
        let crc = u32_at(b, at + 16)?;
        let len = u32_at(b, at + 20)? as usize;
        let size = u64::from(u32_at(b, at + 24)?);
        let name_len = u16_at(b, at + 28)? as usize;
        let central_len =
            CENTRAL_LEN + name_len + u16_at(b, at + 30)? as usize + u16_at(b, at + 32)? as usize;
        let local = u32_at(b, at + 42)? as usize;
        let name = b
            .get(at + CENTRAL_LEN..at + CENTRAL_LEN + name_len)
            .context("the zip ends early")?
            .to_vec();
        ensure!(u32_at(b, local)? == LOCAL, "a bad local header");
        let data =
            local + LOCAL_LEN + u16_at(b, local + 26)? as usize + u16_at(b, local + 28)? as usize;
        ensure!(
            data.checked_add(len).is_some_and(|e| e <= b.len()) && size <= MAX_BYTES,
            "an entry reaches past the zip"
        );
        out.push(Entry {
            name,
            method,
            flags,
            data,
            len,
            size,
            crc,
            local,
            central: at,
            central_len,
        });
        at += central_len;
    }
    Ok(out)
}

pub(crate) fn inflate(data: &[u8], size: u64) -> Result<Vec<u8>> {
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(data, size as usize)
        .map_err(|e| anyhow::anyhow!("an entry would not inflate: {:?}", e.status))?;
    ensure!(raw.len() as u64 == size, "an entry is not the size it says");
    Ok(raw)
}

/// Whether the release build recompresses this entry so that it can be patched: the large ones.
fn recompress(e: &Entry) -> bool {
    e.method == DEFLATED
        && e.size >= PATCH_MIN_BYTES
        && (e.name.ends_with(b".so") || e.name.ends_with(b".dex"))
}

/// The unsigned APK again, with its large program entries deflated the way the phone will deflate them. Stored
/// entries may move, so `zipalign` runs after this and before signing.
pub fn repack(apk: &[u8]) -> Result<Vec<u8>> {
    let list = entries(apk)?;
    let end = end_record(apk)?;
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|&i| list[i].local);
    let mut out = Vec::with_capacity(apk.len());
    // For each entry: where its local header now is, and its compressed length.
    let mut moved = vec![(0u32, 0u32); list.len()];
    for i in order {
        let e = &list[i];
        let at = u32::try_from(out.len()).context("the zip is too large")?;
        let new = if recompress(e) {
            let raw = inflate(&apk[e.data..e.data + e.len], e.size)?;
            Some(deflate::compress(&raw)?)
        } else {
            None
        };
        let data = new.as_deref().unwrap_or(&apk[e.data..e.data + e.len]);
        let len = u32::try_from(data.len()).context("an entry is too large")?;
        let size = u32::try_from(e.size).context("an entry is too large")?;
        let header = out.len();
        out.extend_from_slice(&apk[e.local..e.data]);
        out[header + 6..header + 8].copy_from_slice(&(e.flags & !DESCRIPTOR).to_le_bytes());
        out[header + 14..header + 18].copy_from_slice(&e.crc.to_le_bytes());
        out[header + 18..header + 22].copy_from_slice(&len.to_le_bytes());
        out[header + 22..header + 26].copy_from_slice(&size.to_le_bytes());
        out.extend_from_slice(data);
        moved[i] = (at, len);
    }
    let directory = u32::try_from(out.len()).context("the zip is too large")?;
    for (e, &(local, len)) in list.iter().zip(&moved) {
        let header = out.len();
        out.extend_from_slice(&apk[e.central..e.central + e.central_len]);
        out[header + 8..header + 10].copy_from_slice(&(e.flags & !DESCRIPTOR).to_le_bytes());
        out[header + 20..header + 24].copy_from_slice(&len.to_le_bytes());
        out[header + 42..header + 46].copy_from_slice(&local.to_le_bytes());
    }
    let size = u32::try_from(out.len()).context("the zip is too large")? - directory;
    let header = out.len();
    out.extend_from_slice(&apk[end..]);
    if out.len() < header + END_LEN {
        bail!("not a zip");
    }
    out[header + 12..header + 16].copy_from_slice(&size.to_le_bytes());
    out[header + 16..header + 20].copy_from_slice(&directory.to_le_bytes());
    Ok(out)
}
