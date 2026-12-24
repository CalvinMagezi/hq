//! The machine's own key, and where it is kept.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rand::RngCore as _;
use rand::rngs::OsRng;
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::error::{LockboxError, Result};

pub(crate) const KEY_LEN: usize = 32;

/// The key that wraps every item's own key.
#[derive(Clone)]
pub struct MasterKey(Zeroizing<[u8; KEY_LEN]>);

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey")
    }
}

impl MasterKey {
    pub fn generate() -> Self {
        let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
        OsRng.fill_bytes(&mut *bytes);
        Self(bytes)
    }

    pub fn from_text(text: &str) -> Option<Self> {
        let raw = Zeroizing::new(STANDARD.decode(text.trim()).ok()?);
        let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
        if raw.len() != KEY_LEN {
            return None;
        }
        bytes.copy_from_slice(&raw);
        Some(Self(bytes))
    }

    /// For the place that keeps the key (a [`KeySource`]) and nothing else.
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(STANDARD.encode(*self.0))
    }

    pub(crate) fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// Says which key sealed something without saying anything about the key.
    pub(crate) fn id(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"hq-lockbox/1/key-id\0");
        h.update(*self.0);
        STANDARD.encode(&h.finalize()[..9])
    }
}

/// Where this machine keeps its key.
pub trait KeySource: Send + Sync {
    /// The key, `None` when none was made yet. A place that cannot be read is an error, never
    /// `None`: a new key made over an unreadable one would lose everything sealed with it.
    fn load(&self) -> Result<Option<MasterKey>>;
    /// Keeps a new key. Called only when the Lockbox is empty.
    fn save(&self, key: &MasterKey) -> Result<()>;
}

/// An owner-only file: Linux, where there is no keychain every install has.
pub struct FileKey(pub PathBuf);

impl KeySource for FileKey {
    fn load(&self) -> Result<Option<MasterKey>> {
        match std::fs::read_to_string(&self.0).map(Zeroizing::new) {
            Ok(text) => MasterKey::from_text(&text)
                .map(Some)
                .ok_or_else(|| LockboxError::NoKey("its file is damaged".into())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(LockboxError::NoKey(e.kind().to_string())),
        }
    }

    fn save(&self, key: &MasterKey) -> Result<()> {
        write_private(&self.0, key.to_text().as_bytes())
    }
}

/// A key the program was given when it started (the phone app holds it in the Android Keystore).
pub struct OnceKey(pub MasterKey);

impl KeySource for OnceKey {
    fn load(&self) -> Result<Option<MasterKey>> {
        Ok(Some(self.0.clone()))
    }
    fn save(&self, _: &MasterKey) -> Result<()> {
        Err(LockboxError::NoKey("it is kept outside HQ".into()))
    }
}

/// A machine that was given no key: everything that needs one says why.
pub struct NoKey(pub &'static str);

impl KeySource for NoKey {
    fn load(&self) -> Result<Option<MasterKey>> {
        Err(LockboxError::NoKey(self.0.into()))
    }
    fn save(&self, _: &MasterKey) -> Result<()> {
        Err(LockboxError::NoKey(self.0.into()))
    }
}

/// A source read once per process. A keychain read starts a program, and an answer does not change
/// while HQ runs.
pub(crate) struct Cached {
    source: Arc<dyn KeySource>,
    key: OnceLock<MasterKey>,
}

impl Cached {
    pub(crate) fn new(source: Arc<dyn KeySource>) -> Self {
        Self {
            source,
            key: OnceLock::new(),
        }
    }

    /// The key; `None` when none was made yet.
    pub(crate) fn load(&self) -> Result<Option<MasterKey>> {
        if let Some(k) = self.key.get() {
            return Ok(Some(k.clone()));
        }
        let found = self.source.load()?;
        if let Some(k) = &found {
            let _ = self.key.set(k.clone());
        }
        Ok(found)
    }

    /// Makes and keeps a key, and reads it back: a place that did not keep it must fail now, not
    /// after something was sealed with it.
    pub(crate) fn create(&self) -> Result<MasterKey> {
        let key = MasterKey::generate();
        self.source.save(&key)?;
        match self.source.load()? {
            Some(back) if back.bytes() == key.bytes() => {
                let _ = self.key.set(key.clone());
                Ok(key)
            }
            _ => Err(LockboxError::NoKey("the new key was not kept".into())),
        }
    }
}

/// Writes a file only the owner can read, whole or not at all.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| LockboxError::Invalid("no folder".into()))?;
    private_dir(dir)?;
    let mut tag = [0u8; 8];
    OsRng.fill_bytes(&mut tag);
    let tmp = dir.join(format!(".{}.tmp", u64::from_le_bytes(tag)));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let done = options.open(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(done?)
}

pub(crate) fn private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
