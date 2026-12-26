use super::follow::{self, Link, Started};
use super::*;
use crate::agent_host::scripted::ScriptedHost;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

const FROM_SHA: &str = "aaaaaaa1111111";
const TO_SHA: &str = "bbbbbbb2222222";

fn call() -> Value {
    json!({ "action": "apply", "host": "macbook", "from": "0.9.1-main.4", "to": "0.9.1-main.5" })
}

fn fast() -> Timing {
    Timing {
        poll: Duration::from_millis(1),
        total: Duration::from_millis(400),
    }
}

fn started() -> Started {
    Started {
        from_sha: FROM_SHA.into(),
        to_sha: TO_SHA.into(),
        last_at: Some(100),
    }
}

/// A host that answers from a script: statuses in order (the last one repeats), a fixed check.
pub(super) struct Fake {
    statuses: Mutex<VecDeque<Option<Value>>>,
    check: Value,
    /// An error code the confirmation answers with, or none.
    confirm: Mutex<Option<&'static str>>,
    pub(super) applied: Mutex<Vec<Value>>,
    confirmed: Mutex<Vec<Value>>,
    healthy: bool,
    awaiting: Mutex<VecDeque<usize>>,
    resumes: Mutex<usize>,
}

impl Fake {
    pub(super) fn new(check: Value) -> Self {
        Self {
            statuses: Mutex::new(VecDeque::new()),
            check,
            confirm: Mutex::new(None),
            applied: Mutex::new(Vec::new()),
            confirmed: Mutex::new(Vec::new()),
            healthy: true,
            awaiting: Mutex::new(VecDeque::new()),
            resumes: Mutex::new(0),
        }
    }
    pub(super) fn offering() -> Self {
        Self::new(check_reply(json!({})))
    }
    fn say(self, status: Option<Value>) -> Self {
        self.statuses.lock().unwrap().push_back(status);
        self
    }
}

fn down() -> Option<Value> {
    None
}

fn up(sha: &str, update: Value) -> Option<Value> {
    Some(json!({ "host_version": "0.9.1", "build_sha": sha, "update": update }))
}

pub(super) fn check_reply(over: Value) -> Value {
    let mut v = json!({
        "current": { "version": "0.9.1-main.4", "git_sha": FROM_SHA },
        "latest": { "version": "0.9.1-main.5", "git_sha": TO_SHA },
        "update_available": true, "platform_published": true, "blocked": false,
        "channel": "main", "note": null, "service_managed": true,
        "busy": { "working": 0, "blocked": 0, "commands": 0 },
        "can_update": true, "cannot_because": null,
    });
    for (k, val) in over.as_object().unwrap() {
        v[k] = val.clone();
    }
    v
}

fn last(outcome: &str, at: i64, reason: Option<&str>) -> Value {
    json!({
        "pending": null,
        "last": { "from": { "version": "0.9.1-main.4", "git_sha": FROM_SHA },
                  "to": { "version": "0.9.1-main.5", "git_sha": TO_SHA },
                  "outcome": outcome, "reason": reason, "at": at },
        "state": "idle",
    })
}

impl Link for Fake {
    fn call(&self, op: UpdateOp, params: &Value) -> Result<Value, AgentHostError> {
        match op {
            UpdateOp::Check => Ok(self.check.clone()),
            UpdateOp::Apply => {
                self.applied.lock().unwrap().push(params.clone());
                Ok(json!({ "started": true }))
            }
            UpdateOp::Confirm => {
                self.confirmed.lock().unwrap().push(params.clone());
                match *self.confirm.lock().unwrap() {
                    None => Ok(json!({ "finished": {} })),
                    Some(code) => Err(AgentHostError::Api {
                        code: code.into(),
                        message: "no update is waiting".into(),
                    }),
                }
            }
            UpdateOp::Status => {
                let mut s = self.statuses.lock().unwrap();
                let next = match s.len() {
                    0 => up(FROM_SHA, json!({ "state": "idle", "last": { "at": 100 } })),
                    1 => s.front().unwrap().clone(),
                    _ => s.pop_front().unwrap(),
                };
                next.ok_or_else(|| AgentHostError::Unreachable {
                    host: "macbook".into(),
                    detail: "connection refused".into(),
                })
            }
        }
    }
    fn healthy(&self) -> bool {
        self.healthy
    }
    fn awaiting(&self) -> usize {
        let mut a = self.awaiting.lock().unwrap();
        match a.len() {
            0 => 0,
            1 => *a.front().unwrap(),
            _ => a.pop_front().unwrap(),
        }
    }
    fn resume_held(&self) {
        *self.resumes.lock().unwrap() += 1;
    }
}

