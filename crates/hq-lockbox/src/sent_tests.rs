use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use super::*;
use crate::keys::FileKey;

/// Text made up for these tests.
const TEXT: &str = "planted-sent-text-9876543210";

fn at(root: &Path) -> Lockbox {
    Lockbox::new(
        root.join("lockbox"),
        Arc::new(FileKey(root.join("elsewhere/key"))),
    )
}

fn agent(name: &str) -> Who {
    Who::Agent(name.into())
}

fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(files(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[test]
fn text_comes_back_to_another_process_and_is_nowhere_on_disk_in_the_clear() {
    let tmp = tempfile::tempdir().unwrap();
    let put = at(tmp.path())
        .send_text(&agent("claude"), TEXT, false)
        .unwrap();
    let back = at(tmp.path()).sent().unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].text, TEXT);
    assert_eq!(back[0].from, "claude");
    assert_eq!(back[0].id, put.id);
    for file in files(tmp.path()) {
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            !bytes.windows(TEXT.len()).any(|w| w == TEXT.as_bytes()),
            "{file:?} holds the text"
        );
    }
    let uses = at(tmp.path()).uses(10);
    assert_eq!(uses[0].what, "sent text to your devices");
    assert_eq!(uses[0].who, "claude");
}

static NOW: AtomicI64 = AtomicI64::new(1_000_000);
fn now() -> i64 {
    NOW.load(Ordering::SeqCst)
}

#[test]
fn secret_text_ends_sooner_and_its_file_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path()).with_clock(now);
    lockbox
        .send_text(&agent("claude"), "keep a day", false)
        .unwrap();
    lockbox
        .send_text(&agent("claude"), "keep minutes", true)
        .unwrap();
    NOW.fetch_add(SENT_SECRET_SECS + 1, Ordering::SeqCst);
    let left = lockbox.sent().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].text, "keep a day");
    assert_eq!(files(&tmp.path().join("lockbox/sent")).len(), 1);
    NOW.fetch_add(SENT_SECS, Ordering::SeqCst);
    assert!(lockbox.sent().unwrap().is_empty());
    assert!(files(&tmp.path().join("lockbox/sent")).is_empty());
}

#[test]
fn a_line_end_is_dropped_and_what_could_act_or_mislead_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path());
    let who = agent("claude");
    let sent = lockbox.send_text(&who, "git status\r\n\n", false).unwrap();
    assert_eq!(sent.text, "git status");
    for bad in ["", "  \n", "a\u{1b}[31mred", "a\rb", "echo \u{202E}txt.exe"] {
        assert!(lockbox.send_text(&who, bad, false).is_err(), "{bad:?}");
    }
    let long = "x".repeat(SENT_MAX_BYTES + 1);
    assert!(lockbox.send_text(&who, &long, false).is_err());
    assert!(lockbox.send_text(&who, "two\n\tlines", false).is_ok());
}

#[test]
fn one_sender_cannot_fill_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path());
    for n in 0..SENT_PER_SENDER {
        lockbox
            .send_text(&agent("loop"), &format!("line {n}"), false)
            .unwrap();
    }
    assert!(
        lockbox
            .send_text(&agent("loop"), "one more", false)
            .is_err()
    );
    assert!(lockbox.send_text(&Who::Owner, "mine", false).is_ok());
}

#[test]
fn shutting_the_lockbox_removes_it_and_refuses_more() {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path());
    lockbox.send_text(&agent("claude"), TEXT, false).unwrap();
    lockbox.freeze().unwrap();
    assert!(files(&tmp.path().join("lockbox/sent")).is_empty());
    assert!(lockbox.sent().unwrap().is_empty());
    assert!(matches!(
        lockbox.send_text(&agent("claude"), TEXT, false),
        Err(LockboxError::Frozen)
    ));
    lockbox.unfreeze().unwrap();
    assert!(lockbox.send_text(&agent("claude"), TEXT, false).is_ok());
}

#[test]
fn removing_one_needs_no_key_and_only_takes_an_id() {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path());
    let sent = lockbox.send_text(&agent("claude"), TEXT, false).unwrap();
    assert!(!lockbox.remove_sent("../../items/x").unwrap());
    assert!(lockbox.remove_sent(&sent.id).unwrap());
    assert!(!lockbox.remove_sent(&sent.id).unwrap());
}
