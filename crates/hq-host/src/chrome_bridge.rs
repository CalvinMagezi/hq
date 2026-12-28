//! Chrome Native Messaging bridge and Unix socket probe server (Slice 0 spike).
//!
//! Chrome launches `hq chrome-bridge` as a Native Messaging host and exchanges
//! 4-byte little-endian length-prefixed JSON frames on stdin/stdout. Chrome
//! enforces a hard 1 MiB ceiling on native-to-extension messages; this module
//! enforces a stricter [`MAX_NATIVE_MESSAGE_BYTES`] (900 KiB) guard on both
//! directions before anything is written to the wire.
//!
//! Slice 1 command protocol, over the same frames:
//! - host to extension: `{"type":"cmd","id":"<id>","op":"tabs|focus|open|close|look|changes", ...params}`;
//! - extension to host: `{"type":"cmd_result","id":"<id>","profile_id":"<p>","ok":true,"result":{..}}`
//!   or `{"type":"cmd_result","id":..,"ok":false,"error":{"code":"..","message":".."}}`.
//!
//! A reply is routed by `id` and only the profile the request went to may answer it.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use thiserror::Error;

/// Native Messaging host name registered with Chrome.
pub const NATIVE_HOST_NAME: &str = "online.agenthq.browser";

/// Maximum permitted JSON payload size in bytes (900 KiB, strictly below
/// Chrome's 1 MiB Native Messaging limit).
pub const MAX_NATIVE_MESSAGE_BYTES: usize = 900 * 1024;

/// Environment variable overriding the default Unix socket path.
pub const SOCKET_ENV: &str = "HQ_CHROME_BRIDGE_SOCK";

/// Required POSIX permissions for the bridge Unix domain socket.
pub const SOCKET_MODE: u32 = 0o600;

/// Errors produced by the Chrome Native Messaging bridge and probe server.
#[derive(Debug, Error)]
pub enum ChromeBridgeError {
    #[error("invalid base64 public key: {0}")]
    InvalidPublicKey(String),
    #[error("empty native messaging frame")]
    EmptyMessage,
    #[error("native messaging payload size {len} exceeds maximum {max} bytes")]
    MessageTooLarge { len: usize, max: usize },
    #[error("invalid JSON payload: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("profile '{0}' is not connected")]
    ProfileNotFound(String),
    #[error("request timed out waiting for reply from profile '{0}'")]
    Timeout(String),
    #[error(
        "no Chrome profile is connected: Chrome is not running or the Agent HQ extension is not loaded or is paused"
    )]
    ChromeNotRunning,
    #[error("several Chrome profiles are connected ({0}); name one with `profile`")]
    ProfileRequired(String),
    #[error("a bridge is already serving {0}")]
    AlreadyServing(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

impl ChromeBridgeError {
    /// The short code the host's RPC replies carry.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ChromeNotRunning => "chrome_not_running",
            Self::ProfileRequired(_) => "profile_required",
            Self::ProfileNotFound(_) => "profile_not_found",
            Self::Timeout(_) => "timeout",
            Self::AlreadyServing(_) => "already_serving",
            Self::MessageTooLarge { .. } => "too_large",
            _ => "bridge_error",
        }
    }
}

/// Derives Chrome's deterministic 32-character extension ID from the base64
/// SubjectPublicKeyInfo DER `"key"` field in `manifest.json`.
///
/// Chrome hashes the DER bytes with SHA-256, takes the first 16 bytes
/// (32 nibbles), and maps each nibble `0..=15` to ASCII `'a'..='p'`.
pub fn derive_extension_id(public_key_b64: &str) -> Result<String, ChromeBridgeError> {
    let cleaned: String = public_key_b64
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Err(ChromeBridgeError::InvalidPublicKey(
            "public key is empty".into(),
        ));
    }
    let der = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|e| ChromeBridgeError::InvalidPublicKey(e.to_string()))?;
    let digest = Sha256::digest(&der);
    let mut id = String::with_capacity(32);
    for &byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0f)) as char);
    }
    Ok(id)
}

/// Returns the default Unix socket path (`HQ_CHROME_BRIDGE_SOCK` if set,
/// otherwise `~/.hq/chrome-bridge.sock`).
pub fn default_socket_path() -> PathBuf {
    if let Ok(path) = std::env::var(SOCKET_ENV)
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    home.join(".hq").join("chrome-bridge.sock")
}

/// Reads one 4-byte little-endian length-prefixed frame.
///
/// Returns `Ok(None)` on a clean EOF at a frame boundary. Enforces
/// [`MAX_NATIVE_MESSAGE_BYTES`] before allocating the payload buffer.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>, ChromeBridgeError> {
    let mut len_buf = [0u8; 4];
    // The first byte distinguishes a clean EOF at a frame boundary from a truncated prefix.
    loop {
        match reader.read(&mut len_buf[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err.into()),
        }
    }
    reader.read_exact(&mut len_buf[1..])?;

    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 {
        return Err(ChromeBridgeError::EmptyMessage);
    }
    if len > MAX_NATIVE_MESSAGE_BYTES {
        return Err(ChromeBridgeError::MessageTooLarge {
            len,
            max: MAX_NATIVE_MESSAGE_BYTES,
        });
    }

    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some(payload))
}

