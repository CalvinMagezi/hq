//! A live view of one terminal pane over the control socket: what a desktop window draws from.
//!
//! `agent.attach` answers like any request, then the connection stops being lines and becomes a
//! stream of frames both ways. The first frames paint the pane as it is (scrollback, then the
//! screen), every later `OUT` frame is output exactly as the process wrote it, and the viewer sends
//! its typing and its window size back. Closing the connection detaches; the process keeps running.
//!
//! Frame: `[kind u8][length u32 little-endian][payload]`, at most `MAX_PAYLOAD` bytes of payload.
//!
//! | kind | name | direction | payload |
//! |---|---|---|---|
//! | 1 | `SCROLLBACK` | host to viewer | older rows to write above the screen |
//! | 2 | `SCREEN` | host to viewer | rows u16, cols u16 (little-endian), then the escape sequences that draw the screen |
//! | 3 | `OUT` | host to viewer | output bytes |
//! | 4 | `EXIT` | host to viewer | the process's exit code, u32 |
//! | 5 | `CLOSE` | host to viewer | a short reason; the stream ends |
//! | 16 | `INPUT` | viewer to host | bytes to type into the pane |
//! | 17 | `RESIZE` | viewer to host | cols u16, rows u16 (little-endian) |

use crate::error::HostError;
use crate::host::Host;
use crate::pane::{Attached, Frame, Pane};
use crate::proto::ErrorBody;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

pub const KIND_SCROLLBACK: u8 = 1;
pub const KIND_SCREEN: u8 = 2;
pub const KIND_OUT: u8 = 3;
pub const KIND_EXIT: u8 = 4;
pub const KIND_CLOSE: u8 = 5;
pub const KIND_INPUT: u8 = 16;
pub const KIND_RESIZE: u8 = 17;

/// Longest payload either side may send in one frame.
pub const MAX_PAYLOAD: usize = 1024 * 1024;
/// Scrollback rows a viewer gets when it does not say.
pub const DEFAULT_SCROLLBACK: usize = 5_000;
/// Most scrollback rows a viewer may ask for.
pub const MAX_SCROLLBACK: usize = 20_000;
/// The longest the sending side sleeps without looking whether the viewer has gone. A viewer that
/// leaves wakes it at once (`Pane::nudge_viewers`), so this is only the backstop: it used to be
/// 250 ms, which kept every attached pane waking four times a second while nothing happened.
const POLL: Duration = Duration::from_secs(30);

pub fn write_frame(w: &mut impl Write, kind: u8, payload: &[u8]) -> std::io::Result<()> {
    debug_assert!(payload.len() <= MAX_PAYLOAD);
    let mut head = [0u8; 5];
    head[0] = kind;
    head[1..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&head)?;
    w.write_all(payload)?;
    w.flush()
}

/// Reads one frame. `Ok(None)` is a clean end of stream; a frame over the limit is an error.
pub fn read_frame(r: &mut impl Read) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 5];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok(Some((head[0], payload)))
}

pub fn screen_payload(rows: u16, cols: u16, screen: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + screen.len());
    out.extend_from_slice(&rows.to_le_bytes());
    out.extend_from_slice(&cols.to_le_bytes());
    out.extend_from_slice(screen);
    out
}

/// Sends a long byte string as frames no bigger than the limit.
fn write_chunked(w: &mut impl Write, kind: u8, bytes: &[u8]) -> std::io::Result<()> {
    for chunk in bytes.chunks(MAX_PAYLOAD) {
        write_frame(w, kind, chunk)?;
    }
    Ok(())
}

/// A pane opened for a viewer, before the reply goes out.
pub(crate) struct Opened {
    pane: Arc<Pane>,
    attached: Attached,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    name: String,
    rows: Option<u16>,
    cols: Option<u16>,
    scrollback: Option<usize>,
}

/// Starts a viewer on the pane the request names.
pub(crate) fn open(host: &Host, params: &Value) -> Result<Opened, ErrorBody> {
    let fail = |code: &str, message: String| ErrorBody {
        code: code.into(),
        message,
    };
    let p: Params = serde_json::from_value(params.clone())
        .map_err(|e| fail("invalid_params", e.to_string()))?;
    let limit = p
        .scrollback
        .unwrap_or(DEFAULT_SCROLLBACK)
        .min(MAX_SCROLLBACK);
    let (pane, attached) = host
        .attach(&p.name, p.rows.zip(p.cols), limit)
        .map_err(|e| fail(e.code(), e.to_string()))?;
    Ok(Opened { pane, attached })
}

