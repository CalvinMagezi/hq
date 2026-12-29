//! Moving running terminals to a new build of the host.
//!
//! The host replaces its own program in place (`exec`). The process stays the same one, so the
//! programs in the terminals are still its children, launchd or systemd see nothing happen, and
//! macOS keeps the permissions and Keychain access it already granted. The open terminals and the
//! lock on the host directory stay open across the `exec`; what the host knows about each terminal
//! goes in a file that has no name.
//!
//! This covers a restart somebody asked for: an update, `hq host reload`. A host that crashes or
//! is killed still takes its terminals with it, and resumable agents are started again as before.

use crate::host::Host;
use crate::tty;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the two images have to agree on. Raise it when [`PaneHandoff`] changes in a way an older
/// reader would get wrong, and keep reading the older ones.
pub const VERSION: u32 = 1;
/// `<pid>:<descriptor>`, set for the new image. The process id keeps a child that inherits the
/// variable from reading it as its own.
const ENV: &str = "HQ_HOST_HANDOFF";
/// How long a binary gets to say what it can take over. A new build's first run is scanned on
/// macOS, which takes a while.
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
const ASK_POLL: Duration = Duration::from_millis(20);
const MANIFEST_FILE: &str = "handoff.tmp";
const MANIFEST_MODE: u32 = 0o600;

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    lock_fd: RawFd,
    panes: Vec<PaneHandoff>,
}

/// One terminal, as the old image tells the new one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PaneHandoff {
    pub name: String,
    pub tty_fd: RawFd,
    pub pid: Option<u32>,
    pub exit: Option<u32>,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub agent: Option<String>,
    pub sandbox: Option<crate::sandbox::SandboxSpec>,
    pub idle_ttl_secs: Option<u64>,
    /// When the host ends it by itself, in unix seconds. Absent from an older image.
    #[serde(default)]
    pub ends_at: Option<u64>,
    #[serde(default)]
    pub meta: std::collections::BTreeMap<String, String>,
    /// The command that starts it again and the names of its extra variables, when it has one.
    pub resume: Option<(Vec<String>, Vec<String>)>,
    pub resume_argv: Option<Vec<String>>,
    /// The secret its hooks report with.
    pub token: Option<String>,
    pub egress: Option<(u16, Vec<crate::egress::Rule>)>,
    pub staged: Option<PathBuf>,
    pub rows: u16,
    pub cols: u16,
    pub scrollback_rows: usize,
    pub bytes: u64,
    pub quiet_ms: u64,
    pub age_ms: u64,
    pub state_seq: u64,
    pub done: bool,
    pub announced: Option<crate::detect::AgentState>,
    pub detect_as: Option<String>,
    pub reported: Option<(crate::detect::AgentState, String)>,
    pub session_id: Option<String>,
    pub dialog_seq: Option<(u64, u64)>,
    #[serde(with = "packed")]
    pub scrollback: Vec<u8>,
    #[serde(with = "packed")]
    pub screen: Vec<u8>,
    pub alternate: Option<String>,
    pub title: String,
}

/// Terminal output as base64, which is a quarter of the size of a JSON list of numbers.
mod packed {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

/// Whether the program at `exe` can take over this image's terminals: it is asked, by running
/// `<exe> host handoff-version`. A build from before this answers with an error.
pub fn supports(exe: &Path) -> bool {
    let child = Command::new(exe)
        .args(["host", "handoff-version"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let deadline = Instant::now() + ASK_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(ASK_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let Ok(out) = child.wait_with_output() else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .any(|v| v.parse() == Ok(VERSION))
}

/// What `Server::serve` hands back when it was asked to make way for another image: the terminals
/// still running and the lock on the host directory. Dropping it stops the agents the way a stop
/// does, so a caller that cannot or will not hand over loses nothing it would not have before.
pub struct Handover {
    host: Arc<Host>,
    lock: File,
    dir: PathBuf,
}

impl Handover {
    pub(crate) fn new(host: Arc<Host>, lock: File, dir: PathBuf) -> Self {
        Self { host, lock, dir }
    }

    /// Becomes `exe`, started with this process's arguments, keeping the terminals. Only returns
    /// when that did not happen, with why.
    ///
    /// The caller must have stopped serving. Terminals are moved; agents driven over ACP, and
    /// Linux sandboxes (which die with the thread that started them), are stopped here and started
    /// again by the new image from their saved command.
    pub fn exec(self, exe: &Path) -> io::Error {
        if !supports(exe) {
            return io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{} cannot take over running terminals", exe.display()),
            );
        }
        self.host
            .hand_over(|panes| replace(exe, &self.dir, &self.lock, panes))
    }
}

impl Drop for Handover {
    fn drop(&mut self) {
        self.host.shutdown();
    }
}

fn replace(exe: &Path, dir: &Path, lock: &File, panes: Vec<PaneHandoff>) -> io::Error {
    let manifest = Manifest {
        version: VERSION,
        lock_fd: lock.as_raw_fd(),
        panes,
    };
    let file = match unnamed(dir, &manifest) {
        Ok(f) => f,
        Err(e) => return e,
    };
    let keep = |on| tty::keep_across_exec(&file, on).and_then(|()| tty::keep_across_exec(lock, on));
    if let Err(e) = keep(true) {
        return e;
    }
    let failed = Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(ENV, format!("{}:{}", std::process::id(), file.as_raw_fd()))
        .exec();
    let _ = keep(false);
    failed
}

/// The manifest in a 0600 file that is unlinked before anything is written to it.
fn unnamed(dir: &Path, manifest: &Manifest) -> io::Result<File> {
    let path = dir.join(MANIFEST_FILE);
    let _ = std::fs::remove_file(&path);
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(MANIFEST_MODE)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    file.write_all(&serde_json::to_vec(manifest).map_err(io::Error::other)?)?;
    file.rewind()?;
    Ok(file)
}

/// What an earlier image of this process left for this one.
pub struct Inherited {
    pub(crate) lock: File,
    pub(crate) panes: Vec<(PaneHandoff, io::Result<OwnedFd>)>,
}

impl Inherited {
    /// Takes what was left, or None for an ordinary start. Call it first thing: until then the
    /// descriptors would leak into any program this one starts.
    ///
    /// An error means terminals were left but cannot be read. Exit: that closes them, and the
    /// next start brings the resumable agents back.
    pub fn from_env() -> Option<io::Result<Self>> {
        let value = std::env::var(ENV).ok()?;
        let (pid, fd) = value.split_once(':')?;
        if pid.parse() != Ok(std::process::id()) {
            return None;
        }
        Some(Self::read(fd))
    }

    fn read(fd: &str) -> io::Result<Self> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        let fd = fd.parse().map_err(|_| bad(format!("{ENV} names {fd:?}")))?;
        let file = File::from(tty::inherited(fd)?);
        let manifest: Manifest =
            serde_json::from_reader(io::BufReader::new(file)).map_err(|e| bad(e.to_string()))?;
        if manifest.version != VERSION {
            return Err(bad(format!(
                "handoff version {}, this build reads {VERSION}",
                manifest.version
            )));
        }
        let lock = File::from(tty::inherited(manifest.lock_fd)?);
        let panes = manifest
            .panes
            .into_iter()
            .map(|p| {
                let tty = tty::inherited(p.tty_fd);
                (p, tty)
            })
            .collect();
        Ok(Self { lock, panes })
    }

    /// The terminals that were handed over.
    pub fn terminals(&self) -> usize {
        self.panes.len()
    }
}
