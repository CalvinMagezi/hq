//! Vault mailboxes: files in `.vault/_mailboxes/{id}/`, read by the daemon and the relays.
//!
//! Agents no longer message each other here (they use task-thread messages, `session_message_send`),
//! and tasks no longer mail tagged agents. What is left is machinery: `agent-worker` (events the
//! daemon reasons about) and `relay` (drained, since chat relays carry chat only).
//!
//! Each mailbox gets a directory at `.vault/_mailboxes/{harness-id}/`.
//! Messages are atomic JSON files (tmp + rename) consumed in FIFO order.
//!
//! Lives in `hq-core` because `hq-daemon`, `hq-relay`, `hq-web`, `hq-tools`,
//! `hq-agent` and `hq-cli` all read or write mailboxes, and `hq-daemon`
//! depends on `hq-web`, so the shared file I/O cannot live in either of them.

use crate::types::{MailboxMessage, MailboxMessageType};
use anyhow::Result;
use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// Base directory within the vault for mailboxes.
pub const MAILBOX_DIR: &str = "_mailboxes";

/// Validate that a harness ID is safe to use as a path component.
fn validate_harness_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id.contains('\0')
    {
        anyhow::bail!("invalid harness_id: must not contain path separators or '..'");
    }
    Ok(())
}

/// Ensure mailbox directory exists for a harness.
fn ensure_mailbox(vault_path: &Path, harness_id: &str) -> Result<PathBuf> {
    validate_harness_id(harness_id)?;
    let dir = vault_path.join(MAILBOX_DIR).join(harness_id);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Send a message to a harness's mailbox.
///
/// Uses atomic write (tmp file + rename) to prevent partial reads.
pub fn send_message(vault_path: &Path, message: &MailboxMessage) -> Result<()> {
    let mailbox_dir = ensure_mailbox(vault_path, &message.to)?;

    let filename = format!(
        "msg-{}-{}.json",
        message.timestamp.timestamp_millis(),
        message.id.get(..8).unwrap_or(&message.id)
    );
    let target_path = mailbox_dir.join(&filename);

    // Atomic write: temp file, flushed, renamed, directory flushed
    let json = serde_json::to_string_pretty(message)?;
    crate::fs_atomic::write_atomic(&target_path, json.as_bytes())?;

    info!(
        from = %message.from,
        to = %message.to,
        msg_type = ?message.msg_type,
        "mailbox: message delivered"
    );
    ARRIVALS.notify_waiters();
    Ok(())
}

static ARRIVALS: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Rung whenever a message is delivered by this process, so a loop that drains a mailbox can
/// sleep instead of looking on a timer. A message another process delivers is not announced:
/// keep a slow look as well. Await [`tokio::sync::Notify::notified`] on it, created before the
/// drain so a message that lands during the drain is not missed.
pub fn arrivals() -> &'static tokio::sync::Notify {
    &ARRIVALS
}

/// The message files waiting for a harness, oldest first (their names start with the time).
fn message_files(vault_path: &Path, harness_id: &str) -> Result<Vec<PathBuf>> {
    validate_harness_id(harness_id)?;
    message_files_in(&vault_path.join(MAILBOX_DIR).join(harness_id))
}

fn message_files_in(mailbox_dir: &Path) -> Result<Vec<PathBuf>> {
    if !mailbox_dir.exists() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(mailbox_dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("msg-") && name.ends_with(".json")
        })
        .collect();
    files.sort();
    Ok(files)
}

/// Read and consume all messages in a harness's mailbox (FIFO order).
///
/// Messages are deleted after reading. Returns empty vec if no messages.
pub fn receive_messages(vault_path: &Path, harness_id: &str) -> Result<Vec<MailboxMessage>> {
    let mut messages = Vec::new();
    if message_files(vault_path, harness_id)?.is_empty() {
        return Ok(messages);
    }
    let _turn = readers_turn(&vault_path.join(MAILBOX_DIR).join(harness_id));
    for path in message_files(vault_path, harness_id)? {
        match std::fs::read_to_string(&path) {
            Ok(content) => match serde_json::from_str::<MailboxMessage>(&content) {
                // Readers take turns (`readers_turn`), so what is here is nobody else's. One that
                // cannot be deleted would come back on every look, so it is not handed out.
                Ok(msg) => match std::fs::remove_file(&path) {
                    Ok(()) => messages.push(msg),
                    Err(e) => {
                        warn!(path = %path.display(), error = %e, "failed to consume mailbox message");
                    }
                },
                Err(e) => {
                    warn!(path = %path.display(), error = %e, "malformed mailbox message");
                }
            },
            Err(e) => {
                warn!(path = %path.display(), error = %e, "failed to read mailbox message");
            }
        }
    }

    Ok(messages)
}

