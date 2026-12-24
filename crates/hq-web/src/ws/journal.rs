//! What a running reply has written so far, kept on disk, for the ends HQ gets no warning of:
//! Android ending the app, a crash. (A polite stop is `restart.rs`.)
//!
//! One small file per running reply under `_data/replies/`, rewritten every few seconds while the
//! reply grows and removed once the reply is saved. At start, whatever files are left are replies
//! nobody finished: each goes into its chat, with the line that says why it is short, followed by
//! the messages that were still waiting to be taken in.

use super::record::{ReplySoFar, SharedRecord, cut_text};
use crate::WsState;
use hq_db::{chat, client_ids};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// How often a growing reply is written down. The most a kill can lose of it.
const EVERY: Duration = Duration::from_secs(3);

/// The folder, held by a lock that the system drops with the process however it ends. So the files
/// found by a start that has the lock belong to no living server.
pub(crate) struct ReplyJournal {
    dir: PathBuf,
    _lock: std::fs::File,
}

/// One running reply, as its file holds it.
#[derive(Serialize, Deserialize)]
struct Entry {
    thread_id: String,
    #[serde(flatten)]
    reply: ReplySoFar,
    /// Messages accepted while it ran that it had not read yet.
    #[serde(default)]
    waiting: Vec<Waiting>,
}

/// A message the owner sent while a reply ran, as it will be saved.
#[derive(Serialize, Deserialize)]
pub(super) struct Waiting {
    pub(super) text: String,
    pub(super) meta: Option<Value>,
    pub(super) via: String,
    pub(super) reply_to: Option<String>,
    /// The client id the send claimed, so a resend is known for a repeat.
    pub(super) claimed: Option<String>,
}

impl WsState {
    /// Saves the replies an earlier run was killed in the middle of, and starts keeping this run's.
    /// Call once, before the server answers anyone.
    pub fn open_reply_journal(&mut self) {
        let dir = self.vault_path.join("_data").join("replies");
        let lock = hq_core::fs_private::create_private_dir_all(&dir).and_then(|()| {
            let file = std::fs::File::create(dir.join(".lock"))?;
            file.try_lock()?;
            Ok(file)
        });
        match lock {
            Ok(lock) => {
                recover(&self.db, &dir);
                self.reply_journal = Some(ReplyJournal { dir, _lock: lock });
            }
            Err(e) => tracing::warn!("running replies are not kept on disk: {e}"),
        }
    }
}

/// Keeps `record` on disk until it is saved.
pub(super) fn keep(state: &WsState, thread_id: &str, record: &SharedRecord) {
    let Some(journal) = &state.reply_journal else {
        return;
    };
    let path = journal.dir.join(format!("{}.json", uuid::Uuid::new_v4()));
    let thread_id = thread_id.to_string();
    write(&path, &thread_id, record);
    record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_journal(path.clone());
    let record: Weak<_> = Arc::downgrade(record);
    tokio::spawn(async move {
        let mut seen = None;
        loop {
            tokio::time::sleep(EVERY).await;
            let Some(record) = record.upgrade() else {
                break;
            };
            let now = {
                let r = record.lock().unwrap_or_else(|e| e.into_inner());
                r.size_so_far()
            };
            let Some(now) = now else {
                break;
            };
            let now = (now, super::steer::waiting_count(&record));
            if seen != Some(now) {
                write(&path, &thread_id, &record);
                seen = Some(now);
            }
        }
        // Saved, or gone with nothing worth saving. A write that crossed the save is undone here.
        remove(&path);
    });
}

fn write(path: &Path, thread_id: &str, record: &SharedRecord) {
    let reply = record.lock().unwrap_or_else(|e| e.into_inner()).so_far();
    let Some(reply) = reply else {
        return;
    };
    let entry = Entry {
        thread_id: thread_id.to_string(),
        reply,
        waiting: super::steer::waiting(record),
    };
    // Written beside and moved over, so a kill in the middle leaves the last whole copy.
    let half = path.with_extension("half");
    let done = serde_json::to_vec(&entry)
        .map_err(std::io::Error::from)
        .and_then(|bytes| hq_core::fs_private::write_private(&half, bytes))
        .and_then(|()| std::fs::rename(&half, path));
    if let Err(e) = done {
        tracing::warn!("could not keep a running reply on disk: {e}");
    }
}

/// Removes a reply's file, once the reply itself is in its chat.
pub(super) fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

fn recover(db: &hq_db::Database, dir: &Path) {
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    for path in files.flatten().map(|f| f.path()) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let saved = std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| Ok(serde_json::from_slice::<Entry>(&bytes)?))
            .and_then(|entry| save(db, entry));
        match saved {
            Ok(()) => remove(&path),
            // Left where it is: the words are still in it.
            Err(e) => tracing::warn!("could not save a reply cut by a kill: {e:#}"),
        }
    }
}

fn save(db: &hq_db::Database, entry: Entry) -> anyhow::Result<()> {
    let Entry {
        thread_id,
        reply,
        waiting,
    } = entry;
    let filed = db.with_conn(|c| {
        hq_db::write_tx::atomically(c, "cut_reply", || {
            let filed = match answered(c, &thread_id, reply.question.as_deref())? {
                false if reply.did_work || !reply.by_hq => Some(add_reply(c, &thread_id, &reply)?),
                _ => None,
            };
            for w in &waiting {
                add_waiting(c, &thread_id, w)?;
            }
            Ok::<_, anyhow::Error>(filed)
        })
    })?;
    if let Some(id) = filed {
        crate::topic_send::file_reply(db, &id, reply.topic.as_deref());
    }
    tracing::info!(thread_id, "saved a reply that was cut by a kill");
    Ok(())
}

/// Whether the question already has its reply: killed between saving it and removing its file.
fn answered(c: &Connection, thread_id: &str, question: Option<&str>) -> anyhow::Result<bool> {
    let Some(question) = question else {
        return Ok(false);
    };
    Ok(chat::get_messages_after(c, thread_id, question, 50)?
        .iter()
        .any(|m| m.message.role == "assistant" && !m.is_notice()))
}

fn add_reply(c: &Connection, thread_id: &str, reply: &ReplySoFar) -> anyhow::Result<String> {
    let marks = chat::Marks {
        off_record: reply.off_record,
        ..Default::default()
    };
    let (text, meta, via) = (
        cut_text(&reply.content),
        reply.meta.as_ref(),
        reply.via.as_deref(),
    );
    let saved = chat::add_message_marked(c, thread_id, "assistant", &text, meta, via, &marks)?;
    Ok(saved.message_id)
}

fn add_waiting(c: &Connection, thread_id: &str, w: &Waiting) -> anyhow::Result<()> {
    let marks = chat::Marks {
        reply_to: w.reply_to.clone(),
        ..Default::default()
    };
    let (meta, via) = (w.meta.as_ref(), Some(w.via.as_str()));
    let saved = chat::add_message_marked(c, thread_id, "user", &w.text, meta, via, &marks)?;
    match &w.claimed {
        Some(id) => client_ids::record(c, client_ids::KIND_MESSAGE, id, &saved.message_id),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
