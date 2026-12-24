use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use super::*;
use crate::agent_host::scripted::ScriptedHost;

/// A computer that answers `host status` with `reply`, and the folder that holds its script.
fn computer(name: &str, reply: &str) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("host");
    std::fs::write(&path, format!("#!/bin/sh\nprintf '%s' '{reply}'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, Arc::new(ScriptedHost::new(path).named(name)))
}

#[test]
fn a_computer_that_is_off_is_named_with_what_to_do_instead() {
    let off: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("ready-off"));
    for needs in [Needs::Answering, Needs::Unlocked] {
        let why = blocked_on(&off, needs).expect("an unreachable computer blocks the call");
        assert!(why.contains("'ready-off' is not connected"), "{why}");
        assert!(
            why.contains("wait_for_host") && why.contains("host_list"),
            "{why}"
        );
    }
    assert!(!answered_just_now("ready-off"));
}

#[test]
fn a_locked_computer_blocks_only_what_a_lockdown_stops() {
    let (_dir, locked) = computer(
        "ready-locked",
        r#"{"result":{"lockdown":{"reason":"too many starts"}}}"#,
    );
    let why = blocked_on(&locked, Needs::Unlocked).expect("a lockdown blocks the call");
    assert!(why.contains("locked down (too many starts)"), "{why}");
    assert_eq!(blocked_on(&locked, Needs::Answering), None);
    assert!(
        !answered_just_now("ready-locked"),
        "a lockdown is asked about again"
    );
}

#[test]
fn a_computer_that_answers_blocks_nothing_and_is_not_asked_twice_at_once() {
    let (_dir, up) = computer("ready-up", r#"{"result":{"lockdown":null}}"#);
    assert_eq!(blocked_on(&up, Needs::Unlocked), None);
    assert!(answered_just_now("ready-up"));
}

/// An answer that is not about a lockdown (an older build) leaves the call to say what is wrong.
#[test]
fn a_computer_that_does_not_know_the_question_blocks_nothing() {
    let (_dir, old) = computer("ready-old", "not json");
    assert_eq!(blocked_on(&old, Needs::Unlocked), None);
}
