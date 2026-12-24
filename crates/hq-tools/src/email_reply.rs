//! Replies HQ drafted to email that needs one, waiting for the owner's yes.
//!
//! The mail worker drafts a reply, keeps it here and raises one request in Needs you
//! (`hq-daemon`, `email_triage.rs`). Approve there sends it, Decline drops it. Nothing else sends
//! one: a chat relay (Telegram, Discord) carries chat, never an answer to a request.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

mod send;

/// `value_items.source_task` of the request; its dedup key is the mail's message id.
pub const SOURCE: &str = "email-triage";

const PENDING_FILE: &str = "_system/pending-emails.json";
/// A reply to a mail older than this is not sent on a late yes.
const TTL_HOURS: i64 = 24;

/// Held over every read and write of the file, so two answers at once cannot both send.
static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEmail {
    pub message_id: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub subject: String,
    pub draft: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub company_id: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    items: Vec<PendingEmail>,
}

impl Store {
    /// What is still fresh enough to send. A file that cannot be read is an error, not an empty
    /// list: the next save would drop every draft in it. One that is not a list any more is set
    /// aside, since no later look would mend it.
    fn load(vault: &Path) -> Result<Self> {
        let path = vault.join(PENDING_FILE);
        let now = Utc::now();
        let mut store: Store = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(list) => list,
                Err(e) => {
                    let aside = path.with_extension(format!("broken-{}.json", now.timestamp()));
                    std::fs::rename(&path, &aside)
                        .with_context(|| format!("could not set a broken {PENDING_FILE} aside"))?;
                    tracing::warn!(error = %e, kept = %aside.display(), "email: the list of waiting replies was broken, so it was set aside");
                    Store::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
            Err(e) => return Err(e).with_context(|| format!("could not read {PENDING_FILE}")),
        };
        store
            .items
            .retain(|p| now.signed_duration_since(p.created_at).num_hours() < TTL_HOURS);
        Ok(store)
    }

    fn save(&self, vault: &Path) -> Result<()> {
        let path = vault.join(PENDING_FILE);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        hq_core::fs_atomic::write_atomic(&path, serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }
}

/// Keeps a drafted reply until the owner answers. A newer draft for the same mail replaces it.
pub fn keep(vault: &Path, reply: PendingEmail) -> Result<()> {
    let _held = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::load(vault)?;
    store.items.retain(|p| p.message_id != reply.message_id);
    store.items.push(reply);
    store.save(vault)
}

/// Removes and returns the reply to `message_id`: only one caller ever gets it.
pub fn take(vault: &Path, message_id: &str) -> Result<Option<PendingEmail>> {
    let _held = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = Store::load(vault)?;
    let Some(at) = store.items.iter().position(|p| p.message_id == message_id) else {
        return Ok(None);
    };
    let reply = store.items.remove(at);
    store.save(vault)?;
    Ok(Some(reply))
}

/// Sends the reply the owner approved, exactly as the request showed it. One that did not go out
/// is kept, so the owner can try again.
pub async fn send_approved(vault: &Path, message_id: &str) -> Result<()> {
    let Some(reply) = take(vault, message_id)? else {
        bail!("this reply is more than a day old or was already answered, so nothing was sent");
    };
    let config = hq_core::config::HqConfig::load_cached()?;
    let company = match reply.company_id.as_str() {
        "" if config.default_company.is_empty() => "default",
        "" => &config.default_company,
        named => named,
    };
    let subject = format!("Re: {}", reply.subject);
    let sent = send::send_via_company(company, &reply.from, &subject, &reply.draft).await;
    if let Err(e) = sent {
        keep(vault, reply)?;
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(message_id: &str, hours_old: i64) -> PendingEmail {
        PendingEmail {
            message_id: message_id.into(),
            from: "amina@example.com".into(),
            subject: "Invoice 42".into(),
            draft: "It goes out on Friday.".into(),
            created_at: Utc::now() - chrono::Duration::hours(hours_old),
            company_id: "no-such-company".into(),
        }
    }

    #[test]
    fn two_answers_at_once_never_both_get_the_reply() {
        let vault = tempfile::tempdir().unwrap();
        keep(vault.path(), reply("m-1", 0)).unwrap();
        let hits = std::thread::scope(|s| {
            let tries: Vec<_> = (0..8)
                .map(|_| s.spawn(|| take(vault.path(), "m-1").unwrap().is_some()))
                .collect();
            tries
                .into_iter()
                .filter_map(|t| t.join().ok())
                .filter(|got| *got)
                .count()
        });
        assert_eq!(hits, 1);
    }

    #[test]
    fn an_old_reply_is_not_sent_on_a_late_yes() {
        let vault = tempfile::tempdir().unwrap();
        keep(vault.path(), reply("m-1", TTL_HOURS + 1)).unwrap();
        assert!(take(vault.path(), "m-1").unwrap().is_none());
    }

    #[test]
    fn a_broken_list_is_set_aside_and_one_that_cannot_be_read_is_left_alone() {
        let vault = tempfile::tempdir().unwrap();
        let file = vault.path().join(PENDING_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{half a list").unwrap();
        keep(vault.path(), reply("m-1", 0)).unwrap();
        let beside = std::fs::read_dir(file.parent().unwrap()).unwrap();
        assert_eq!(beside.count(), 2, "the broken one is still there");
        assert!(take(vault.path(), "m-1").unwrap().is_some());

        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(keep(vault.path(), reply("m-2", 0)).is_err());
        assert!(file.is_dir());
    }

    #[tokio::test]
    async fn a_reply_that_did_not_go_out_is_kept() {
        let vault = tempfile::tempdir().unwrap();
        keep(vault.path(), reply("m-1", 0)).unwrap();
        assert!(send_approved(vault.path(), "m-1").await.is_err());
        assert!(take(vault.path(), "m-1").unwrap().is_some());
        assert!(send_approved(vault.path(), "gone").await.is_err());
    }
}