#[test]
fn only_apply_changes_a_computer() {
    assert!(changes_computer(&call()));
    for action in ["check", "status", ""] {
        assert!(!changes_computer(&json!({ "action": action })));
    }
    assert_eq!(describe(&json!({ "action": "check" })), None);
}

#[test]
fn an_apply_must_name_the_computer_and_both_versions_and_they_must_differ() {
    assert_eq!(refusal(&call()), None);
    assert_eq!(refusal(&json!({ "action": "check" })), None);
    assert_eq!(refusal(&json!({})), None);
    assert!(refusal(&json!({ "action": "restart" })).is_some());
    for key in ["host", "from", "to"] {
        let mut a = call();
        a.as_object_mut().unwrap().remove(key);
        assert!(refusal(&a).is_some(), "{key}");
        a[key] = json!("two words");
        assert!(refusal(&a).is_some(), "{key} with a space");
        a[key] = json!("x\u{202e}y");
        assert!(refusal(&a).is_some(), "{key} with a direction mark");
        a[key] = json!("a".repeat(81));
        assert!(refusal(&a).is_some(), "{key} too long");
    }
    let mut same = call();
    same["to"] = same["from"].clone();
    assert!(refusal(&same).unwrap().contains("same version"));
    let mut bad = call();
    bad["force"] = json!("yes");
    assert!(refusal(&bad).is_some());
    bad["force"] = json!(true);
    assert_eq!(refusal(&bad), None);
}

#[test]
fn a_helper_a_team_or_a_connector_can_never_ask() {
    for key in [
        "from_session",
        "_hq_caller_session",
        "_hq_connector",
        "_hq_handoff_scope",
        "_hq_tasks_scope",
        "team",
    ] {
        let mut a = call();
        a[key] = json!("x");
        assert!(refusal(&a).unwrap().contains("owner's own chat"), "{key}");
    }
}

#[test]
fn the_marker_must_match_these_exact_arguments() {
    let mut a = call();
    assert!(!authorised(&a));
    a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
    assert!(authorised(&a));
    // Another computer, another version or force: a new approval.
    for (k, v) in [
        ("host", json!("office-pc")),
        ("to", json!("0.9.1-main.9")),
        ("force", json!(true)),
    ] {
        let mut b = a.clone();
        b[k] = v;
        assert!(!authorised(&b), "{k}");
    }
    let mut forged = call();
    forged[MARKER_ARG] = json!("0".repeat(64));
    assert!(!authorised(&forged));
}

#[test]
fn the_card_names_the_computer_the_change_and_what_protects_it() {
    let card = describe(&call()).unwrap();
    for part in [
        "macbook",
        "0.9.1-main.4 to 0.9.1-main.5",
        "signature and SHA-256",
        "backup",
        "puts the old build back by itself",
        "not touched",
        "does not start if a helper",
    ] {
        assert!(card.contains(part), "{part}: {card}");
    }
    let mut force = call();
    force["force"] = json!(true);
    let card = describe(&force).unwrap();
    assert!(card.contains("although helpers are working"), "{card}");
    assert!(!card.contains("does not start if a helper"));
    assert!(!card.contains('\u{2014}'), "no em dash");
}

#[test]
fn the_card_comes_from_the_approval_note_for_this_tool_only() {
    assert_eq!(
        crate::approval_note::for_call(TOOL, &call()),
        describe(&call())
    );
    assert_eq!(
        crate::approval_note::for_call(TOOL, &json!({ "action": "check" })),
        None
    );
}

#[test]
fn it_starts_only_the_exact_change_the_owner_approved() {
    let fake = Fake::offering();
    let s = follow::begin(&fake, "0.9.1-main.4", "0.9.1-main.5", false).unwrap();
    assert_eq!((s.from_sha.as_str(), s.to_sha.as_str()), (FROM_SHA, TO_SHA));
    assert_eq!(s.last_at, Some(100));
    let applied = fake.applied.lock().unwrap().clone();
    assert_eq!(
        applied,
        [json!({ "to": "0.9.1-main.5", "from": "0.9.1-main.4", "force": false })]
    );

    // The host moved on since the card: nothing is sent.
    let fake = Fake::offering();
    let e = follow::begin(&fake, "0.9.1-main.3", "0.9.1-main.5", false).unwrap_err();
    assert!(
        e.to_string()
            .contains("runs 0.9.1-main.4, not 0.9.1-main.3"),
        "{e}"
    );
    assert!(fake.applied.lock().unwrap().is_empty());
    // The channel moved on since the card.
    let e = follow::begin(&fake, "0.9.1-main.4", "0.9.1-main.4", false).unwrap_err();
    assert!(e.to_string().contains("now offers 0.9.1-main.5"), "{e}");
    assert!(fake.applied.lock().unwrap().is_empty());
}