/// Holds off every other reader of this mailbox until dropped. Deleting or renaming the file is
/// not enough to claim a message: on macOS two calls on one file at the same moment can both
/// report success, and the message is then handled twice.
fn readers_turn(mailbox_dir: &Path) -> Option<std::fs::File> {
    crate::fs_lock::lock_exclusive(
        &mailbox_dir.join(".readers.lock"),
        crate::fs_lock::LOCK_WAIT,
    )
}

/// Subdirectory holding the messages a worker has taken and not finished ([`take_each`]).
pub const TAKEN_DIR: &str = "taken";

/// A message a worker holds while it works on it. Its file waits in [`TAKEN_DIR`] until
/// [`Taken::done`], so a process that stops half way through has not lost it.
#[derive(Debug)]
#[must_use = "a taken message stays set aside until it is finished or put back"]
pub struct Taken {
    pub message: MailboxMessage,
    held: PathBuf,
    home: PathBuf,
}

impl Taken {
    /// The work is finished: the message is gone for good.
    pub fn done(self) {
        if let Err(e) = std::fs::remove_file(&self.held) {
            warn!(path = %self.held.display(), error = %e, "mailbox: a finished message could not be removed");
        }
    }

    /// The work failed: the message waits for the next look, without ringing [`arrivals`].
    pub fn put_back(self) {
        if let Err(e) = std::fs::rename(&self.held, &self.home) {
            warn!(path = %self.held.display(), error = %e, "mailbox: a message could not be put back, it returns at the next start");
        }
    }
}

/// Takes a harness's messages one at a time, oldest first, for work that is slow enough to be
/// interrupted. A message is moved aside only when its turn comes.
pub fn take_each(
    vault_path: &Path,
    harness_id: &str,
) -> Result<impl Iterator<Item = Taken> + use<>> {
    let files = message_files(vault_path, harness_id)?;
    let taken_dir = vault_path
        .join(MAILBOX_DIR)
        .join(harness_id)
        .join(TAKEN_DIR);
    if !files.is_empty() {
        std::fs::create_dir_all(&taken_dir)?;
    }
    let mailbox_dir = vault_path.join(MAILBOX_DIR).join(harness_id);
    Ok(files.into_iter().filter_map(move |home| {
        let _turn = readers_turn(&mailbox_dir);
        let message = match std::fs::read_to_string(&home)
            .map_err(anyhow::Error::from)
            .and_then(|text| Ok(serde_json::from_str::<MailboxMessage>(&text)?))
        {
            Ok(message) => message,
            Err(e) => {
                warn!(path = %home.display(), error = %e, "mailbox: a message could not be read");
                return None;
            }
        };
        let held = taken_dir.join(home.file_name()?);
        // Still ours: no other reader moves it while this one has its turn.
        if let Err(e) = std::fs::rename(&home, &held) {
            warn!(path = %home.display(), error = %e, "mailbox: a message could not be taken");
            return None;
        }
        Some(Taken {
            message,
            held,
            home,
        })
    }))
}

/// Puts back what a worker had taken when its process stopped. Call it once, before the worker
/// starts: a message taken by a worker that is still running would be worked on twice.
pub fn put_back_unfinished(vault_path: &Path, harness_id: &str) -> Result<usize> {
    validate_harness_id(harness_id)?;
    let mailbox_dir = vault_path.join(MAILBOX_DIR).join(harness_id);
    let mut back = 0;
    for held in message_files_in(&mailbox_dir.join(TAKEN_DIR))? {
        let Some(name) = held.file_name() else {
            continue;
        };
        std::fs::rename(&held, mailbox_dir.join(name))?;
        back += 1;
    }
    Ok(back)
}

/// Peek at messages without consuming them.
pub fn peek_messages(vault_path: &Path, harness_id: &str) -> Result<Vec<MailboxMessage>> {
    let mut messages = Vec::new();
    for path in message_files(vault_path, harness_id)? {
        if let Ok(content) = std::fs::read_to_string(&path)
            && let Ok(msg) = serde_json::from_str::<MailboxMessage>(&content)
        {
            messages.push(msg);
        }
    }

    Ok(messages)
}

/// `MailboxMessage.meta` key a `Nudge` producer sets to force `Urgent` past
/// `hq_daemon::notif_gate`'s noise-learning gate — reserved for messages
/// that need same-tick delivery (an approval ask, an actionable failure),
/// not machine-generated status content that happens to use the `Nudge`
/// type purely for its faster poller cadence. Defined here (rather than in
/// `hq-daemon`) so producer crates that can't depend on `hq-daemon` — like
/// `hq-agent`, which `hq-daemon` itself depends on — can still tag their
/// messages. See FEATURE-REQUESTS.md FR-001b.
pub const META_INTERRUPT: &str = "interrupt";

