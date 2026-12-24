//! A saved login's values as the vault holds them: encrypted, under a key in HQ's own folder.
//!
//! On a Mac the vault is the Keychain, and an entry the `security` tool wrote is given to anything
//! that runs that tool as the owner, a coding agent included: agents need the Keychain for their
//! own sign-in, so it cannot be closed to them. HQ's folder is closed to them. So the Keychain
//! holds what only a program that can read the key can use. The entry's name is part of what is
//! sealed, so one entry cannot be put in another's place.

use super::{Fail, SERVICE, fail};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use std::fs;
use std::io::Write;
use std::path::Path;
use zeroize::Zeroizing;

/// What a sealed value starts with. The rest is hex: the nonce, then the sealed bytes.
const MARK: &str = "hqsealed1:";
const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;
/// The key's file, beside the saved-logins index.
const KEY_FILE: &str = "logins.key";

pub(super) struct Sealer(LessSafeKey);

fn unreadable() -> Fail {
    fail(
        "login_unreadable",
        "a saved login cannot be opened with this computer's key; remove it and add it again",
    )
}

impl Sealer {
    /// The key in `dir`, or `None` when none was made yet.
    fn find(dir: &Path) -> Result<Option<Self>, Fail> {
        match fs::read(dir.join(KEY_FILE)) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let key = UnboundKey::new(&CHACHA20_POLY1305, &bytes).map_err(|_| unreadable())?;
                Ok(Some(Self(LessSafeKey::new(key))))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(fail(
                "login_unreadable",
                format!("the saved-logins key could not be read: {e}"),
            )),
        }
    }

    /// The key in `dir`, made the first time. The folder exists already.
    pub(super) fn open(dir: &Path) -> Result<Self, Fail> {
        if let Some(found) = Self::find(dir)? {
            return Ok(found);
        }
        let failed = |e: std::io::Error| fail("write_failed", format!("saved-logins key: {e}"));
        let mut key = Zeroizing::new([0u8; KEY_BYTES]);
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, key.as_mut());
        // Written whole under another name first: two programs that start together must not end
        // with a key one of them has already sealed under and the other replaced.
        let mut tmp = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .tempfile_in(dir)
            .map_err(failed)?;
        tmp.write_all(key.as_ref()).map_err(failed)?;
        tmp.as_file().sync_all().map_err(failed)?;
        match tmp.persist_noclobber(dir.join(KEY_FILE)) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(e.error)),
        }
        Self::find(dir)?.ok_or_else(unreadable)
    }

    pub(super) fn seal(&self, entry: &str, value: &str) -> Result<String, Fail> {
        let mut nonce = [0u8; NONCE_BYTES];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut nonce);
        let mut bytes = Zeroizing::new(value.as_bytes().to_vec());
        let tag = self
            .0
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(bound_to(entry)),
                &mut bytes,
            )
            .map_err(|_| fail("write_failed", "the login could not be encrypted"))?;
        Ok(format!(
            "{MARK}{}{}{}",
            hex::encode(nonce),
            hex::encode(bytes.as_slice()),
            hex::encode(tag.as_ref())
        ))
    }

    pub(super) fn unseal(&self, entry: &str, stored: &str) -> Result<Zeroizing<String>, Fail> {
        let text = stored.strip_prefix(MARK).ok_or_else(unreadable)?;
        let mut bytes = Zeroizing::new(hex::decode(text).map_err(|_| unreadable())?);
        if bytes.len() < NONCE_BYTES {
            return Err(unreadable());
        }
        let (nonce, sealed) = bytes.split_at_mut(NONCE_BYTES);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| unreadable())?;
        let plain = self
            .0
            .open_in_place(nonce, Aad::from(bound_to(entry)), sealed)
            .map_err(|_| unreadable())?;
        std::str::from_utf8(plain)
            .map(|s| Zeroizing::new(s.to_string()))
            .map_err(|_| unreadable())
    }
}

fn bound_to(entry: &str) -> Vec<u8> {
    format!("{SERVICE}/{entry}").into_bytes()
}

pub(super) fn is_sealed(stored: &str) -> bool {
    stored.starts_with(MARK)
}