#[test]
fn an_old_host_started_by_hand_gets_the_one_time_step_and_no_talk_of_a_service() {
    let host: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("note"));
    let found = json!({
        "current": {"version": "0.9.2-main.1474"}, "latest": {"version": "0.9.2-main.1700"},
        "channel": "main", "update_available": true, "can_update": false,
        "cannot_because": "this host was started by hand, so nothing would start it again after the update. Run it as a service (hq host install)",
    });
    assert!(needs_a_service(&found));
    let said = too_old_for_by_hand(&host, &found).to_string();
    assert!(
        said.contains("install.sh") && said.contains("no service"),
        "{said}"
    );
    assert!(!said.contains("hq host install"), "{said}");
    let new = json!({ "update_available": true, "cannot_because": "updates are off" });
    assert!(!needs_a_service(&new));
}

#[test]
fn it_says_why_the_host_cannot_update() {
    let fake = Fake::new(check_reply(json!({
        "can_update": false,
        "cannot_because": "this host was started by hand, so nothing would start it again",
    })));
    let e = follow::begin(&fake, "0.9.1-main.4", "0.9.1-main.5", false).unwrap_err();
    assert!(e.to_string().contains("started by hand"), "{e}");
    assert!(fake.applied.lock().unwrap().is_empty());
}

#[test]
fn busy_helpers_stop_it_unless_the_owner_said_to_go_ahead() {
    let busy = json!({ "busy": { "working": 2, "blocked": 1, "commands": 0 } });
    let fake = Fake::new(check_reply(busy.clone()));
    let e = follow::begin(&fake, "0.9.1-main.4", "0.9.1-main.5", false).unwrap_err();
    let said = e.to_string();
    assert!(
        said.contains("2 working, 1 waiting for an answer"),
        "{said}"
    );
    assert!(said.contains("force"), "{said}");
    assert!(fake.applied.lock().unwrap().is_empty());

    let fake = Fake::new(check_reply(busy));
    follow::begin(&fake, "0.9.1-main.4", "0.9.1-main.5", true).unwrap();
    assert_eq!(fake.applied.lock().unwrap()[0]["force"], true);
}

#[test]
fn a_host_that_cannot_answer_the_question_is_said_so() {
    let host: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("macbook"));
    let e = check(&host).unwrap_err().to_string();
    assert!(e.contains("cannot update itself yet"), "{e}");
    assert!(e.contains("macbook"), "{e}");
}

#[tokio::test]
async fn apply_does_nothing_without_the_owners_approval_of_these_arguments() {
    let db = Arc::new(Database::open_memory().unwrap());
    let host: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("macbook"));
    let e = apply(&db, host.clone(), &call()).await.unwrap_err();
    assert!(e.to_string().contains("owner's approval"), "{e}");
    // A marker for other arguments is no approval.
    let mut other = call();
    other[MARKER_ARG] = json!(hq_core::approval_key::args_digest(
        &json!({ "action": "apply" })
    ));
    assert!(apply(&db, host.clone(), &other).await.is_err());
    // With the right marker it gets as far as asking the host, which here cannot.
    let mut ok = call();
    ok[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&ok));
    let e = apply(&db, host, &ok).await.unwrap_err();
    assert!(e.to_string().contains("cannot update itself"), "{e}");
    // Failing early left nothing held: the same computer can be tried again.
    assert!(follow::Guard::take("macbook").is_ok());
}

