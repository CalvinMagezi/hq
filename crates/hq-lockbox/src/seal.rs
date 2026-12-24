//! The seal: XChaCha20-Poly1305 with a random 24-byte nonce, from the RustCrypto crates.
//!
//! An item has a key of its own, so handing one item to another machine later never needs this
//! machine's key. The item's readable part is authenticated with its values, and the wrapped key is
//! bound to the item, so neither can be swapped between items.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore as _;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::item::{Meta, Secret};
use crate::keys::{KEY_LEN, MasterKey};

const VERSION: u32 = 1;
const NONCE_LEN: usize = 24;

#[derive(Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    data: String,
}

/// The item's key, wrapped for one machine.
#[derive(Serialize, Deserialize)]
struct Wrap {
    /// Which machine key opens it.
    to: String,
    key: Sealed,
}

/// An item as it lies on disk.
#[derive(Serialize, Deserialize)]
pub(crate) struct SealedItem {
    v: u32,
    /// The readable part, kept as the exact text that was authenticated.
    meta: String,
    wraps: Vec<Wrap>,
    secret: Sealed,
}

fn aad(what: &str, parts: &[&str]) -> Vec<u8> {
    let mut out = format!("hq-lockbox/{VERSION}/{what}").into_bytes();
    for p in parts {
        out.extend_from_slice(&(p.len() as u64).to_le_bytes());
        out.extend_from_slice(p.as_bytes());
    }
    out
}

fn seal(key: &[u8; KEY_LEN], plain: &[u8], aad: &[u8]) -> Sealed {
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let data = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .expect("sealing a short buffer cannot fail");
    Sealed {
        nonce: STANDARD.encode(nonce),
        data: STANDARD.encode(data),
    }
}

fn unseal(key: &[u8; KEY_LEN], sealed: &Sealed, aad: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let nonce = STANDARD.decode(&sealed.nonce).ok()?;
    let data = STANDARD.decode(&sealed.data).ok()?;
    if nonce.len() != NONCE_LEN {
        return None;
    }
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &data, aad })
        .ok()
        .map(Zeroizing::new)
}

impl SealedItem {
    pub(crate) fn new(meta: &Meta, secret: &Secret, master: &MasterKey) -> Self {
        let text = serde_json::to_string(meta).expect("meta serialises");
        let mut own = Zeroizing::new([0u8; KEY_LEN]);
        OsRng.fill_bytes(&mut *own);
        let to = master.id();
        let wrapped = seal(master.bytes(), &*own, &aad("wrap", &[&to, &meta.name]));
        let secret = seal(&own, &secret.to_bytes(), &aad("item", &[&text]));
        Self {
            v: VERSION,
            meta: text,
            wraps: vec![Wrap { to, key: wrapped }],
            secret,
        }
    }

    /// The readable part, not proven until [`Self::open`].
    pub(crate) fn meta(&self) -> Option<Meta> {
        (self.v == VERSION)
            .then(|| serde_json::from_str(&self.meta).ok())
            .flatten()
    }

    pub(crate) fn open(&self, master: &MasterKey) -> Option<(Meta, Secret)> {
        let meta = self.meta()?;
        let to = master.id();
        let wrap = self.wraps.iter().find(|w| w.to == to)?;
        let raw = unseal(master.bytes(), &wrap.key, &aad("wrap", &[&to, &meta.name]))?;
        let mut own = Zeroizing::new([0u8; KEY_LEN]);
        if raw.len() != KEY_LEN {
            return None;
        }
        own.copy_from_slice(&raw);
        let plain = unseal(&own, &self.secret, &aad("item", &[&self.meta]))?;
        Some((meta, Secret::from_bytes(&plain)?))
    }
}

/// Seals a whole file of HQ's own (the permissions), so nobody but HQ can add to it.
pub(crate) fn seal_file(what: &str, plain: &[u8], master: &MasterKey) -> Vec<u8> {
    serde_json::to_vec(&seal(master.bytes(), plain, &aad("file", &[what]))).expect("serialises")
}

pub(crate) fn open_file(
    what: &str,
    bytes: &[u8],
    master: &MasterKey,
) -> Option<Zeroizing<Vec<u8>>> {
    let sealed: Sealed = serde_json::from_slice(bytes).ok()?;
    unseal(master.bytes(), &sealed, &aad("file", &[what]))
}
