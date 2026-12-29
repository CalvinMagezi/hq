//! `agent.follow`: what a pane printed since a viewer last asked, for a viewer that cannot hold
//! a connection to this computer open (`attach.rs`), such as a browser on a tablet that reaches
//! it through HQ and the gate.
//!
//! Nothing is kept per viewer. The pane keeps the last [`TAIL_BYTES`] it printed, each byte with
//! its place in all it ever printed, and a viewer says the place it has reached. When that place
//! is still in the tail the answer is the bytes after it; otherwise it is a fresh paint of the
//! screen. So a lost reply costs nothing (the viewer asks for the same place again), and a viewer
//! that was away starts from the screen as it is now.

use super::{Pane, Shared, lock};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Output kept for viewers that follow. A viewer further behind than this is painted again.
pub(super) const TAIL_BYTES: usize = 64 * 1024;
/// Older rows a fresh paint carries above the screen.
const PAINT_SCROLLBACK: usize = 500;
/// Above this a paint leaves the older rows out, so the reply fits in one line of the protocol.
const MAX_PAINT_BYTES: usize = 600 * 1024;

/// The last output of a pane.
#[derive(Debug, Default)]
pub(super) struct Tail {
    bytes: VecDeque<u8>,
    /// How many bytes the pane has printed in all; the place just after the last one kept.
    end: u64,
}

impl Tail {
    /// A tail for a pane that has already printed `end` bytes, none of which are kept.
    pub(super) fn starting_at(end: u64) -> Self {
        Self {
            bytes: VecDeque::new(),
            end,
        }
    }

    pub(super) fn push(&mut self, chunk: &[u8]) {
        self.end += chunk.len() as u64;
        let chunk = &chunk[chunk.len().saturating_sub(TAIL_BYTES)..];
        let over = (self.bytes.len() + chunk.len()).saturating_sub(TAIL_BYTES);
        self.bytes.drain(..over);
        self.bytes.extend(chunk);
    }

    /// The bytes after `from`, or `None` when they are no longer all here.
    fn after(&self, from: u64) -> Option<Vec<u8>> {
        let wanted = usize::try_from(self.end.checked_sub(from)?).ok()?;
        let skip = self.bytes.len().checked_sub(wanted)?;
        Some(self.bytes.range(skip..).copied().collect())
    }
}

/// What the viewer already has.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Have {
    /// The pane this viewer was following, so a new program under an old name is painted.
    pub(crate) stream: Option<u64>,
    /// The place it has reached.
    pub(crate) from: Option<u64>,
    /// The size it draws at.
    pub(crate) size: Option<(u16, u16)>,
}

#[derive(Debug)]
pub(crate) struct Paint {
    /// Older rows, to be written first.
    pub(crate) scrollback: Vec<u8>,
    /// The screen, to be written on a clear terminal of this size.
    pub(crate) screen: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Followed {
    pub(crate) stream: u64,
    pub(crate) next: u64,
    pub(crate) rows: u16,
    pub(crate) cols: u16,
    pub(crate) paint: Option<Paint>,
    pub(crate) output: Vec<u8>,
    pub(crate) exit: Option<u32>,
}

impl Pane {
    /// What is new for a viewer that has `have`, waiting up to `wait` for something to be.
    pub(crate) fn follow(&self, have: Have, wait: Duration) -> Followed {
        let stream = u64::from(self.pid.unwrap_or(0));
        let known = have.from.filter(|_| {
            have.stream == Some(stream) && have.size.is_none_or(|size| size == self.size())
        });
        if let Some(from) = known {
            self.shared.wait_past(from, wait);
            // The exit is read first: it is published only after the last output.
            let exit = lock(&self.shared.state).exit;
            let after = lock(&self.shared.tail).after(from);
            if let Some(output) = after {
                let (rows, cols) = self.size();
                if have.size.is_none_or(|size| size == (rows, cols)) {
                    return Followed {
                        stream,
                        next: from + output.len() as u64,
                        rows,
                        cols,
                        paint: None,
                        output,
                        exit,
                    };
                }
            }
        }
        let exit = lock(&self.shared.state).exit;
        // Held while the place is read, as the reader holds it while it moves both on.
        let mut emu = lock(&self.shared.emu);
        let mut paint = emu.first_paint(PAINT_SCROLLBACK);
        let next = lock(&self.shared.tail).end;
        drop(emu);
        if paint.scrollback.len() + paint.screen.len() > MAX_PAINT_BYTES {
            paint.scrollback.clear();
        }
        Followed {
            stream,
            next,
            rows: paint.rows,
            cols: paint.cols,
            paint: Some(Paint {
                scrollback: paint.scrollback,
                screen: paint.screen,
            }),
            output: Vec::new(),
            exit,
        }
    }
}

impl Shared {
    /// Blocks until the pane has printed past `from`, ended, or `wait` has passed.
    fn wait_past(&self, from: u64, wait: Duration) {
        let deadline = Instant::now() + wait;
        let mut state = lock(&self.state);
        loop {
            // The reader moves the tail on before it takes `state` to say so, so a look made
            // while holding `state` cannot miss the word.
            if lock(&self.tail).end != from || state.exit.is_some() {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_answers_from_any_place_it_still_holds() {
        let mut tail = Tail::starting_at(100);
        tail.push(b"hello ");
        tail.push(b"world");
        assert_eq!(tail.after(100).unwrap(), b"hello world");
        assert_eq!(tail.after(106).unwrap(), b"world");
        assert_eq!(tail.after(111).unwrap(), b"");
        assert!(tail.after(99).is_none(), "printed before the tail began");
        assert!(tail.after(112).is_none(), "a place not reached yet");
    }

    #[test]
    fn the_tail_keeps_only_its_newest_bytes() {
        let mut tail = Tail::default();
        tail.push(&vec![b'a'; TAIL_BYTES]);
        tail.push(b"bb");
        assert!(tail.after(0).is_none());
        assert_eq!(tail.after(TAIL_BYTES as u64).unwrap(), b"bb");
        let big = vec![b'c'; TAIL_BYTES * 2];
        tail.push(&big);
        assert_eq!(tail.after(tail.end - 3).unwrap(), b"ccc");
        assert_eq!(tail.bytes.len(), TAIL_BYTES);
    }
}