/// Create a new mailbox message with generated ID and timestamp.
pub fn new_message(
    from: &str,
    to: &str,
    msg_type: MailboxMessageType,
    subject: Option<&str>,
    content: &str,
    job_id: Option<&str>,
) -> MailboxMessage {
    MailboxMessage {
        id: uuid::Uuid::new_v4().to_string(),
        timestamp: Utc::now(),
        from: from.to_string(),
        to: to.to_string(),
        msg_type,
        subject: subject.map(|s| s.to_string()),
        content: content.to_string(),
        job_id: job_id.map(|s| s.to_string()),
        meta: HashMap::new(),
    }
}

/// Subdirectory holding messages retired by [`archive_older_than`].
///
/// Readers glob `msg-*.json` at the mailbox root, so a subdirectory is
/// invisible to them without any reader changes.
pub const ARCHIVE_DIR: &str = "archive";

/// The mailbox the chat relays empty. Nothing writes to it any more; every message found there is
/// dropped, since chat relays carry chat only.
pub const RELAY_MAILBOX: &str = "relay";

/// Mailboxes with live pollers. Moving their mail would drop work in flight.
pub const RESERVED_MAILBOXES: &[&str] = &[RELAY_MAILBOX, "agent-worker"];

/// Move messages older than `older_than_days` into each mailbox's archive.
///
/// Returns the per-mailbox counts that were moved (or, when `dry_run`, would
/// be). Reserved mailboxes are skipped entirely.
pub fn archive_older_than(
    vault_path: &Path,
    older_than_days: i64,
    dry_run: bool,
) -> Result<Vec<(String, usize)>> {
    let mailbox_base = vault_path.join(MAILBOX_DIR);
    if !mailbox_base.exists() {
        return Ok(Vec::new());
    }

    let cutoff = Utc::now() - chrono::Duration::days(older_than_days);
    let mut moved = Vec::new();

    for entry in std::fs::read_dir(&mailbox_base)?.filter_map(|e| e.ok()) {
        if !entry.path().is_dir() {
            continue;
        }
        let harness = entry.file_name().to_string_lossy().to_string();
        if RESERVED_MAILBOXES.contains(&harness.as_str()) {
            continue;
        }

        let count = archive_one_mailbox(&entry.path(), cutoff, dry_run)?;
        if count > 0 {
            moved.push((harness, count));
        }
    }

    moved.sort();
    Ok(moved)
}

/// Archive a single mailbox directory. Messages that cannot be parsed are left
/// alone: an unreadable file is a bug to look at, not something to hide.
fn archive_one_mailbox(
    mailbox_dir: &Path,
    cutoff: chrono::DateTime<Utc>,
    dry_run: bool,
) -> Result<usize> {
    let stale: Vec<PathBuf> = message_files_in(mailbox_dir)?
        .into_iter()
        .filter(|p| match std::fs::read_to_string(p) {
            Ok(content) => serde_json::from_str::<MailboxMessage>(&content)
                .map(|m| m.timestamp < cutoff)
                .unwrap_or(false),
            Err(_) => false,
        })
        .collect();

    if stale.is_empty() || dry_run {
        return Ok(stale.len());
    }

    let archive = mailbox_dir.join(ARCHIVE_DIR);
    std::fs::create_dir_all(&archive)?;

    let mut count = 0;
    for path in stale {
        let Some(name) = path.file_name() else {
            continue;
        };
        match std::fs::rename(&path, archive.join(name)) {
            Ok(()) => count += 1,
            Err(e) => warn!(path = %path.display(), error = %e, "failed to archive message"),
        }
    }

    Ok(count)
}