#[test]
fn a_confirmed_update_resumes_the_helpers_the_restart_stopped() {
    let mut fake = Fake::offering()
        .say(up(
            FROM_SHA,
            json!({ "state": "restarting", "last": { "at": 100 } }),
        ))
        .say(down())
        .say(down())
        .say(up(
            TO_SHA,
            json!({ "state": "idle", "pending": { "boots": 1 }, "last": { "at": 100 } }),
        ));
    fake.awaiting = Mutex::new(VecDeque::from([2, 1, 0]));
    let out = follow::follow(&fake, &started(), &fast());
    assert_eq!(
        out,
        Outcome::Updated {
            held: 2,
            still_held: 0
        }
    );
    assert_eq!(
        fake.confirmed.lock().unwrap().clone(),
        [json!({ "to_sha": TO_SHA })]
    );
    assert_eq!(*fake.resumes.lock().unwrap(), 2);
}

#[test]
fn a_new_build_that_is_not_answering_yet_is_not_confirmed() {
    let mut fake = Fake::offering().say(up(
        TO_SHA,
        json!({ "state": "idle", "last": { "at": 100 } }),
    ));
    fake.healthy = false;
    let out = follow::follow(&fake, &started(), &fast());
    assert_eq!(out, Outcome::TimedOut);
    assert!(fake.confirmed.lock().unwrap().is_empty());
}

#[test]
fn a_rollback_is_reported_when_the_host_put_the_old_build_back() {
    let fake = Fake::offering().say(down()).say(up(
        FROM_SHA,
        last("rolled_back", 200, Some("the new build did not start")),
    ));
    let out = follow::follow(&fake, &started(), &fast());
    assert_eq!(
        out,
        Outcome::RolledBack("the new build did not start".into())
    );
    assert!(fake.confirmed.lock().unwrap().is_empty());
    let fake = Fake::offering().say(up(FROM_SHA, last("not_started", 200, None)));
    assert!(matches!(
        follow::follow(&fake, &started(), &fast()),
        Outcome::RolledBack(_)
    ));
}

#[test]
fn an_older_rollback_of_the_same_change_is_not_this_ones() {
    // The journal still shows yesterday's rollback (same time as before this update began).
    let fake = Fake::offering().say(up(FROM_SHA, last("rolled_back", 100, Some("old"))));
    assert_eq!(
        follow::follow(&fake, &started(), &fast()),
        Outcome::TimedOut
    );
}

#[test]
fn a_download_that_failed_is_reported_with_nothing_changed() {
    let fake = Fake::offering().say(up(
        FROM_SHA,
        json!({ "state": "failed", "error": "the release signature did not verify", "last": { "at": 100 } }),
    ));
    assert_eq!(
        follow::follow(&fake, &started(), &fast()),
        Outcome::Failed("the release signature did not verify".into())
    );
}

#[test]
fn a_build_that_refuses_the_confirmation_is_reported_and_left_to_roll_back() {
    let fake = Fake::offering().say(up(
        TO_SHA,
        json!({ "state": "idle", "last": { "at": 100 } }),
    ));
    *fake.confirm.lock().unwrap() = Some("nothing_to_confirm");
    assert!(matches!(
        follow::follow(&fake, &started(), &fast()),
        Outcome::Unconfirmed(_)
    ));
    // The same reply after a confirmation that did go through counts as done.
    let fake = Fake::offering().say(up(TO_SHA, last("confirmed", 300, None)));
    *fake.confirm.lock().unwrap() = Some("nothing_to_confirm");
    assert_eq!(
        follow::follow(&fake, &started(), &fast()),
        Outcome::Updated {
            held: 0,
            still_held: 0
        }
    );
}

#[test]
fn a_host_that_never_answers_ends_as_timed_out_and_says_what_protects_it() {
    let fake = Fake::offering().say(down());
    let out = follow::follow(&fake, &started(), &fast());
    assert_eq!(out, Outcome::TimedOut);
    let (title, body) = follow::note("macbook", "0.9.1-main.4", "0.9.1-main.5", &out);
    assert!(title.contains("macbook"));
    assert!(body.contains("puts 0.9.1-main.4 back by itself"), "{body}");
}

#[test]
fn only_one_follower_per_computer() {
    let first = follow::Guard::take("guard-test-host").unwrap();
    assert!(follow::Guard::take("guard-test-host").is_err());
    assert!(follow::Guard::take("another-host").is_ok());
    drop(first);
    assert!(follow::Guard::take("guard-test-host").is_ok());
}