impl Opened {
    /// What the `agent.attach` reply says: the pane's size, which the first paint is drawn for.
    pub(crate) fn reply(&self) -> Value {
        let (rows, cols) = self.pane.size();
        json!({ "rows": rows, "cols": cols, "attach": 1 })
    }

    /// Runs the stream on the connection until it ends.
    pub(crate) fn serve(self, reader: std::io::BufReader<UnixStream>, writer: UnixStream) {
        let Ok(closer) = writer.try_clone() else {
            return;
        };
        let hang_up = move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        };
        let _ = serve(self.pane, self.attached, reader, writer, hang_up);
    }
}

/// Serves one viewer until it leaves, the pane exits or the viewer falls too far behind. `reader`
/// and `writer` are the two halves of the connection after the `agent.attach` reply went out.
pub(crate) fn serve<R, W>(
    pane: Arc<Pane>,
    attached: Attached,
    reader: R,
    writer: W,
    hang_up: impl FnOnce() + Send + 'static,
) -> Result<(), HostError>
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    let done = Arc::new(AtomicBool::new(false));
    let sender = {
        let (done, pane) = (done.clone(), pane.clone());
        std::thread::spawn(move || {
            let mut writer = writer;
            send_loop(&pane, attached, &mut writer, &done);
            done.store(true, Ordering::SeqCst);
            // The other half may be blocked reading the viewer; closing the socket frees it.
            hang_up();
        })
    };
    receive_loop(&pane, reader, &done);
    done.store(true, Ordering::SeqCst);
    pane.nudge_viewers();
    let _ = sender.join();
    Ok(())
}

fn send_loop(pane: &Pane, attached: Attached, w: &mut impl Write, done: &AtomicBool) {
    let Attached { paint, frames } = attached;
    let first = (|| {
        // Always sent, even when empty, so a viewer can count on the order: scrollback, then screen.
        if paint.scrollback.is_empty() {
            write_frame(w, KIND_SCROLLBACK, &[])?;
        } else {
            write_chunked(w, KIND_SCROLLBACK, &paint.scrollback)?;
        }
        let screen = screen_payload(paint.rows, paint.cols, &paint.screen);
        write_frame(w, KIND_SCREEN, &screen[..screen.len().min(MAX_PAYLOAD)])
    })();
    if first.is_err() {
        return;
    }
    // A pane that ended before the viewer arrived has no `EXIT` coming through the stream.
    if let crate::pane::PaneStatus::Exited { code } = pane.status() {
        // Output that arrived between the paint and this look is already queued (the exit is
        // published only after the last of it): send it first, or a shell that printed and ended
        // at once shows an empty screen.
        while let Ok(frame) = frames.try_recv() {
            if let Frame::Out(bytes) = frame
                && write_chunked(w, KIND_OUT, &bytes).is_err()
            {
                return;
            }
        }
        let _ = write_frame(w, KIND_EXIT, &code.to_le_bytes());
        let _ = write_frame(w, KIND_CLOSE, b"exited");
        return;
    }
    while !done.load(Ordering::SeqCst) {
        match frames.recv_timeout(POLL) {
            Ok(Frame::Out(bytes)) => {
                if write_chunked(w, KIND_OUT, &bytes).is_err() {
                    return;
                }
            }
            Ok(Frame::Exit(code)) => {
                let _ = write_frame(w, KIND_EXIT, &code.to_le_bytes());
                let _ = write_frame(w, KIND_CLOSE, b"exited");
                return;
            }
            Ok(Frame::Check) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                let _ = write_frame(w, KIND_CLOSE, b"too slow or detached");
                return;
            }
        }
    }
}

fn receive_loop(pane: &Pane, mut reader: impl Read, done: &AtomicBool) {
    while !done.load(Ordering::SeqCst) {
        match read_frame(&mut reader) {
            Ok(Some((KIND_INPUT, bytes))) => {
                if pane.write(&bytes).is_err() {
                    return;
                }
            }
            Ok(Some((KIND_RESIZE, p))) if p.len() == 4 => {
                let cols = u16::from_le_bytes([p[0], p[1]]);
                let rows = u16::from_le_bytes([p[2], p[3]]);
                if (1..=crate::host::MAX_DIMENSION).contains(&rows)
                    && (1..=crate::host::MAX_DIMENSION).contains(&cols)
                {
                    let _ = pane.resize(rows, cols);
                }
            }
            // Unknown frames are ignored, so a newer viewer can talk to an older host.
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return,
        }
    }
}
