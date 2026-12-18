use super::*;
use crate::agent_host::scripted::ScriptedHost;
use hq_db::pr_watches::{NewWatch, WatchedPr};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

const NOW: i64 = 2_000_000;

/// A host script that logs every call it gets and answers `hold_awake` as the files beside it say:
/// `refuse` makes it say no, `old` makes it not know the method.
struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/log\"\n\
            if [ -e \"$d/old\" ]; then echo '{\"error\":{\"code\":\"unknown_method\",\"message\":\"no method\"}}'; exit 1; fi\n\
            if [ -e \"$d/refuse\" ]; then echo '{\"result\":{\"honoured\":false,\"why\":\"hold_for_jobs is off\"}}'; exit 0; fi\n\
            echo '{\"result\":{\"honoured\":true}}'\n";
        let path = dir.path().join("host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn host(&self, name: &str) -> Host {
        Arc::new(ScriptedHost::new(self.dir.path().join("host")).named(name))
    }

    fn flag(&self, name: &str) {
        std::fs::write(self.dir.path().join(name), "").unwrap();
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

fn card(db: &Database, scope: &str, host: &str, now: i64, limit_secs: i64) -> job_cards::CardRow {
    job_cards::create(
        db,
        scope,
        ("/work/repo", host, "owner/repo", "hq/night"),
        (limit_secs, 3),
        now,
    )
    .unwrap()
}

fn pipeline_watch(db: &Database, id: &str, host: Option<&str>, branch: Option<&str>, expires: i64) {
    pr_watches::create(
        db,
        &NewWatch {
            id,
            prs: &[WatchedPr {
                repo: "owner/repo".into(),
                number: 7,
                state: "unknown".into(),
            }],
            host,
            created_at: NOW,
            expires_at: expires,
            first_check_at: NOW,
            owner_thread: None,
            branch,
            task_id: None,
            last_signature: None,
        },
        50,
    )
    .unwrap();
}

/// Resolves a host name, `None` standing for the default, from a fixed list.
fn resolver(hosts: Vec<Host>, default: &str) -> impl Fn(Option<&str>) -> Result<Host> {
    move |name| {
        let want = name.unwrap_or(default);
        hosts
            .iter()
            .find(|h| h.name() == want)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no host {want}"))
    }
}

#[test]
fn a_live_card_is_a_need_until_its_end_and_an_ended_one_is_not() {
    let db = Database::open_memory().unwrap();
    let c = card(&db, "chat", "mac", NOW, 8 * 3600);
    let live = needs(&db, NOW + 60).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].host.as_deref(), Some("mac"));
    assert_eq!(live[0].until, c.ends_at);
    assert_eq!(live[0].until, NOW + 8 * 3600, "bound by the card's own end");
    assert!(
        needs(&db, c.ends_at).unwrap().is_empty(),
        "at its end time the card no longer holds anything"
    );
    job_cards::end_card(&db, &c.id, "owner ended it", NOW + 120).unwrap();
    assert!(needs(&db, NOW + 121).unwrap().is_empty());
}

#[test]
fn only_a_pipeline_watch_counts_not_one_the_owner_asked_for_in_chat() {
    let db = Database::open_memory().unwrap();
    pipeline_watch(&db, "w-chat", Some("mac"), None, NOW + 3600);
    assert!(
        needs(&db, NOW).unwrap().is_empty(),
        "a chat watch holds nothing"
    );
    pipeline_watch(&db, "w-pipe", Some("mac"), Some("hq/slice-1"), NOW + 1800);
    let live = needs(&db, NOW).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].until, NOW + 1800, "bound by the watch's own expiry");
    assert!(
        needs(&db, NOW + 1800).unwrap().is_empty(),
        "an expired watch holds nothing"
    );
}

#[test]
fn the_latest_end_wins_when_several_reasons_name_one_computer() {
    let one = |until, reason: &str| Need {
        host: None,
        until,
        reason: reason.into(),
    };
    let by_host = merged(vec![
        ("mac".into(), one(100, "early")),
        ("mac".into(), one(300, "late")),
        ("mac".into(), one(200, "middle")),
        ("office".into(), one(50, "other")),
    ]);
    assert_eq!(by_host["mac"].reason, "late");
    assert_eq!(by_host["office"].until, 50);
}

#[test]
fn a_pass_asks_the_computer_with_a_card_and_names_the_card_end() {
    let db = Database::open_memory().unwrap();
    let fake = Fake::new();
    let c = card(&db, "chat", "ah-mac-1", NOW, 8 * 3600);
    let report = pass(
        &db,
        &resolver(vec![fake.host("ah-mac-1")], "ah-mac-1"),
        NOW + 30,
    );
    assert_eq!(report.held, ["ah-mac-1"]);
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with("hold_awake "), "{calls:?}");
    assert!(
        calls[0].contains(&format!("\"until\":{}", c.ends_at)),
        "{calls:?}"
    );
    assert!(calls[0].contains("job card for owner/repo"), "{calls:?}");
    let line = overview_field("ah-mac-1", NOW + 30);
    assert_eq!(line["held"], true);
    assert!(line["note"].as_str().unwrap().contains("held awake"));
}