/// Writes one 4-byte little-endian length-prefixed frame and flushes.
///
/// Rejects empty frames and payloads larger than [`MAX_NATIVE_MESSAGE_BYTES`].
pub fn write_frame<W: Write>(writer: &mut W, payload: &[u8]) -> Result<(), ChromeBridgeError> {
    if payload.is_empty() {
        return Err(ChromeBridgeError::EmptyMessage);
    }
    if payload.len() > MAX_NATIVE_MESSAGE_BYTES {
        return Err(ChromeBridgeError::MessageTooLarge {
            len: payload.len(),
            max: MAX_NATIVE_MESSAGE_BYTES,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| ChromeBridgeError::MessageTooLarge {
        len: payload.len(),
        max: MAX_NATIVE_MESSAGE_BYTES,
    })?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads one 4-byte LE length-prefixed JSON frame.
pub fn read_json_frame<R: Read>(reader: &mut R) -> Result<Option<Value>, ChromeBridgeError> {
    let Some(bytes) = read_frame(reader)? else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    Ok(Some(value))
}

/// Serializes `value` as JSON and writes it as a 4-byte LE length-prefixed frame.
pub fn write_json_frame<W: Write>(writer: &mut W, value: &Value) -> Result<(), ChromeBridgeError> {
    let bytes = serde_json::to_vec(value)?;
    write_frame(writer, &bytes)
}

/// Snapshot of a connected Chrome profile registered with the probe server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSnapshot {
    pub profile_id: String,
    pub profile_label: String,
    pub extension_id: Option<String>,
    /// The extension's manifest version, as its `hello` said it.
    pub version: Option<String>,
    pub tabs: Vec<Value>,
    pub last_seen_ms: u64,
    /// The Chrome profile folder it is in (`Default`, `Profile 1`), when that could be told.
    pub chrome_dir: Option<String>,
    /// The name Chrome shows for that profile.
    pub chrome_name: Option<String>,
}

impl ProfileSnapshot {
    /// What HQ calls this profile: the name the owner gave it in the extension's popup, else
    /// Chrome's own, else the made-up one.
    pub fn name(&self) -> &str {
        let made_up = self
            .profile_id
            .get(..8)
            .is_some_and(|head| self.profile_label.strip_prefix("profile-") == Some(head));
        match &self.chrome_name {
            Some(chrome) if made_up => chrome,
            _ => &self.profile_label,
        }
    }

    fn answers_to(&self, wanted: &str) -> bool {
        let wanted = wanted.to_lowercase();
        [Some(self.name()), self.chrome_name.as_deref()]
            .into_iter()
            .flatten()
            .any(|n| n.to_lowercase() == wanted)
    }
}

/// `"Work" (id), "Personal" (id)`: the connected profiles, for an error to choose from.
fn choices(profiles: &[ProfileSnapshot]) -> String {
    profiles
        .iter()
        .map(|p| format!("\"{}\" ({})", p.name(), p.profile_id))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use serde_json::json;
    use std::collections::HashMap;
    use std::fs::{self, DirBuilder, Permissions};
    use std::net::Shutdown;
    use std::os::fd::AsFd;
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// Rest after a failed accept, so the loop does not spin.
    const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(50);

    /// Upper bound on how long a write to a profile's socket may block.
    const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }

    struct ProfileEntry {
        conn_id: u64,
        profile_label: String,
        extension_id: Option<String>,
        version: Option<String>,
        tabs: Vec<Value>,
        last_seen_ms: u64,
        /// The Chrome profile folder and name it is in.
        chrome: Option<(String, String)>,
        writer: Arc<Mutex<UnixStream>>,
    }

    /// Where Chrome keeps its profiles, once the host said so.
    type ChromeData = Arc<OnceLock<PathBuf>>;

    /// The folders on this computer a connection works with.
    struct Folders {
        meet: PathBuf,
        chrome: ChromeData,
    }

    fn chrome_profile(data: &ChromeData, profile_id: &str) -> Option<(String, String)> {
        let extension = crate::chrome_install::extension_id().ok()?;
        crate::chrome_profiles::chrome_profile_of(data.get()?, &extension, profile_id)
    }

    /// A request waiting for a reply: only the profile it was sent to may answer it.
    type PendingMap = Arc<Mutex<HashMap<String, (String, mpsc::Sender<Value>)>>>;

    type Profiles = Arc<Mutex<HashMap<String, ProfileEntry>>>;

    /// A live connection, kept so shutdown can unblock and join its thread.
    struct Conn {
        stream: UnixStream,
        handle: JoinHandle<()>,
    }

    /// Binds `socket_path` so the socket is never reachable with looser than `0600` permissions.
    ///
    /// The socket is bound inside a fresh `0700` staging directory next to the final path,
    /// narrowed to `0600`, and only then renamed into place. A stale socket at the final path is
    /// replaced, but any other kind of file there is refused. Returns the listener and the
    /// identity (device, inode) of the bound socket.
    fn bind_private(socket_path: &Path) -> Result<(UnixListener, (u64, u64)), ChromeBridgeError> {
        static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

        let parent = match socket_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;

        let stage = parent.join(format!(
            ".hqcb-{}-{}-{}",
            std::process::id(),
            now_ms(),
            STAGE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        DirBuilder::new().mode(0o700).create(&stage)?;
        let staged_sock = stage.join("s");

        let result = (|| {
            let listener = UnixListener::bind(&staged_sock)?;
            fs::set_permissions(&staged_sock, Permissions::from_mode(SOCKET_MODE))?;
            listener.set_nonblocking(true)?;
            let meta = fs::symlink_metadata(&staged_sock)?;
            let identity = (meta.dev(), meta.ino());

            match fs::symlink_metadata(socket_path) {
                Ok(existing) if existing.file_type().is_socket() => {
                    // A socket something still answers on belongs to a running bridge server.
                    if UnixStream::connect(socket_path).is_ok() {
                        return Err(ChromeBridgeError::AlreadyServing(
                            socket_path.display().to_string(),
                        ));
                    }
                    fs::remove_file(socket_path)?
                }
                Ok(_) => {
                    return Err(ChromeBridgeError::Io(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "{} exists and is not a socket; refusing to remove it",
                            socket_path.display()
                        ),
                    )));
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
            fs::rename(&staged_sock, socket_path)?;
            Ok((listener, identity))
        })();

        let _ = fs::remove_file(&staged_sock);
        let _ = fs::remove_dir(&stage);
        result
    }

    /// Sleeps until a caller connects, or the other end of `woken` closes.
    fn wait_for_caller(listener: &UnixListener, woken: &UnixStream) {
        let mut fds = [
            PollFd::new(listener.as_fd(), PollFlags::POLLIN),
            PollFd::new(woken.as_fd(), PollFlags::POLLIN),
        ];
        // A failed wait (a signal, say) just means looking again at once.
        let _ = poll(&mut fds, PollTimeout::NONE);
    }

    /// Multi-profile Unix domain socket probe server for Slice 0.
    ///
    /// Listens on a `0600` Unix socket, accepts concurrent Chrome profile
    /// connections, tracks distinct `profile_id`s, answers `hello` and `ping`,
    /// and can dispatch `ping` or `cdp_probe` requests to any connected profile.
    pub struct ProbeServer {
        socket_path: PathBuf,
        socket_identity: (u64, u64),
        stop: Arc<AtomicBool>,
        profiles: Profiles,
        pending: PendingMap,
        conns: Arc<Mutex<Vec<Conn>>>,
        /// Set when the last extension to leave said the owner paused it.
        paused: Arc<AtomicBool>,
        chrome_data: ChromeData,
        next_req_id: AtomicU64,
        accept_thread: Option<JoinHandle<()>>,
        /// Closed at the end, which wakes the thread that waits for callers.
        wake: UnixStream,
    }

    impl ProbeServer {
        /// Binds a new probe server on `socket_path` with `0600` permissions.
        pub fn bind(socket_path: PathBuf) -> Result<Self, ChromeBridgeError> {
            let (listener, socket_identity) = bind_private(&socket_path)?;

            let (wake, woken) = UnixStream::pair()?;

            let stop = Arc::new(AtomicBool::new(false));
            let profiles: Profiles = Arc::new(Mutex::new(HashMap::new()));
            let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
            let conns: Arc<Mutex<Vec<Conn>>> = Arc::new(Mutex::new(Vec::new()));
            let next_conn_id = Arc::new(AtomicU64::new(1));
            let paused = Arc::new(AtomicBool::new(false));
            let paused_bg = Arc::clone(&paused);
            let chrome_data: ChromeData = Arc::default();
            let chrome_data_bg = Arc::clone(&chrome_data);
            let meet_dir = crate::meet_journal::dir_for(&socket_path);

            let stop_bg = Arc::clone(&stop);
            let profiles_bg = Arc::clone(&profiles);
            let pending_bg = Arc::clone(&pending);
            let conns_bg = Arc::clone(&conns);
            let accept_thread = thread::spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _addr)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
                            let Ok(keep) = stream.try_clone() else {
                                continue;
                            };
                            let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
                            let p = Arc::clone(&profiles_bg);
                            let pend = Arc::clone(&pending_bg);
                            let s = Arc::clone(&stop_bg);
                            let paused = Arc::clone(&paused_bg);
                            let folders = Folders {
                                meet: meet_dir.clone(),
                                chrome: Arc::clone(&chrome_data_bg),
                            };
                            let handle = thread::spawn(move || {
                                handle_connection(conn_id, stream, p, pend, s, paused, folders)
                            });
                            let mut guard = conns_bg.lock().expect("conns lock poisoned");
                            guard.retain(|c| !c.handle.is_finished());
                            guard.push(Conn {
                                stream: keep,
                                handle,
                            });
                        }
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                            wait_for_caller(&listener, &woken);
                        }
                        Err(_) => {
                            if stop_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            thread::sleep(ACCEPT_ERROR_PAUSE);
                        }
                    }
                }
            });

            Ok(Self {
                socket_path,
                socket_identity,
                stop,
                profiles,
                pending,
                conns,
                paused,
                chrome_data,
                next_req_id: AtomicU64::new(1),
                accept_thread: Some(accept_thread),
                wake,
            })
        }

        /// Returns the path to the bound Unix socket.
        pub fn socket_path(&self) -> &Path {
            &self.socket_path
        }

        /// Says where Chrome keeps its profiles, so each connection can be named after the one
        /// it is in. Set once.
        pub fn set_chrome_data(&self, dir: PathBuf) {
            let _ = self.chrome_data.set(dir);
        }

        /// Looks again for the profiles not placed yet: one that had not written its storage
        /// when it said hello.
        fn place_profiles(&self) {
            let unplaced: Vec<String> = self
                .profiles
                .lock()
                .expect("profiles lock poisoned")
                .iter()
                .filter(|(_, e)| e.chrome.is_none())
                .map(|(id, _)| id.clone())
                .collect();
            for id in unplaced {
                let Some(found) = chrome_profile(&self.chrome_data, &id) else {
                    continue;
                };
                if let Some(entry) = self
                    .profiles
                    .lock()
                    .expect("profiles lock poisoned")
                    .get_mut(&id)
                {
                    entry.chrome = Some(found);
                }
            }
        }

        /// Returns a sorted snapshot of all currently connected profiles.
        pub fn profiles(&self) -> Vec<ProfileSnapshot> {
            self.place_profiles();
            let guard = self.profiles.lock().expect("profiles lock poisoned");
            let mut out: Vec<ProfileSnapshot> = guard
                .iter()
                .map(|(profile_id, entry)| ProfileSnapshot {
                    profile_id: profile_id.clone(),
                    profile_label: entry.profile_label.clone(),
                    extension_id: entry.extension_id.clone(),
                    version: entry.version.clone(),
                    tabs: entry.tabs.clone(),
                    last_seen_ms: entry.last_seen_ms,
                    chrome_dir: entry.chrome.as_ref().map(|(dir, _)| dir.clone()),
                    chrome_name: entry.chrome.as_ref().map(|(_, name)| name.clone()),
                })
                .collect();
            out.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
            out
        }

        /// Whether the last word from the extension was that the owner paused it.
        pub fn paused_by_owner(&self) -> bool {
            self.paused.load(Ordering::Relaxed)
        }

        /// Sends a `ping` to `profile_id` and waits for the matching `pong`.
        pub fn send_ping(
            &self,
            profile_id: &str,
            timeout: Duration,
        ) -> Result<Value, ChromeBridgeError> {
            let req_id = format!("ping-{}", self.next_req_id.fetch_add(1, Ordering::Relaxed));
            let payload = json!({
                "type": "ping",
                "id": req_id,
                "ts": now_ms(),
            });
            self.send_and_wait(profile_id, &req_id, &payload, timeout)
        }

        /// Sends a `cdp_probe` request for `tab_id` to `profile_id` and waits
        /// for `cdp_probe_result`.
        pub fn send_cdp_probe(
            &self,
            profile_id: &str,
            tab_id: i64,
            timeout: Duration,
        ) -> Result<Value, ChromeBridgeError> {
            let req_id = format!("probe-{}", self.next_req_id.fetch_add(1, Ordering::Relaxed));
            let payload = json!({
                "type": "cdp_probe",
                "id": req_id,
                "tab_id": tab_id,
            });
            self.send_and_wait(profile_id, &req_id, &payload, timeout)
        }

        /// Resolves which connected profile a command is for: the one named by id or by name,
        /// else the only one.
        pub fn resolve_profile(&self, named: Option<&str>) -> Result<String, ChromeBridgeError> {
            let connected = self.profiles();
            if connected.is_empty() {
                return Err(ChromeBridgeError::ChromeNotRunning);
            }
            let Some(named) = named.filter(|s| !s.is_empty()) else {
                return match connected.as_slice() {
                    [only] => Ok(only.profile_id.clone()),
                    many => Err(ChromeBridgeError::ProfileRequired(choices(many))),
                };
            };
            if connected.iter().any(|p| p.profile_id == named) {
                return Ok(named.to_string());
            }
            let matching: Vec<ProfileSnapshot> = connected
                .into_iter()
                .filter(|p| p.answers_to(named))
                .collect();
            match matching.as_slice() {
                [] => Err(ChromeBridgeError::ProfileNotFound(named.to_string())),
                [only] => Ok(only.profile_id.clone()),
                many => Err(ChromeBridgeError::ProfileRequired(choices(many))),
            }
        }

        /// Sends `{"type":"cmd","op":op,...params}` to a profile and waits for its `cmd_result`.
        /// Returns the extension's whole reply (`ok` plus `result` or `error`).
        pub fn send_command(
            &self,
            profile: Option<&str>,
            op: &str,
            params: &Value,
            timeout: Duration,
        ) -> Result<Value, ChromeBridgeError> {
            let profile_id = self.resolve_profile(profile)?;
            let req_id = format!("cmd-{}", self.next_req_id.fetch_add(1, Ordering::Relaxed));
            let mut payload = json!({ "type": "cmd", "id": req_id, "op": op });
            if let (Some(dst), Some(src)) = (payload.as_object_mut(), params.as_object()) {
                for (k, v) in src {
                    // The envelope keys are the host's, whatever the caller sent.
                    if !matches!(k.as_str(), "type" | "id" | "op") {
                        dst.insert(k.clone(), v.clone());
                    }
                }
            }
            self.send_and_wait(&profile_id, &req_id, &payload, timeout)
        }

        fn send_and_wait(
            &self,
            profile_id: &str,
            req_id: &str,
            payload: &Value,
            timeout: Duration,
        ) -> Result<Value, ChromeBridgeError> {
            let writer = {
                let guard = self.profiles.lock().expect("profiles lock poisoned");
                guard
                    .get(profile_id)
                    .map(|e| Arc::clone(&e.writer))
                    .ok_or_else(|| ChromeBridgeError::ProfileNotFound(profile_id.to_string()))?
            };

            let (tx, rx) = mpsc::channel();
            {
                let mut pend = self.pending.lock().expect("pending lock poisoned");
                pend.insert(req_id.to_string(), (profile_id.to_string(), tx));
            }

            let write_res = {
                let mut stream = writer.lock().expect("writer lock poisoned");
                let res = write_json_frame(&mut *stream, payload);
                if res.is_err() {
                    // A timed-out write may have left half a frame on the wire.
                    let _ = stream.shutdown(Shutdown::Both);
                }
                res
            };
            if let Err(err) = write_res {
                let mut pend = self.pending.lock().expect("pending lock poisoned");
                pend.remove(req_id);
                return Err(err);
            }

            match rx.recv_timeout(timeout) {
                Ok(reply) => Ok(reply),
                Err(_) => {
                    let mut pend = self.pending.lock().expect("pending lock poisoned");
                    pend.remove(req_id);
                    Err(ChromeBridgeError::Timeout(profile_id.to_string()))
                }
            }
        }

        /// Stops accepting, closes every connection, joins all threads and removes the
        /// socket file if it is still the one this server bound. Safe to call twice.
        pub fn shutdown(&mut self) {
            if self.stop.swap(true, Ordering::Relaxed) {
                return;
            }
            let _ = self.wake.shutdown(Shutdown::Both);
            if let Some(handle) = self.accept_thread.take() {
                let _ = handle.join();
            }
            let conns: Vec<Conn> =
                std::mem::take(&mut *self.conns.lock().expect("conns lock poisoned"));
            for conn in &conns {
                let _ = conn.stream.shutdown(Shutdown::Both);
            }
            for conn in conns {
                let _ = conn.handle.join();
            }
            self.profiles
                .lock()
                .expect("profiles lock poisoned")
                .clear();
            self.pending.lock().expect("pending lock poisoned").clear();

            // A newer server may have replaced the socket at this path; leave it alone.
            if fs::symlink_metadata(&self.socket_path)
                .is_ok_and(|m| (m.dev(), m.ino()) == self.socket_identity)
            {
                let _ = fs::remove_file(&self.socket_path);
            }
        }
    }

    impl Drop for ProbeServer {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    /// Pieces of a reply too big for one native message, by command id.
    type Chunks = HashMap<String, Vec<String>>;

    /// Replies that may be split (a screenshot), and the most pieces one may have.
    const MAX_CHUNKS: usize = 8;
    const MAX_PENDING_REPLIES: usize = 4;

    fn buffer_chunk(chunks: &mut Chunks, msg: &Value) {
        let id = msg.get("id").and_then(Value::as_str);
        let seq = msg.get("seq").and_then(Value::as_u64);
        let data = msg.get("data").and_then(Value::as_str);
        let (Some(id), Some(seq), Some(data)) = (id, seq, data) else {
            return;
        };
        if chunks.len() >= MAX_PENDING_REPLIES && !chunks.contains_key(id) {
            chunks.clear();
        }
        let parts = chunks.entry(id.to_string()).or_default();
        // An out-of-order or oversized piece poisons the reply; `join_chunks` then reports it.
        if seq as usize != parts.len() || parts.len() >= MAX_CHUNKS {
            chunks.insert(id.to_string(), vec![String::new(); MAX_CHUNKS + 1]);
            return;
        }
        parts.push(data.to_string());
    }

    /// Puts a split reply back together as `result.data_b64`, or turns it into a `chunk_mismatch`.
    fn join_chunks(chunks: &mut Chunks, mut msg: Value) -> Value {
        let Some(want) = msg["result"]["chunks"].as_u64() else {
            return msg;
        };
        let id = msg["id"].as_str().unwrap_or_default().to_string();
        let parts = chunks.remove(&id).unwrap_or_default();
        if parts.len() as u64 != want || parts.len() > MAX_CHUNKS {
            return json!({
                "type": "cmd_result",
                "id": msg["id"],
                "profile_id": msg["profile_id"],
                "ok": false,
                "error": {"code": "chunk_mismatch", "message": "a reply arrived in pieces and some were lost"},
            });
        }
        msg["result"]["data_b64"] = json!(parts.concat());
        if let Some(result) = msg["result"].as_object_mut() {
            result.remove("chunks");
        }
        msg
    }

    fn handle_connection(
        conn_id: u64,
        mut reader: UnixStream,
        profiles: Profiles,
        pending: PendingMap,
        stop: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        folders: Folders,
    ) {
        let Ok(writer_stream) = reader.try_clone() else {
            return;
        };
        let writer = Arc::new(Mutex::new(writer_stream));
        let mut registered_profile: Option<String> = None;
        let mut chunks: Chunks = HashMap::new();

        while !stop.load(Ordering::Relaxed) {
            let msg = match read_json_frame(&mut reader) {
                Ok(Some(v)) => v,
                Ok(None) => break,
                Err(_) => break,
            };

            let msg_type = msg
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            match msg_type.as_str() {
                "hello" => {
                    let Some(profile_id) = msg
                        .get("profile_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                    else {
                        let _ = write_reply(
                            &writer,
                            &json!({
                                "type": "error",
                                "code": "missing_profile_id",
                                "message": "hello requires a non-empty profile_id",
                            }),
                        );
                        continue;
                    };

                    let profile_label = msg
                        .get("profile_label")
                        .and_then(Value::as_str)
                        .unwrap_or(&profile_id)
                        .to_string();
                    let extension_id = msg
                        .get("extension_id")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    let tabs = msg
                        .get("tabs")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let version = msg
                        .get("version")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    paused.store(false, Ordering::Relaxed);
                    let chrome = chrome_profile(&folders.chrome, &profile_id);
                    let chrome_name = chrome.as_ref().map(|(_, name)| name.clone());

                    {
                        let mut guard = profiles.lock().expect("profiles lock poisoned");
                        // A second hello with another profile_id on this connection replaces
                        // the first registration, so the old entry cannot outlive its profile.
                        if let Some(previous) = registered_profile.take()
                            && previous != profile_id
                            && guard.get(&previous).is_some_and(|e| e.conn_id == conn_id)
                        {
                            guard.remove(&previous);
                        }
                        guard.insert(
                            profile_id.clone(),
                            ProfileEntry {
                                conn_id,
                                profile_label,
                                extension_id,
                                version,
                                tabs,
                                last_seen_ms: now_ms(),
                                chrome,
                                writer: Arc::clone(&writer),
                            },
                        );
                    }
                    registered_profile = Some(profile_id.clone());

                    let _ = write_reply(
                        &writer,
                        &json!({
                            "type": "hello_ack",
                            "profile_id": profile_id,
                            "ok": true,
                            "expected_version": crate::chrome_install::embedded_version(),
                            "chrome_profile": chrome_name,
                        }),
                    );
                }
                "ping" => {
                    if let Some(pid) = registered_profile.as_deref()
                        && let Some(entry) = profiles
                            .lock()
                            .expect("profiles lock poisoned")
                            .get_mut(pid)
                            .filter(|e| e.conn_id == conn_id)
                    {
                        entry.last_seen_ms = now_ms();
                    }
                    let _ = write_reply(
                        &writer,
                        &json!({
                            "type": "pong",
                            "id": msg.get("id").cloned().unwrap_or(Value::Null),
                            "profile_id": registered_profile,
                            "ts": now_ms(),
                        }),
                    );
                }
                // The extension says why it is about to disconnect.
                "bye" => {
                    if msg.get("reason").and_then(Value::as_str) == Some("paused") {
                        paused.store(true, Ordering::Relaxed);
                    }
                }
                "cmd_chunk" => buffer_chunk(&mut chunks, &msg),
                // Captions of a meeting the owner is taking notes of. Acknowledged only once
                // written, so the extension keeps what did not land.
                "meet_lines" if registered_profile.is_some() => {
                    match crate::meet_journal::append(&folders.meet, &msg, SystemTime::now()) {
                        Ok(()) => {
                            let _ = write_reply(
                                &writer,
                                &json!({
                                    "type": "meet_ack",
                                    "session": msg["session"],
                                    "batch": msg["batch"],
                                }),
                            );
                        }
                        Err(e) => eprintln!("hq host: meeting captions not kept: {e}"),
                    }
                }
                "pong" | "cdp_probe_result" | "tabs" | "cmd_result" => {
                    let msg = if msg_type == "cmd_result" {
                        join_chunks(&mut chunks, msg)
                    } else {
                        msg
                    };
                    if let Some(pid) = registered_profile.as_deref() {
                        let mut guard = profiles.lock().expect("profiles lock poisoned");
                        if let Some(entry) = guard.get_mut(pid).filter(|e| e.conn_id == conn_id) {
                            entry.last_seen_ms = now_ms();
                            if msg_type == "tabs"
                                && let Some(tabs) = msg.get("tabs").and_then(Value::as_array)
                            {
                                entry.tabs = tabs.clone();
                            }
                        }
                    }
                    if let Some(req_id) = msg.get("id").and_then(Value::as_str)
                        && let Some(pid) = registered_profile.as_deref()
                    {
                        let mut pend = pending.lock().expect("pending lock poisoned");
                        if pend.get(req_id).is_some_and(|(owner, _)| owner == pid)
                            && let Some((_, tx)) = pend.remove(req_id)
                        {
                            let _ = tx.send(msg);
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(pid) = registered_profile {
            let mut guard = profiles.lock().expect("profiles lock poisoned");
            if guard.get(&pid).is_some_and(|e| e.conn_id == conn_id) {
                guard.remove(&pid);
            }
        }
    }

    fn write_reply(
        writer: &Arc<Mutex<UnixStream>>,
        value: &Value,
    ) -> Result<(), ChromeBridgeError> {
        let mut guard = writer.lock().expect("writer lock poisoned");
        write_json_frame(&mut *guard, value)
    }

    /// Runs the stdio <-> Unix socket Native Messaging bridge.
    ///
    /// Connects to `socket_path`, forwards 4-byte LE JSON frames from `stdin`
    /// to the socket and from the socket to `stdout`, enforcing
    /// [`MAX_NATIVE_MESSAGE_BYTES`] in both directions.
    ///
    /// Returns as soon as either direction ends. A failure on the socket side
    /// (server gone, oversize frame) returns without waiting for stdin, so the
    /// caller can exit and Chrome sees the host disconnect; the thread blocked
    /// on stdin is left to die with the process. A failure on the stdin side
    /// (oversize or truncated frame) is always returned as an error.
    pub fn run_stdio_bridge(socket_path: &Path) -> Result<(), ChromeBridgeError> {
        run_bridge(socket_path, io::stdin(), io::stdout())
    }

    /// The bridge loop over any input and output, so a test can drive it without a
    /// child process. `run_stdio_bridge` is this with the process's stdin and stdout.
    pub(super) fn run_bridge<R, W>(
        socket_path: &Path,
        input: R,
        output: W,
    ) -> Result<(), ChromeBridgeError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        #[derive(PartialEq)]
        enum Side {
            StdinToSocket,
            SocketToStdout,
        }

        let sock_write = UnixStream::connect(socket_path)?;
        sock_write.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let sock_read = sock_write.try_clone()?;
        let (done_tx, done_rx) = mpsc::channel::<(Side, Result<(), ChromeBridgeError>)>();

        let tx_out = done_tx.clone();
        let sock_to_stdout = thread::spawn(move || {
            let res = (|| {
                let mut reader = sock_read;
                let mut out = output;
                while let Some(frame) = read_frame(&mut reader)? {
                    write_frame(&mut out, &frame)?;
                }
                Ok(())
            })();
            let _ = tx_out.send((Side::SocketToStdout, res));
        });

        let mut writer = sock_write;
        thread::spawn(move || {
            let res = (|| {
                let mut input = input;
                while let Some(frame) = read_frame(&mut input)? {
                    write_frame(&mut writer, &frame)?;
                }
                Ok(())
            })();
            // Report first, then close the socket. Closing first wakes the other
            // direction, whose clean end could reach the channel ahead of this
            // result and hide a stdin failure (an oversize frame) as a clean exit.
            let _ = done_tx.send((Side::StdinToSocket, res));
            let _ = writer.shutdown(Shutdown::Both);
        });

        let Ok((side, res)) = done_rx.recv() else {
            return Ok(());
        };
        if side == Side::SocketToStdout {
            return res;
        }
        // Stdin ended: the socket is being shut down, so the other direction finishes promptly.
        let _ = sock_to_stdout.join();
        let out_res = done_rx.recv().map_or(Ok(()), |(_, r)| r);
        res.and(out_res)
    }
}

#[cfg(unix)]
pub use unix_impl::{ProbeServer, run_stdio_bridge};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    #[test]
    fn derive_extension_id_matches_manifest_and_native_host_template() {
        let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/chrome-extension/manifest.json");
        let manifest_raw = std::fs::read_to_string(&manifest_path)
            .expect("packages/chrome-extension/manifest.json should exist");
        let manifest: Value = serde_json::from_str(&manifest_raw).expect("valid manifest JSON");
        let key = manifest["key"]
            .as_str()
            .expect("manifest.json must contain a deterministic public key");

        let derived = derive_extension_id(key).expect("key should derive a valid extension ID");
        assert_eq!(derived.len(), 32);
        assert!(
            derived.bytes().all(|b| (b'a'..=b'p').contains(&b)),
            "extension ID must use Chrome's a-p nibble alphabet: {derived}"
        );
        // Repeat derivation to confirm determinism.
        assert_eq!(derived, derive_extension_id(key).unwrap());

        let host_manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/chrome-extension/online.agenthq.browser.json");
        let host_raw = std::fs::read_to_string(&host_manifest_path)
            .expect("online.agenthq.browser.json should exist");
        let host_manifest: Value =
            serde_json::from_str(&host_raw).expect("valid native host manifest JSON");
        let expected_origin = format!("chrome-extension://{derived}/");
        let origins = host_manifest["allowed_origins"]
            .as_array()
            .expect("allowed_origins array");
        assert!(
            origins.iter().any(|v| v.as_str() == Some(&expected_origin)),
            "allowed_origins should pin {expected_origin}, got {origins:?}"
        );
    }

    /// Regression: the stdin result must win the race against the socket side's clean end.
    /// Before, the stdin thread shut the socket down before reporting, so the other
    /// direction could report `Ok` first and an oversize frame exited 0 (flaky in CI).
    ///
    /// The server here is a bare acceptor that holds each connection until the bridge closes it,
    /// and the test waits for every round to be served before the next: 300 back-to-back rounds
    /// can outrun the acceptor. A listener's queue holds 128 on macOS (Rust's default `listen` backlog there; Linux's is far larger), so
    /// round 128 was refused with `ConnectionRefused` on a Mac, every run.
    #[cfg(unix)]
    #[test]
    fn oversize_stdin_frame_is_always_an_error() {
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        let dir = tempfile::Builder::new()
            .prefix("hqcb-")
            .tempdir_in("/tmp")
            .expect("tempdir");
        let sock = dir.path().join("cb.sock");
        let listener = UnixListener::bind(&sock).expect("bind");
        let accepted = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let acceptor = {
            let (accepted, stop) = (Arc::clone(&accepted), Arc::clone(&stop));
            std::thread::spawn(move || {
                while let Ok((mut conn, _)) = listener.accept() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    // Hold the connection open until the bridge closes it, as a real server
                    // does: a server that hangs up first is a clean end on the socket side.
                    let _ = io::copy(&mut conn, &mut io::sink());
                    accepted.fetch_add(1, Ordering::SeqCst);
                }
            })
        };

        for round in 0..300 {
            let header = ((MAX_NATIVE_MESSAGE_BYTES + 10) as u32)
                .to_le_bytes()
                .to_vec();
            let res = unix_impl::run_bridge(&sock, Cursor::new(header), io::sink());
            assert!(
                matches!(res, Err(ChromeBridgeError::MessageTooLarge { .. })),
                "round {round}: oversize stdin frame must fail the bridge, got {res:?}"
            );
            // Never more than one connection waits in the queue.
            let deadline = Instant::now() + Duration::from_secs(10);
            while accepted.load(Ordering::SeqCst) <= round {
                assert!(
                    Instant::now() < deadline,
                    "round {round}: the server never accepted the connection"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        stop.store(true, Ordering::SeqCst);
        drop(UnixStream::connect(&sock)); // wakes the blocked accept so the thread ends
        acceptor.join().expect("acceptor thread");
    }

    #[test]
    fn framing_round_trip_4byte_le_json() {
        let mut buf = Vec::new();
        let msg = json!({
            "type": "hello",
            "profile_id": "prof-1",
            "profile_label": "Work",
            "tabs": [{"id": 1, "url": "https://example.com"}]
        });

        write_json_frame(&mut buf, &msg).expect("write frame");
        let declared_len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        assert_eq!(declared_len, buf.len() - 4);

        let mut cursor = Cursor::new(buf);
        let decoded = read_json_frame(&mut cursor)
            .expect("read frame")
            .expect("some frame");
        assert_eq!(decoded, msg);
        assert_eq!(read_json_frame(&mut cursor).expect("clean EOF"), None);
    }

    #[test]
    fn size_guard_rejects_oversize_payloads_on_write_and_read() {
        let oversize = vec![b'x'; MAX_NATIVE_MESSAGE_BYTES + 1];
        let mut out = Vec::new();
        let write_err = write_frame(&mut out, &oversize).unwrap_err();
        assert!(
            matches!(
                write_err,
                ChromeBridgeError::MessageTooLarge {
                    len,
                    max: MAX_NATIVE_MESSAGE_BYTES
                } if len == MAX_NATIVE_MESSAGE_BYTES + 1
            ),
            "unexpected error: {write_err:?}"
        );

        let mut wire = ((MAX_NATIVE_MESSAGE_BYTES + 1) as u32)
            .to_le_bytes()
            .to_vec();
        wire.extend_from_slice(b"{}");
        let mut cursor = Cursor::new(wire);
        let read_err = read_frame(&mut cursor).unwrap_err();
        assert!(
            matches!(
                read_err,
                ChromeBridgeError::MessageTooLarge {
                    len,
                    max: MAX_NATIVE_MESSAGE_BYTES
                } if len == MAX_NATIVE_MESSAGE_BYTES + 1
            ),
            "unexpected error: {read_err:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn socket_permissions_0600_and_multi_profile_registration() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixStream;
        use std::time::Duration;

        let dir = tempfile::Builder::new()
            .prefix("hqcb-")
            .tempdir_in("/tmp")
            .expect("tempdir");
        let sock_path = dir.path().join("cb.sock");
        let mut server = ProbeServer::bind(sock_path.clone()).expect("bind probe server");

        let mode = std::fs::metadata(&sock_path)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "socket must be 0600, got {mode:#o}");

        // Simulate two concurrent Chrome profiles connecting simultaneously.
        let mut client_a = UnixStream::connect(&sock_path).expect("connect profile A");
        let mut client_b = UnixStream::connect(&sock_path).expect("connect profile B");

        write_json_frame(
            &mut client_a,
            &json!({
                "type": "hello",
                "profile_id": "profile-alpha",
                "profile_label": "Personal",
                "tabs": [{"id": 10, "url": "https://example.com"}]
            }),
        )
        .expect("send hello A");
        write_json_frame(
            &mut client_b,
            &json!({
                "type": "hello",
                "profile_id": "profile-beta",
                "profile_label": "Work",
                "tabs": [{"id": 20, "url": "chrome://extensions"}]
            }),
        )
        .expect("send hello B");

        let ack_a = read_json_frame(&mut client_a).unwrap().unwrap();
        let ack_b = read_json_frame(&mut client_b).unwrap().unwrap();
        assert_eq!(ack_a["type"], "hello_ack");
        assert_eq!(ack_a["profile_id"], "profile-alpha");
        assert_eq!(ack_b["type"], "hello_ack");
        assert_eq!(ack_b["profile_id"], "profile-beta");

        let profiles = server.profiles();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].profile_id, "profile-alpha");
        assert_eq!(profiles[0].profile_label, "Personal");
        assert_eq!(profiles[1].profile_id, "profile-beta");
        assert_eq!(profiles[1].profile_label, "Work");

        // Verify keep-alive ping -> pong from profile A.
        write_json_frame(
            &mut client_a,
            &json!({ "type": "ping", "id": "ka-1", "profile_id": "profile-alpha" }),
        )
        .expect("send ping A");
        let pong_a = read_json_frame(&mut client_a).unwrap().unwrap();
        assert_eq!(pong_a["type"], "pong");
        assert_eq!(pong_a["id"], "ka-1");

        // Verify server-initiated cdp_probe routed to profile B returns structured error on chrome:// tab.
        let mut client_b_responder = client_b.try_clone().expect("clone stream B");
        let responder = std::thread::spawn(move || {
            let req = read_json_frame(&mut client_b_responder).unwrap().unwrap();
            assert_eq!(req["type"], "cdp_probe");
            assert_eq!(req["tab_id"], 20);
            write_json_frame(
                &mut client_b_responder,
                &json!({
                    "type": "cdp_probe_result",
                    "id": req["id"],
                    "profile_id": "profile-beta",
                    "tab_id": 20,
                    "ok": false,
                    "error": {
                        "code": "restricted_tab",
                        "message": "Cannot attach chrome.debugger to restricted URL: chrome://extensions"
                    }
                }),
            )
            .unwrap();
        });

        let probe_res = server
            .send_cdp_probe("profile-beta", 20, Duration::from_secs(2))
            .expect("cdp_probe reply");
        responder.join().unwrap();
        assert_eq!(probe_res["ok"], false);
        assert_eq!(probe_res["error"]["code"], "restricted_tab");

        drop(client_a);
        drop(client_b);
        server.shutdown();
        assert!(!sock_path.exists(), "socket should be removed on shutdown");
    }

    #[cfg(unix)]
    fn short_tempdir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("hqcb-")
            .tempdir_in("/tmp")
            .expect("tempdir")
    }

    #[cfg(unix)]
    fn hello(stream: &mut std::os::unix::net::UnixStream, profile_id: &str) -> Value {
        write_json_frame(
            stream,
            &json!({ "type": "hello", "profile_id": profile_id, "tabs": [] }),
        )
        .expect("send hello");
        read_json_frame(stream).unwrap().expect("hello_ack")
    }

    #[cfg(unix)]
    #[test]
    fn repeated_hello_with_new_profile_id_drops_the_old_entry() {
        use std::os::unix::net::UnixStream;

        let dir = short_tempdir();
        let sock_path = dir.path().join("cb.sock");
        let mut server = ProbeServer::bind(sock_path.clone()).expect("bind");
        let mut client = UnixStream::connect(&sock_path).unwrap();

        assert_eq!(hello(&mut client, "first")["profile_id"], "first");
        assert_eq!(hello(&mut client, "second")["profile_id"], "second");

        let ids: Vec<String> = server
            .profiles()
            .into_iter()
            .map(|p| p.profile_id)
            .collect();
        assert_eq!(ids, ["second"]);

        drop(client);
        for _ in 0..100 {
            if server.profiles().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            server.profiles().is_empty(),
            "closing the connection must clear the entry"
        );
        server.shutdown();
    }

    #[cfg(unix)]
    #[test]
    fn reply_from_a_different_profile_does_not_complete_a_pending_request() {
        use std::os::unix::net::UnixStream;
        use std::time::Duration;

        let dir = short_tempdir();
        let sock_path = dir.path().join("cb.sock");
        let server = ProbeServer::bind(sock_path.clone()).expect("bind");
        let mut victim = UnixStream::connect(&sock_path).unwrap();
        let mut other = UnixStream::connect(&sock_path).unwrap();
        hello(&mut victim, "victim");
        hello(&mut other, "other");

        // `other` answers every id it can guess; the request to `victim` must still time out.
        let mut other_clone = other.try_clone().unwrap();
        let spoofer = std::thread::spawn(move || {
            for n in 1..=3 {
                let _ = write_json_frame(
                    &mut other_clone,
                    &json!({ "type": "pong", "id": format!("ping-{n}") }),
                );
            }
        });
        let res = server.send_ping("victim", Duration::from_millis(500));
        spoofer.join().unwrap();
        assert!(
            matches!(res, Err(ChromeBridgeError::Timeout(_))),
            "got {res:?}"
        );
        drop((victim, other));
    }

    #[cfg(unix)]
    #[test]
    fn restart_reuses_the_path_and_profiles_reregister() {
        use std::os::unix::net::UnixStream;

        let dir = short_tempdir();
        let sock_path = dir.path().join("cb.sock");

        let mut first = ProbeServer::bind(sock_path.clone()).expect("bind first");
        let mut client = UnixStream::connect(&sock_path).unwrap();
        hello(&mut client, "p1");
        assert_eq!(first.profiles().len(), 1);

        first.shutdown();
        assert!(!sock_path.exists());
        assert!(
            read_json_frame(&mut client).ok().flatten().is_none(),
            "shutdown must close open connections"
        );

        let mut second = ProbeServer::bind(sock_path.clone()).expect("bind second");
        let mut again = UnixStream::connect(&sock_path).unwrap();
        assert_eq!(hello(&mut again, "p1")["type"], "hello_ack");
        assert_eq!(second.profiles().len(), 1);

        // Dropping the first (already shut down) server must not unlink the second's socket.
        drop(first);
        assert!(sock_path.exists());
        second.shutdown();
    }

    #[cfg(unix)]
    #[test]
    fn meeting_captions_are_written_before_they_are_acknowledged() {
        let tmp = short_tempdir();
        let socket = tmp.path().join("b.sock");
        let _server = ProbeServer::bind(socket.clone()).unwrap();
        let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        hello(&mut stream, "p1");
        let session = "m-0123456789abcdef";
        write_json_frame(
            &mut stream,
            &json!({
                "type": "meet_lines", "session": session, "batch": "b1", "ended": true,
                "meeting": {"title": "Weekly sync"},
                "lines": [{"id": 1, "who": "Sam", "text": "hi", "at": 1}],
            }),
        )
        .unwrap();
        let ack = read_json_frame(&mut stream).unwrap().unwrap();
        assert_eq!(ack["type"], "meet_ack");
        assert_eq!(ack["batch"], "b1");
        let kept = crate::meet_journal::read(&tmp.path().join("meet"), session).unwrap();
        assert_eq!(kept["lines"][0]["text"], "hi");
    }

    #[test]
    fn bind_replaces_a_stale_socket_but_refuses_other_files() {
        use std::os::unix::net::UnixListener;

        let dir = short_tempdir();
        let stale = dir.path().join("stale.sock");
        drop(UnixListener::bind(&stale).unwrap());
        assert!(
            stale.exists(),
            "dropping a listener leaves the socket file behind"
        );
        let mut server = ProbeServer::bind(stale.clone()).expect("stale socket is replaced");
        server.shutdown();

        let regular = dir.path().join("precious.txt");
        std::fs::write(&regular, b"keep me").unwrap();
        let err = ProbeServer::bind(regular.clone())
            .err()
            .expect("must refuse");
        assert!(
            matches!(err, ChromeBridgeError::Io(ref e) if e.kind() == io::ErrorKind::AlreadyExists)
        );
        assert_eq!(std::fs::read(&regular).unwrap(), b"keep me");

        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".hqcb-"))
            .collect();
        assert!(leftovers.is_empty(), "staging directory must be cleaned up");
    }
}
