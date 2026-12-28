//! Text sent to the owner's devices (`docs/SEND_TO_DEVICES.md`): a short note, command, link or code
//! that the owner copies on another device.
//!
//! It is not an item. A Lockbox item is never handed out; this text exists to be handed back, to the
//! owner and nobody else. It borrows the Lockbox's key, record and Stop everything, lives in a folder
//! of its own, ends by itself and is never part of a vault backup.

use std::path::PathBuf;

use rand::RngCore as _;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};

use crate::error::{LockboxError, Result};
use crate::grants::Who;
use crate::keys::{MasterKey, write_private};
use crate::seal::{open_file, seal_file};
use crate::store::Lockbox;

/// The most one send may hold.
pub const SENT_MAX_BYTES: usize = 16 * 1024;
/// How long ordinary text waits.
pub const SENT_SECS: i64 = 24 * 3600;
/// How long text marked secret waits.
pub const SENT_SECRET_SECS: i64 = 10 * 60;
/// Waiting from one sender, so one that loops cannot fill the list.
pub const SENT_PER_SENDER: usize = 10;
/// Waiting from everybody together.
const SENT_ALL: usize = 40;

const SENT_DIR: &str = "sent";
const SENT_EXT: &str = "sent";
/// What the record calls it, where an item's name stands.
const RECORD_NAME: &str = "send-to-devices";

/// One piece of text waiting for the owner. No `Debug`: it may be a password.
#[derive(Clone, Serialize, Deserialize)]
pub struct Sent {
    pub id: String,
    /// Who sent it, as HQ knows them. Never what the sender wrote about themselves.
    pub from: String,
    /// Unix seconds.
    pub at: i64,
    pub until: i64,
    /// Shown covered, kept out of the keyboard's history, and gone in minutes.
    pub secret: bool,
    pub text: String,
}

/// The text as it is kept, or why it cannot be. Line ends at the very end are dropped, so that pasting
/// it into a terminal runs nothing by itself, and characters that change how text reads on a screen
/// are refused, so what the owner sees is what gets pasted.
fn checked(text: &str) -> Result<String> {
    let refuse = |why: &str| Err(LockboxError::Invalid(why.into()));
    let text = text.replace("\r\n", "\n");
    let text = text.trim_end_matches(['\n', '\r']);
    if text.trim().is_empty() {
        return refuse("there is no text to send");
    }
    if text.len() > SENT_MAX_BYTES {
        return Err(LockboxError::Invalid(format!(
            "the text is longer than {SENT_MAX_BYTES} bytes; save it as a note or a file instead"
        )));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return refuse("the text holds control characters, which could act when pasted");
    }
    if text
        .chars()
        .any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
    {
        return refuse("the text holds characters that change the order it is shown in");
    }
    Ok(text.to_string())
}

fn id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Lockbox {
    fn sent_path(&self, id: &str) -> PathBuf {
        self.dir().join(SENT_DIR).join(format!("{id}.{SENT_EXT}"))
    }

    fn sent_files(&self) -> Vec<(String, PathBuf)> {
        std::fs::read_dir(self.dir().join(SENT_DIR))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let id = path.file_stem()?.to_str()?.to_string();
                (path.extension()? == SENT_EXT && id_ok(&id)).then_some((id, path))
            })
            .collect()
    }

    /// Everything that opens with `key`, newest first. What has ended is removed on the way.
    fn waiting_sent(&self, key: &MasterKey) -> Vec<Sent> {
        let now = self.now();
        let mut out: Vec<Sent> = Vec::new();
        for (id, path) in self.sent_files() {
            let opened = std::fs::read(&path)
                .ok()
                .and_then(|bytes| open_file(&format!("{SENT_DIR}/{id}"), &bytes, key))
                .and_then(|plain| serde_json::from_slice::<Sent>(&plain).ok())
                .filter(|s| s.id == id);
            match opened {
                Some(s) if s.until > now => out.push(s),
                Some(_) => drop(std::fs::remove_file(&path)),
                // Changed, or sealed with a key that is gone: it can never be read again.
                None => drop(std::fs::remove_file(&path)),
            }
        }
        out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// Keeps `text` for the owner. Refused while the Lockbox is shut.
    pub fn send_text(&self, who: &Who, text: &str, secret: bool) -> Result<Sent> {
        let text = checked(text)?;
        let _lock = self.lock()?;
        let key = self.key_or_new()?;
        // After the lock and the key, so that a stop while this waited counts.
        if self.is_frozen() {
            return Err(LockboxError::Frozen);
        }
        // The owner reads this list, so what they sent themselves says so.
        let from = match who {
            Who::Owner => "you".to_string(),
            other => other.to_string(),
        };
        let waiting = self.waiting_sent(&key);
        if waiting.iter().filter(|s| s.from == from).count() >= SENT_PER_SENDER
            || waiting.len() >= SENT_ALL
        {
            return Err(LockboxError::Invalid(
                "too much sent text is waiting; the owner removes some on the Send page, or it ends by itself"
                    .into(),
            ));
        }
        let mut raw = [0u8; 16];
        OsRng.fill_bytes(&mut raw);
        let id = raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let at = self.now();
        let sent = Sent {
            id: id.clone(),
            from,
            at,
            until: at + if secret { SENT_SECRET_SECS } else { SENT_SECS },
            secret,
            text,
        };
        // The record first, as for an item: nothing is kept that cannot be written down.
        self.note(who, RECORD_NAME, "sent text to your devices", true)?;
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(&sent).expect("serialises"));
        write_private(
            &self.sent_path(&id),
            &seal_file(&format!("{SENT_DIR}/{id}"), &plain, &key),
        )?;
        Ok(sent)
    }

    /// What is waiting, for the owner. Nothing while the Lockbox is shut.
    pub fn sent(&self) -> Result<Vec<Sent>> {
        if self.is_frozen() || self.sent_files().is_empty() {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let key = self.key()?;
        Ok(self.waiting_sent(&key))
    }

    /// Removes one. False when it had gone already. Needs no key.
    pub fn remove_sent(&self, id: &str) -> Result<bool> {
        if !id_ok(id) {
            return Ok(false);
        }
        match std::fs::remove_file(self.sent_path(id)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Removes all of it and returns the ids that went. Needs no key, so Stop everything always can.
    pub fn clear_sent(&self) -> Result<Vec<String>> {
        let mut gone = Vec::new();
        for (id, _) in self.sent_files() {
            if self.remove_sent(&id)? {
                gone.push(id);
            }
        }
        Ok(gone)
    }
}

#[cfg(test)]
#[path = "sent_tests.rs"]
mod tests;
