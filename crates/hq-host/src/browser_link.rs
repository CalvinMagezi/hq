//! A second way into the browser bridge, for a browser that cannot start a program for its
//! extension. Firefox on Android has no Native Messaging, so its extension opens a WebSocket to
//! this computer instead, and each one is relayed to the same bridge socket.
//!
//! Off until the owner pairs (`hq chrome pair`), which writes a key beside the bridge socket. Any
//! app on the device can reach a local port, or hold it before this host does, so both ends prove
//! they know the key before a command moves: the extension will not listen to a server that
//! cannot, and the server will not relay a client that cannot. Only loopback is bound.

use crate::chrome_bridge::{MAX_NATIVE_MESSAGE_BYTES, read_frame, write_frame};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use ring::hmac;
use serde_json::{Value, json};
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

/// Where the extension looks. The same number is in `firefox/link.js`.
pub const PORT: u16 = 47291;
const KEY_FILE: &str = "browser-pairing.key";
const ORIGIN_PREFIX: &str = "moz-extension://";
const MAX_LINKS: usize = 8;
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How long one read may sit on a half-sent message before the link is looked at again.
const SLICE: Duration = Duration::from_millis(20);
const STALLED: Duration = Duration::from_secs(10);
/// How often a waiting host looks for a key, and a live link checks its key still stands.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// The key file for the bridge at `socket`.
pub fn key_path(socket: &Path) -> PathBuf {
    socket.with_file_name(KEY_FILE)
}

fn read_key(path: &Path) -> Option<String> {
    let key = std::fs::read_to_string(path).ok()?.trim().to_string();
    (key.len() >= 32).then_some(key)
}

