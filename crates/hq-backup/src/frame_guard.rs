//! Refuses tar records HQ never writes before the tar reader can act on them.

use std::cell::Cell;
use std::io::{self, Read};
use std::rc::Rc;

/// A GNU long-name record is a path, and a path is at most this long. A bigger claim is not a name.
const MAX_EXTENSION_BYTES: u64 = 64 * 1024;
const TAR_BLOCK: usize = 512;

/// Passes a decompressed tar stream through and refuses what tar-rs would otherwise buffer without
/// limit. It reads whole an extension record (a long name, PAX data) of whatever size its header
/// claims, and honours a PAX `size` that overrides the header's. HQ writes neither PAX nor sparse
/// entries and no path is longer than a few kilobytes, so a stream with a PAX or sparse header, or
/// a long-name record bigger than a path can be, is not one HQ made. The guard follows the
/// 512-byte block framing only as far as it takes to see each header, the same way tar-rs does
/// once PAX and sparse entries are out of the picture.
pub(crate) struct FrameGuard<R> {
    inner: R,
    header: [u8; TAR_BLOCK],
    filled: usize,
    /// Data and padding bytes still to pass before the next header.
    skip: u64,
    tripped: Rc<Cell<bool>>,
}

impl<R> FrameGuard<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            header: [0; TAR_BLOCK],
            filled: 0,
            skip: 0,
            tripped: Rc::new(Cell::new(false)),
        }
    }

    /// Set when the guard stopped the stream.
    pub(crate) fn tripped(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.tripped)
    }

    fn check_header(&mut self) -> io::Result<()> {
        let block: &[u8; TAR_BLOCK] = &self.header;
        let header = tar::Header::from_byte_slice(block);
        let kind = header.entry_type();
        let size = header.entry_size().unwrap_or(0);
        let refused = match kind {
            tar::EntryType::XHeader | tar::EntryType::XGlobalHeader | tar::EntryType::GNUSparse => {
                true
            }
            tar::EntryType::GNULongName | tar::EntryType::GNULongLink => size > MAX_EXTENSION_BYTES,
            _ => false,
        };
        if refused {
            self.tripped.set(true);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the backup holds a tar record HQ never writes",
            ));
        }
        self.skip = size
            .div_ceil(TAR_BLOCK as u64)
            .saturating_mul(TAR_BLOCK as u64);
        Ok(())
    }
}

impl<R: Read> Read for FrameGuard<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        let mut data = &buf[..n];
        while !data.is_empty() {
            if self.skip > 0 {
                let take = self.skip.min(data.len() as u64) as usize;
                self.skip -= take as u64;
                data = &data[take..];
                continue;
            }
            let take = (TAR_BLOCK - self.filled).min(data.len());
            self.header[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == TAR_BLOCK {
                self.filled = 0;
                self.check_header()?;
            }
        }
        Ok(n)
    }
}