/// Count pending messages for a harness.
pub fn message_count(vault_path: &Path, harness_id: &str) -> Result<usize> {
    Ok(message_files(vault_path, harness_id)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn two_readers_at_once_never_both_get_a_message() {
        let tmp = TempDir::new().unwrap();
        for i in 0..50 {
            let text = i.to_string();
            let msg = new_message("a", "b", MailboxMessageType::Direct, None, &text, None);
            send_message(tmp.path(), &msg).unwrap();
        }
        let read = || receive_messages(tmp.path(), "b").unwrap().len();
        let (one, two) = std::thread::scope(|s| {
            let other = s.spawn(read);
            (read(), other.join().unwrap())
        });
        assert_eq!(one + two, 50, "{one} and {two}");
    }

    #[test]
    fn a_message_being_worked_on_survives_a_stop() {
        let tmp = TempDir::new().unwrap();
        for text in ["one", "two", "three"] {
            let mut msg = new_message("a", "b", MailboxMessageType::Direct, None, text, None);
            msg.timestamp += chrono::Duration::milliseconds(text.len() as i64 * 100);
            send_message(tmp.path(), &msg).unwrap();
        }
        let waiting = || message_count(tmp.path(), "b").unwrap();
        {
            let mut each = take_each(tmp.path(), "b").unwrap();
            each.next().unwrap().done();
            // The process stops here, with the second in hand and the third not looked at.
            let _in_hand = each.next().unwrap();
            assert_eq!(waiting(), 1);
        }
        assert_eq!(put_back_unfinished(tmp.path(), "b").unwrap(), 1);
        assert_eq!(waiting(), 2);
        assert_eq!(put_back_unfinished(tmp.path(), "b").unwrap(), 0);

        for taken in take_each(tmp.path(), "b").unwrap() {
            taken.put_back();
        }
        assert_eq!(waiting(), 2, "a failed message waits for the next look");
        take_each(tmp.path(), "b").unwrap().for_each(Taken::done);
        assert_eq!(waiting(), 0);
        assert_eq!(put_back_unfinished(tmp.path(), "b").unwrap(), 0);
        assert_eq!(put_back_unfinished(tmp.path(), "nobody").unwrap(), 0);
    }

    #[test]
    fn test_send_and_receive() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path();

        let msg = new_message(
            "hq-worker-a",
            "hq-worker-b",
            MailboxMessageType::TaskResult,
            Some("job done"),
            "Completed analysis of module X.",
            Some("job-123"),
        );

        send_message(vault, &msg).unwrap();

        // Peek should show the message
        let peeked = peek_messages(vault, "hq-worker-b").unwrap();
        assert_eq!(peeked.len(), 1);
        assert_eq!(peeked[0].from, "hq-worker-a");

        // Receive should consume it
        let received = receive_messages(vault, "hq-worker-b").unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].content, "Completed analysis of module X.");

        // Should be empty now
        let empty = receive_messages(vault, "hq-worker-b").unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn test_fifo_ordering() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path();

        for i in 0..3 {
            let msg = new_message(
                "agent-a",
                "agent-b",
                MailboxMessageType::Direct,
                None,
                &format!("message {}", i),
                None,
            );
            send_message(vault, &msg).unwrap();
            // Small delay for distinct timestamps
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let received = receive_messages(vault, "agent-b").unwrap();
        assert_eq!(received.len(), 3);
        assert!(received[0].content.contains("message 0"));
        assert!(received[1].content.contains("message 1"));
        assert!(received[2].content.contains("message 2"));
    }

    /// Write a message backdated past the archival cutoff.
    fn send_aged(vault: &Path, to: &str, days_old: i64) {
        let mut msg = new_message("daemon", to, MailboxMessageType::Direct, None, "old", None);
        msg.timestamp = Utc::now() - chrono::Duration::days(days_old);
        send_message(vault, &msg).unwrap();
    }

    #[test]
    fn archive_moves_only_stale_messages_and_leaves_readers_intact() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path();

        send_aged(vault, "pi", 30);
        send_aged(vault, "pi", 30);
        send_message(
            vault,
            &new_message("hq", "pi", MailboxMessageType::Direct, None, "fresh", None),
        )
        .unwrap();

        let moved = archive_older_than(vault, 7, false).unwrap();
        assert_eq!(moved, vec![("pi".to_string(), 2)]);

        // The recent message is still the only thing a reader sees.
        assert_eq!(message_count(vault, "pi").unwrap(), 1);
        let remaining = peek_messages(vault, "pi").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].content, "fresh");

        let archived = std::fs::read_dir(vault.join(MAILBOX_DIR).join("pi").join(ARCHIVE_DIR))
            .unwrap()
            .count();
        assert_eq!(archived, 2);
    }

    #[test]
    fn archive_skips_mailboxes_with_live_consumers() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path();

        send_aged(vault, "relay", 30);
        send_aged(vault, "agent-worker", 30);

        let moved = archive_older_than(vault, 7, false).unwrap();
        assert!(moved.is_empty(), "reserved mailboxes must not be touched");
        assert_eq!(message_count(vault, "relay").unwrap(), 1);
        assert_eq!(message_count(vault, "agent-worker").unwrap(), 1);
    }

    #[test]
    fn dry_run_reports_without_moving() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path();
        send_aged(vault, "hermes", 30);

        let moved = archive_older_than(vault, 7, true).unwrap();
        assert_eq!(moved, vec![("hermes".to_string(), 1)]);
        assert_eq!(
            message_count(vault, "hermes").unwrap(),
            1,
            "dry run must leave the mailbox untouched"
        );
    }
}
