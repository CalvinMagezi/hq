//! Client for the control socket, used by HQ's native backend and `hq host`.

use crate::proto::{MAX_LINE_BYTES, PROTOCOL_VERSION, Request, Response};
use crate::server::{agent_socket_path, socket_path};
use crate::token;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// How long the handshake may take before the host is taken for wedged.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("host unreachable: {0}")]
    Unreachable(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("{code}: {message}")]
    Remote { code: String, message: String },
}

impl ClientError {
    pub fn code(&self) -> Option<&str> {
        match self {
            ClientError::Remote { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// A live view of one pane, after a successful `agent.attach`.
pub struct Attach {
    pub rows: u16,
    pub cols: u16,
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

/// The receiving half of an attach: frames from the host (see `attach.rs`).
pub struct AttachReader(BufReader<UnixStream>);

/// The sending half: typing and the window size.
pub struct AttachWriter(UnixStream);

impl Attach {
    /// Splits the view so one thread can read frames while another types.
    pub fn split(self) -> (AttachReader, AttachWriter) {
        (AttachReader(self.reader), AttachWriter(self.writer))
    }
}

impl AttachReader {
    /// How long `next_frame` may wait for the host; `None` waits for ever.
    pub fn set_timeout(&self, timeout: Option<Duration>) {
        let _ = self.0.get_ref().set_read_timeout(timeout);
    }

    /// The next frame as `(kind, payload)`; `None` once the host has ended the stream.
    pub fn next_frame(&mut self) -> Result<Option<(u8, Vec<u8>)>, ClientError> {
        crate::attach::read_frame(&mut self.0).map_err(|e| ClientError::Unreachable(e.to_string()))
    }
}

impl AttachWriter {
    /// Types bytes into the pane, in frames the host accepts.
    pub fn input(&mut self, bytes: &[u8]) -> Result<(), ClientError> {
        for chunk in bytes.chunks(crate::attach::MAX_PAYLOAD) {
            crate::attach::write_frame(&mut self.0, crate::attach::KIND_INPUT, chunk)
                .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        }
        Ok(())
    }

    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<(), ClientError> {
        let mut p = [0u8; 4];
        p[..2].copy_from_slice(&cols.to_le_bytes());
        p[2..].copy_from_slice(&rows.to_le_bytes());
        crate::attach::write_frame(&mut self.0, crate::attach::KIND_RESIZE, &p)
            .map_err(|e| ClientError::Unreachable(e.to_string()))
    }

    /// Ends the view. The process keeps running.
    pub fn detach(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    /// Set when a reply could not be read whole; the stream is out of step.
    broken: bool,
}

impl Client {
    /// Connects to `<dir>/host.sock` with the token from `<dir>/operator.token`.
    pub fn connect(dir: &Path) -> Result<Self, ClientError> {
        let token = token::load_trusted(dir).map_err(|e| {
            // "operator token" stays in both texts: `hq_tools::machines` looks for it.
            ClientError::Unreachable(if e.kind() == std::io::ErrorKind::NotFound {
                "it has not been started on this computer yet (no operator token)".into()
            } else {
                format!("operator token: {e}")
            })
        })?;
        Self::connect_with_token(dir, &token)
    }

    pub fn connect_with_token(dir: &Path, token: &str) -> Result<Self, ClientError> {
        Self::connect_at(dir, socket_path(dir), token)
    }

    /// Connects an agent's hooks to `<dir>/agent.sock` with the pane token.
    pub fn connect_pane(dir: &Path, token: &str) -> Result<Self, ClientError> {
        Self::connect_at(dir, agent_socket_path(dir), token)
    }

    fn connect_at(
        dir: &Path,
        socket: std::path::PathBuf,
        token: &str,
    ) -> Result<Self, ClientError> {
        token::check_trusted_dir(dir)
            .map_err(|e| ClientError::Unreachable(format!("host directory: {e}")))?;
        let stream =
            UnixStream::connect(socket).map_err(|e| ClientError::Unreachable(e.to_string()))?;
        let writer = stream
            .try_clone()
            .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        let mut client = Self {
            reader: BufReader::new(stream),
            writer,
            next_id: 1,
            broken: false,
        };
        client.set_timeout(Some(HELLO_TIMEOUT));
        client.call(
            "hello",
            json!({ "protocol_version": PROTOCOL_VERSION, "token": token }),
        )?;
        client.set_timeout(None);
        Ok(client)
    }

    /// Turns this connection into a live view of the pane `name`. The host resizes the pane to
    /// `size` (`rows`, `cols`) first, so the first paint fits the viewer's window. Scrollback is the
    /// most older rows to send (the host's default when `None`).
    pub fn attach(
        mut self,
        name: &str,
        size: Option<(u16, u16)>,
        scrollback: Option<usize>,
    ) -> Result<Attach, ClientError> {
        let mut params = json!({ "name": name });
        if let Some((rows, cols)) = size {
            params["rows"] = json!(rows);
            params["cols"] = json!(cols);
        }
        if let Some(n) = scrollback {
            params["scrollback"] = json!(n);
        }
        let reply = self.call("agent.attach", params)?;
        let dim = |k: &str| reply.get(k).and_then(Value::as_u64).unwrap_or(0) as u16;
        self.set_timeout(None);
        Ok(Attach {
            rows: dim("rows"),
            cols: dim("cols"),
            reader: self.reader,
            writer: self.writer,
        })
    }

    pub fn set_timeout(&self, timeout: Option<Duration>) {
        let _ = self.writer.set_read_timeout(timeout);
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        if self.broken {
            return Err(ClientError::Unreachable(
                "connection lost sync after an oversized reply; reconnect".into(),
            ));
        }
        let id = self.next_id;
        self.next_id += 1;
        let req = Request {
            id: json!(id),
            method: method.to_string(),
            params,
        };
        let mut line =
            serde_json::to_vec(&req).map_err(|e| ClientError::Protocol(e.to_string()))?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .map_err(|e| ClientError::Unreachable(e.to_string()))?;
        let mut reply = Vec::new();
        let read = self
            .reader
            .by_ref()
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut reply);
        match read {
            Ok(0) => {
                return Err(ClientError::Unreachable(
                    "host closed the connection".into(),
                ));
            }
            Err(e) => return Err(ClientError::Unreachable(e.to_string())),
            Ok(_) => {}
        }
        // A reply cut off at the limit leaves its tail in the stream; the next
        // call would read that tail as its answer, so refuse to continue.
        if reply.last() != Some(&b'\n') {
            self.broken = true;
            return Err(ClientError::Protocol(
                "reply longer than the line limit".into(),
            ));
        }
        let resp: Response =
            serde_json::from_slice(&reply).map_err(|e| ClientError::Protocol(e.to_string()))?;
        if resp.id != json!(id) {
            return Err(ClientError::Protocol(format!(
                "reply id {} does not match request {id}",
                resp.id
            )));
        }
        match (resp.result, resp.error) {
            (_, Some(e)) => Err(ClientError::Remote {
                code: e.code,
                message: e.message,
            }),
            (Some(v), None) => Ok(v),
            (None, None) => Err(ClientError::Protocol(
                "reply has neither result nor error".into(),
            )),
        }
    }
}