/// The pairing code, made on first use. It is what the owner pastes into the extension.
pub fn pair(socket: &Path) -> io::Result<String> {
    let path = key_path(socket);
    if let Some(key) = read_key(&path) {
        return Ok(key);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let key = hex::encode(rand::random::<[u8; 32]>());
    let _ = std::fs::remove_file(&path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(key.as_bytes())?;
    Ok(key)
}

/// Forgets the pairing: open links close within a few seconds and no new one is taken.
pub fn unpair(socket: &Path) -> io::Result<bool> {
    match std::fs::remove_file(key_path(socket)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Waits for a pairing, then listens. A port another host holds is asked for again.
pub fn start(socket: PathBuf) {
    std::thread::spawn(move || {
        let mut told = false;
        loop {
            if read_key(&key_path(&socket)).is_some() {
                match TcpListener::bind(("127.0.0.1", PORT)) {
                    Ok(listener) => return serve(&listener, &socket),
                    Err(e) if !told => {
                        eprintln!("hq host: paired browser link not started: {e}");
                        told = true;
                    }
                    Err(_) => {}
                }
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    });
}

fn serve(listener: &TcpListener, socket: &Path) {
    let live = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            std::thread::sleep(SLICE);
            continue;
        };
        if live.load(Ordering::SeqCst) >= MAX_LINKS {
            continue;
        }
        live.fetch_add(1, Ordering::SeqCst);
        let live = Arc::clone(&live);
        let socket = socket.to_path_buf();
        std::thread::spawn(move || {
            if let Err(e) = link(stream, &socket) {
                eprintln!("hq host: paired browser link ended: {e}");
            }
            live.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn refused(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why.to_string())
}

fn ws_error(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        other => io::Error::other(other.to_string()),
    }
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e)
        if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

#[allow(clippy::result_large_err)] // the shape tungstenite asks of a handshake check
fn only_extensions(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    let from_extension = request
        .headers()
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|o| o.starts_with(ORIGIN_PREFIX));
    if from_extension {
        return Ok(response);
    }
    let mut no = ErrorResponse::new(None);
    *no.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
    Err(no)
}

/// One text message before `deadline`, as JSON.
fn hear(ws: &mut WebSocket<TcpStream>, deadline: Instant) -> io::Result<Value> {
    loop {
        if Instant::now() >= deadline {
            return Err(refused("no proof in time"));
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                return serde_json::from_str(&text).map_err(|_| refused("not JSON"));
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(_) => return Err(refused("unexpected message")),
            Err(e) if would_block(&e) => {}
            Err(e) => return Err(ws_error(e)),
        }
    }
}

fn say(ws: &mut WebSocket<TcpStream>, value: &Value) -> io::Result<()> {
    ws.send(Message::text(value.to_string())).map_err(ws_error)
}

fn proof_text(side: &str, client: &str, server: &str) -> String {
    format!("{side}:{client}:{server}")
}

/// Both ends show they hold the key without sending it.
fn prove(ws: &mut WebSocket<TcpStream>, key: &str) -> io::Result<()> {
    let deadline = Instant::now() + HANDSHAKE;
    let hello = hear(ws, deadline)?;
    let theirs = hello["nonce"].as_str().unwrap_or("");
    if hello["type"] != "auth_hello" || !(16..=128).contains(&theirs.len()) {
        return Err(refused("expected auth_hello"));
    }
    let ours = hex::encode(rand::random::<[u8; 16]>());
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let server = hmac::sign(&key, proof_text("hq-server", theirs, &ours).as_bytes());
    say(
        ws,
        &json!({ "type": "auth_challenge", "nonce": ours, "proof": hex::encode(server) }),
    )?;
    let answer = hear(ws, deadline)?;
    let proof = answer["proof"].as_str().and_then(|p| hex::decode(p).ok());
    let expected = proof_text("hq-browser", theirs, &ours);
    let good = answer["type"] == "auth_proof"
        && proof.is_some_and(|p| hmac::verify(&key, expected.as_bytes(), &p).is_ok());
    if !good {
        return Err(refused("wrong pairing code"));
    }
    say(ws, &json!({ "type": "auth_ok" }))
}

fn link(stream: TcpStream, socket: &Path) -> io::Result<()> {
    let path = key_path(socket);
    let key = read_key(&path).ok_or_else(|| refused("not paired"))?;
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(STALLED))?;
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_NATIVE_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_NATIVE_MESSAGE_BYTES));
    let mut ws = tungstenite::accept_hdr_with_config(stream, only_extensions, Some(limits))
        .map_err(|e| io::Error::other(e.to_string()))?;
    ws.get_ref().set_read_timeout(Some(SLICE))?;
    prove(&mut ws, &key)?;
    let mut bridge = UnixStream::connect(socket)?;
    bridge.set_read_timeout(Some(STALLED))?;
    bridge.set_write_timeout(Some(STALLED))?;
    relay(&mut ws, &mut bridge, || {
        read_key(&path).as_ref() == Some(&key)
    })
}

/// Carries messages both ways until either end closes or the pairing is withdrawn.
fn relay(
    ws: &mut WebSocket<TcpStream>,
    bridge: &mut UnixStream,
    still_paired: impl Fn() -> bool,
) -> io::Result<()> {
    let wait = PollTimeout::try_from(LOOK_AGAIN).unwrap_or(PollTimeout::MAX);
    loop {
        // Everything already here from the browser, including what the socket buffered.
        loop {
            match ws.read() {
                Ok(Message::Text(text)) => write_frame(bridge, text.as_bytes())
                    .map_err(|e| io::Error::other(e.to_string()))?,
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => {}
                Err(e) if would_block(&e) => break,
                Err(tungstenite::Error::ConnectionClosed) => return Ok(()),
                Err(e) => return Err(ws_error(e)),
            }
        }
        let from_bridge = {
            let mut fds = [
                PollFd::new(ws.get_ref().as_fd(), PollFlags::POLLIN),
                PollFd::new(bridge.as_fd(), PollFlags::POLLIN),
            ];
            match poll(&mut fds, wait) {
                Ok(_) | Err(nix::errno::Errno::EINTR) => {}
                Err(e) => return Err(e.into()),
            }
            // The browser's side is read at the top of the next turn.
            fds[1].revents().is_some_and(|r| !r.is_empty())
        };
        if !still_paired() {
            let _ = ws.close(None);
            return Ok(());
        }
        if from_bridge {
            let Some(frame) = read_frame(bridge).map_err(|e| io::Error::other(e.to_string()))?
            else {
                let _ = ws.close(None);
                return Ok(());
            };
            let text = String::from_utf8(frame).map_err(io::Error::other)?;
            ws.send(Message::text(text)).map_err(ws_error)?;
        }
    }
}

#[cfg(test)]
#[path = "browser_link_tests.rs"]
mod tests;