#[test]
fn every_ending_has_a_plain_note() {
    let outcomes = [
        Outcome::Updated {
            held: 0,
            still_held: 0,
        },
        Outcome::Updated {
            held: 3,
            still_held: 0,
        },
        Outcome::Updated {
            held: 3,
            still_held: 1,
        },
        Outcome::RolledBack("it crashed".into()),
        Outcome::Failed("no space".into()),
        Outcome::Unconfirmed("refused".into()),
        Outcome::TimedOut,
    ];
    for o in outcomes {
        let (title, body) = follow::note("macbook", "1.0.0", "1.1.0", &o);
        assert!(!title.is_empty() && body.contains("macbook"), "{o:?}");
        assert!(
            !body.contains('\u{2014}') && !title.contains('\u{2014}'),
            "{o:?}"
        );
    }
    let (_, body) = follow::note(
        "macbook",
        "1.0.0",
        "1.1.0",
        &Outcome::Updated {
            held: 3,
            still_held: 1,
        },
    );
    assert!(body.contains("2 of 3"), "{body}");
}

#[test]
fn the_tool_is_registered_with_the_other_host_tools() {
    let db = Arc::new(Database::open_memory().unwrap());
    let names: Vec<String> = crate::host_overview::create_host_tools_with_extras(db)
        .iter()
        .map(|t| t.name().to_string())
        .collect();
    assert!(names.iter().any(|n| n == TOOL), "{names:?}");
}

fn off(exe: &str, managed: bool) -> Value {
    json!({ "why": "this build has no release key", "exe": exe, "service_managed": managed })
}

/// A host that cannot update itself gets one concrete command HQ can ask the owner to approve, and
/// that command is one `host_run` accepts and always puts on a card.
#[test]
fn a_host_that_cannot_update_itself_gets_a_command_the_owner_can_approve() {
    let cmd = install_command("macbook", &off("/Users/alice/.local/bin/hq", true), "main").unwrap();
    assert_eq!(cmd["cwd"], "/Users/alice/.local/bin");
    let script = cmd["argv"][2].as_str().unwrap();
    for part in [
        "https://agent-hq.online/install.sh",
        "--channel main",
        "--prefix /Users/alice/.local/bin",
        "launchctl kickstart -k gui/$(id -u)/com.hq.host",
    ] {
        assert!(script.contains(part), "{part}: {script}");
    }
    assert_eq!(cmd["restarts_the_host"], true);
    // host_run accepts it as written, and it is never a silent look.
    assert_eq!(crate::host_run::refusal(&cmd), None, "{cmd}");
    assert!(crate::host_run::changes_computer(&cmd));

    // A host started by hand has nothing to restart it: no restart is guessed.
    let by_hand = install_command("macbook", &off("/Users/alice/bin/hq", false), "main").unwrap();
    assert_eq!(by_hand["restarts_the_host"], false);
    assert!(!by_hand["argv"][2].as_str().unwrap().contains("launchctl"));

    // One that can reload keeps its terminals instead, with or without a service.
    let mut reloading = off("/Users/alice/bin/hq", false);
    reloading["reload"] = json!(true);
    let cmd = install_command("macbook", &reloading, "main").unwrap();
    assert_eq!(cmd["restarts_the_host"], true);
    let script = cmd["argv"][2].as_str().unwrap();
    assert!(
        script.contains("/Users/alice/bin/hq host reload"),
        "{script}"
    );
    assert_eq!(crate::host_run::refusal(&cmd), None, "{cmd}");

    // A path with a space or a quote, or a file that is not named hq, gets no command at all.
    for exe in [
        "/Users/alice/My Tools/hq",
        "/Users/alice/it's/bin/hq",
        "/Users/alice/bin/hq-host",
        "hq",
    ] {
        assert!(
            install_command("macbook", &off(exe, true), "main").is_none(),
            "{exe}"
        );
    }
}

#[test]
fn the_check_of_a_host_that_cannot_update_says_why_and_names_the_next_step() {
    let host: Host = Arc::new(ScriptedHost::new("/nonexistent/host").named("macbook"));
    let said = cannot_update_itself(
        &host,
        "this host cannot update itself: this build has no release key",
        Some(&off("/Users/alice/.local/bin/hq", true)),
    );
    assert_eq!(said["can_update"], false);
    assert!(said["host_run_args"]["argv"].is_array(), "{said}");
    let next = said["next"].as_str().unwrap();
    assert!(next.contains("host_run"), "{next}");
    assert!(next.contains("owner approves"), "{next}");
    // Never tells the owner to type commands themselves.
    assert!(!next.contains("yourself to run"), "{next}");

    let plain = cannot_update_itself(&host, "old", None);
    assert!(plain["host_run_args"].is_null());
    assert!(plain["next"].as_str().unwrap().contains("installer"));
}
