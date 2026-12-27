//! The page the browser returns to when it runs on the same device as HQ.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{Callback, Failure, Pending, parse_callback};

/// How long one connection may take to say what it wants.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REQUEST: usize = 16 * 1024;

const BACK_PAGE: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" \
content=\"width=device-width,initial-scale=1\"><title>Back to HQ</title><body style=\"font:17px \
system-ui;max-width:30rem;margin:18vh auto;padding:24px\"><h1>Go back to HQ</h1><p>HQ is finishing \
your ChatGPT connection. You can close this page.</p>";

/// A listener on `127.0.0.1` only.
pub struct Listener {
    socket: TcpListener,
    pub port: u16,
}

impl Listener {
    /// Listen on a port the system picks.
    pub async fn open() -> Result<Self, Failure> {
        let socket = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| Failure::Unreachable(e.to_string()))?;
        let port = socket
            .local_addr()
            .map_err(|e| Failure::Unreachable(e.to_string()))?
            .port();
        Ok(Self { socket, port })
    }

    /// Wait for the browser to come back for `pending`. Anything else that knocks is turned away
    /// and waiting goes on.
    pub async fn callback(self, pending: &Pending) -> Result<Callback, Failure> {
        loop {
            let (stream, _) = self
                .socket
                .accept()
                .await
                .map_err(|e| Failure::Unreachable(e.to_string()))?;
            let answered =
                tokio::time::timeout(REQUEST_TIMEOUT, answer(stream, self.port, &pending.state))
                    .await;
            if let Ok(Some(callback)) = answered {
                return Ok(callback);
            }
        }
    }
}

async fn answer(mut stream: TcpStream, port: u16, state: &str) -> Option<Callback> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || head.len() + n > MAX_REQUEST {
            return None;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&head);
    let found = wanted(&head, port).and_then(|target| parse_callback(target).ok());
    let found = found.filter(|c| c.state == state);
    let (status, body) = match found {
        Some(_) => ("200 OK", BACK_PAGE),
        None => ("404 Not Found", "Not found"),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: \
         default-src 'none'; style-src 'unsafe-inline'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    found
}

/// The request target of a `GET` for the callback addressed to this listener by number. A page on
/// another site that resolves its own name to this machine carries that name in `Host`.
fn wanted(head: &str, port: u16) -> Option<&str> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let host = lines.find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim())
    })?;
    (method == "GET"
        && host == format!("127.0.0.1:{port}")
        && target.starts_with(super::flow::CALLBACK_PATH))
    .then_some(target)
}
