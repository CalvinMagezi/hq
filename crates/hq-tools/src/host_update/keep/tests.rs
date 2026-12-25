use super::super::tests::{Fake, check_reply};
use super::*;
use serde_json::json;

const NOW: i64 = 1_000_000;

fn own() -> Build {
    Build {
        version: "0.9.1-main.1090".into(),
        git_sha: "aaaaaaa1111111".into(),
    }
}

fn row(host: &str, version: &str) -> HostBuild {
    HostBuild {
        host: host.into(),
        version: version.into(),
        git_sha: "bbbbbbb2222222".into(),
        reachable: true,
        checked_at: NOW - 60,
        answered_at: Some(NOW - 60),
        refused_at: None,
    }
}

#[test]
fn an_old_host_on_another_computer_is_due_and_one_that_refused_too() {
    let mut refused = row("keep-refused", "0.9.1-main.1088");
    refused.refused_at = Some(NOW - 30);
    let mut asleep = row("keep-asleep", "0.9.1-main.900");
    asleep.reachable = false;
    let rows = [
        row("keep-far", "0.9.1-main.1000"),
        row("keep-near", "0.9.1-main.1080"),
        row("native", "0.9.1-main.1000"),
        refused,
        asleep,
    ];
    assert_eq!(due(&rows, &own(), NOW), ["keep-far", "keep-refused"]);
}

#[test]
fn a_host_that_said_no_is_left_alone_for_a_while() {
    let rows = [row("keep-waits", "0.9.1-main.1000")];
    wait_until("keep-waits", NOW + TRY_AGAIN_SECS);
    assert!(due(&rows, &own(), NOW).is_empty());
    assert_eq!(due(&rows, &own(), NOW + TRY_AGAIN_SECS).len(), 1);
}

#[test]
fn it_takes_what_the_channel_offers_and_never_forces() {
    let fake = Fake::offering();
    let (from, to, _) = start(&fake).unwrap();
    assert_eq!(
        (from.as_str(), to.as_str()),
        ("0.9.1-main.4", "0.9.1-main.5")
    );
    let sent = fake.applied.lock().unwrap();
    assert_eq!(
        sent[..],
        [json!({ "to": to, "from": from, "force": false })]
    );
}

#[test]
fn a_computer_where_something_works_or_that_cannot_update_is_not_touched() {
    let busy = Fake::new(check_reply(
        json!({ "busy": { "working": 1, "blocked": 0, "commands": 0 } }),
    ));
    assert!(matches!(start(&busy), Err(NotNow::Later(_))));
    let off = Fake::new(check_reply(
        json!({ "can_update": false, "cannot_because": "updates are off" }),
    ));
    assert_eq!(
        start(&off).unwrap_err(),
        NotNow::Cannot("updates are off".into())
    );
    let current = Fake::new(check_reply(json!({
        "latest": { "version": "0.9.1-main.4", "git_sha": "aaaaaaa1111111" },
        "can_update": false,
    })));
    assert!(matches!(start(&current), Err(NotNow::Later(_))));
    for fake in [busy, off, current] {
        assert!(fake.applied.lock().unwrap().is_empty());
    }
}

#[test]
fn the_owner_hears_of_a_host_only_when_hq_cannot_update_it() {
    assert!(sees_to("keep-told") && !sees_to("native"));
    cannot("keep-told", true);
    assert!(!sees_to("keep-told"));
    cannot("keep-told", false);
    assert!(sees_to("keep-told"));
}
