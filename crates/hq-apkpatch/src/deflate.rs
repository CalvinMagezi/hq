//! One way of deflating, used by both the release build and the phone, so both write the same bytes.

use std::io::{self, Write};

use miniz_oxide::deflate::core::{CompressorOxide, create_comp_flags_from_zip_params};
use miniz_oxide::deflate::stream::deflate;
use miniz_oxide::{MZFlush, MZStatus};

const LEVEL: i32 = 6;
/// The compressor is always fed blocks of exactly this size, however the caller's writes are cut.
const BLOCK: usize = 64 * 1024;

pub(crate) struct Deflater<W: Write> {
    state: Box<CompressorOxide>,
    held: Vec<u8>,
    chunk: Vec<u8>,
    out: W,
}

impl<W: Write> Deflater<W> {
    pub(crate) fn new(out: W) -> Self {
        // A negative window: a raw stream, as a zip entry holds it.
        let flags = create_comp_flags_from_zip_params(LEVEL, -15, 0);
        Self {
            state: Box::new(CompressorOxide::new(flags)),
            held: Vec::with_capacity(BLOCK),
            chunk: vec![0; BLOCK],
            out,
        }
    }

    fn push(&mut self, flush: MZFlush) -> io::Result<()> {
        let mut used = 0;
        loop {
            let res = deflate(&mut self.state, &self.held[used..], &mut self.chunk, flush);
            used += res.bytes_consumed;
            self.out.write_all(&self.chunk[..res.bytes_written])?;
            let status = res
                .status
                .map_err(|e| io::Error::other(format!("deflate failed: {e:?}")))?;
            let done = if flush == MZFlush::Finish {
                status == MZStatus::StreamEnd
            } else {
                used == self.held.len() && res.bytes_written < self.chunk.len()
            };
            if done {
                break;
            }
        }
        self.held.clear();
        Ok(())
    }

    /// Ends the stream and hands the writer back.
    pub(crate) fn finish(mut self) -> io::Result<W> {
        self.push(MZFlush::Finish)?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Deflater<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let take = data.len().min(BLOCK - self.held.len());
        self.held.extend_from_slice(&data[..take]);
        if self.held.len() == BLOCK {
            self.push(MZFlush::None)?;
        }
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn compress(raw: &[u8]) -> io::Result<Vec<u8>> {
    let mut d = Deflater::new(Vec::new());
    d.write_all(raw)?;
    d.finish()
}
