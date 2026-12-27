//! The sign-in file: this device's host id and the account's tokens, readable by the owner only.
//!
//! It lives beside `config.yaml` and is not the config, so backups, a standby's copy of HQ and
//! model handovers never carry it. A renewal gives a new refresh token and ends the old one, so
//! every change happens under a lock that other `hq` processes on this device also take.

use std::io;
use std::path::{Path, PathBuf};

use hq_core::config::HqConfig;
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "chatgpt-plan.json";

/// The file's path: next to the config file in force for writing.
pub fn path() -> PathBuf {
    HqConfig::config_file_path().with_file_name(FILE_NAME)
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    /// This device, as OpenAI knows it. Made once and kept through sign-outs.
    pub host_id: String,
    /// What OpenAI registered for this device and account.
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub tokens: Option<Tokens>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// Unix seconds.
    pub expires_at: i64,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("connected", &self.tokens.is_some())
            .finish_non_exhaustive()
    }
}

/// The stored account; a missing or unreadable file is an account that never signed in.
pub fn read(path: &Path) -> Account {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Whether a sign-in is stored.
pub fn connected() -> bool {
    read(&path()).tokens.is_some()
}

pub(super) fn write(path: &Path, account: &Account) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        hq_core::fs_private::create_private_dir_all(dir)?;
    }
    let text = serde_json::to_string(account).map_err(io::Error::other)?;
    hq_core::fs_private::write_private_atomic(path, text, |_| Ok(()))
}

/// The account with a host id, made and saved on first use.
pub(super) fn with_host_id(path: &Path) -> io::Result<Account> {
    let _held = Lock::take(path)?;
    let mut account = read(path);
    if account.host_id.is_empty() {
        account.host_id = format!("urn:uuid:{}", uuid::Uuid::new_v4());
        write(path, &account)?;
    }
    Ok(account)
}

/// Held while the file is read and changed. Released when dropped, and by the system when the
/// process ends.
pub(super) struct Lock {
    _file: std::fs::File,
}

impl Lock {
    /// Blocks until this process holds the lock, so call it off the async runtime.
    pub(super) fn take(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            hq_core::fs_private::create_private_dir_all(dir)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: flock on a descriptor this function owns.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(not(unix))]
        file.lock()?;
        Ok(Self { _file: file })
    }
}