#[test]
fn a_watch_with_no_named_computer_holds_the_default_one() {
    let db = Database::open_memory().unwrap();
    let fake = Fake::new();
    pipeline_watch(&db, "w-1", None, Some("hq/slice-2"), NOW + 1200);
    let report = pass(
        &db,
        &resolver(vec![fake.host("ah-default-1")], "ah-default-1"),
        NOW,
    );
    assert_eq!(report.held, ["ah-default-1"]);
    assert!(fake.calls()[0].contains(&format!("\"until\":{}", NOW + 1200)));
}

#[test]
fn the_computer_is_let_go_once_nothing_is_live() {
    let db = Database::open_memory().unwrap();
    let fake = Fake::new();
    let hosts = resolver(vec![fake.host("ah-mac-2")], "ah-mac-2");
    let c = card(&db, "chat", "ah-mac-2", NOW, 3600);
    pass(&db, &hosts, NOW + 10);
    assert!(standing("ah-mac-2").is_some());
    job_cards::end_card(&db, &c.id, "done", NOW + 20).unwrap();
    let report = pass(&db, &hosts, NOW + 70);
    assert_eq!(report.released, ["ah-mac-2"]);
    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    assert!(
        calls[1].contains("\"until\":0"),
        "a release names no future time: {calls:?}"
    );
    assert!(standing("ah-mac-2").is_none());
    assert_eq!(overview_field("ah-mac-2", NOW + 70), Value::Null);
    // And a quiet pass asks nobody.
    let quiet = pass(&db, &hosts, NOW + 130);
    assert_eq!(quiet, Report::default());
    assert_eq!(fake.calls().len(), 2);
}

#[test]
fn a_card_that_ran_out_by_its_clock_releases_with_no_one_ending_it() {
    let db = Database::open_memory().unwrap();
    let fake = Fake::new();
    let hosts = resolver(vec![fake.host("ah-mac-3")], "ah-mac-3");
    let c = card(&db, "chat", "ah-mac-3", NOW, 600);
    pass(&db, &hosts, NOW + 60);
    let report = pass(&db, &hosts, c.ends_at + 1);
    assert_eq!(report.released, ["ah-mac-3"]);
}

#[test]
fn a_host_that_says_no_is_shown_and_asked_again_next_pass_not_looped() {
    let db = Database::open_memory().unwrap();
    let fake = Fake::new();
    fake.flag("refuse");
    let hosts = resolver(vec![fake.host("ah-mac-4")], "ah-mac-4");
    card(&db, "chat", "ah-mac-4", NOW, 3600);
    let report = pass(&db, &hosts, NOW + 10);
    assert!(report.held.is_empty());
    match standing("ah-mac-4").unwrap() {
        Standing::Refused(why) => assert!(why.contains("hold_for_jobs"), "{why}"),
        other => panic!("{other:?}"),
    }
    let shown = overview_field("ah-mac-4", NOW + 10);
    assert_eq!(shown["held"], false);
    assert!(
        shown["note"]
            .as_str()
            .unwrap()
            .starts_with("not held awake")
    );
    assert_eq!(fake.calls().len(), 1, "one ask per pass");
}

#[test]
fn a_host_older_than_hq_is_told_apart_from_one_that_is_asleep() {
    let db = Database::open_memory().unwrap();
    let old = Fake::new();
    old.flag("old");
    card(&db, "chat-a", "ah-old", NOW, 3600);
    pass(&db, &resolver(vec![old.host("ah-old")], "ah-old"), NOW + 10);
    assert_eq!(standing("ah-old"), Some(Standing::TooOld));
    assert!(
        standing("ah-old").unwrap().line(NOW).contains("update it"),
        "the owner is told what to do"
    );

    let asleep = Fake::new();
    let host: Host =
        Arc::new(ScriptedHost::new(asleep.dir.path().join("no-such-script")).named("ah-asleep"));
    card(&db, "chat-b", "ah-asleep", NOW, 3600);
    pass(&db, &resolver(vec![host], "ah-asleep"), NOW + 10);
    assert!(matches!(standing("ah-asleep"), Some(Standing::Silent(_))));
}

#[test]
fn a_computer_that_is_not_configured_is_skipped_without_harm() {
    let db = Database::open_memory().unwrap();
    card(&db, "chat", "ah-gone", NOW, 3600);
    let report = pass(&db, &resolver(vec![], "ah-gone"), NOW + 10);
    assert_eq!(report, Report::default());
}

#[test]
fn the_standing_line_counts_minutes_up_to_the_end() {
    let held = Standing::Held {
        until: NOW + 90 * 60,
        reason: "job card for owner/repo".into(),
    };
    assert_eq!(
        held.line(NOW),
        "held awake for the job card for owner/repo, at most 90 more minutes"
    );
    assert!(held.line(NOW + 10 * 3600).contains("at most 0 more"));
}
