use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn build(version: &str, sha: &str) -> Build {
    Build {
        version: version.into(),
        git_sha: sha.into(),
    }
}

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("run")).unwrap();
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        fs::write(dir.path().join("bin/hq"), "old build").unwrap();
        Self { dir }
    }
    fn run(&self) -> PathBuf {
        self.dir.path().join("run")
    }
    fn exe(&self) -> PathBuf {
        self.dir.path().join("bin/hq")
    }
    fn staged(&self, text: &str) -> PathBuf {
        let p = self.dir.path().join("bin/.hq.staged");
        fs::write(&p, text).unwrap();
        p
    }
    fn swap_in(&self, text: &str) {
        begin(
            &self.run(),
            &self.exe(),
            &self.staged(text),
            build("0.9.0", "aaaaaaa1111"),
            build("0.9.1", "bbbbbbb2222"),
        )
        .unwrap();
    }
    fn exe_text(&self) -> String {
        fs::read_to_string(self.exe()).unwrap()
    }
}

#[test]
fn begin_keeps_the_old_file_journals_and_replaces_atomically() {
    let m = Machine::new();
    m.swap_in("new build");
    assert_eq!(m.exe_text(), "new build");
    assert_eq!(
        fs::read_to_string(m.run().join("update/hq.previous")).unwrap(),
        "old build"
    );
    let pending = Journal::load(&m.run()).pending.unwrap();
    assert_eq!(pending.to.version, "0.9.1");
    assert_eq!(pending.boots, 0);
    let mode = fs::metadata(m.exe()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
    let journal_mode = fs::metadata(m.run().join(JOURNAL_FILE))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(journal_mode, 0o600);
    assert!(!temp_beside(&m.exe()).exists());
}

#[test]
fn a_swap_that_fails_leaves_the_file_and_the_journal_as_they_were() {
    let m = Machine::new();
    let missing = m.dir.path().join("bin/not-there");
    let err = begin(
        &m.run(),
        &m.exe(),
        &missing,
        build("0.9.0", "aaaaaaa1111"),
        build("0.9.1", "bbbbbbb2222"),
    );
    assert!(err.is_err());
    assert_eq!(m.exe_text(), "old build");
    assert_eq!(Journal::load(&m.run()).pending, None);
}

#[test]
fn a_new_build_that_starts_is_on_probation_until_confirmed() {
    let m = Machine::new();
    m.swap_in("new build");
    let running = build("0.9.1", "bbbbbbb2222ff");
    assert_eq!(on_boot(&m.run(), &running, 3), Boot::Probation);
    assert_eq!(Journal::load(&m.run()).pending.unwrap().boots, 1);

    // The wrong commit cannot confirm it, and neither can a made-up one.
    assert!(confirm(&m.run(), &running, "ccccccc3333").is_err());
    assert!(confirm(&m.run(), &build("0.9.0", "aaaaaaa1111"), "bbbbbbb2222").is_err());
    let done = confirm(&m.run(), &running, "bbbbbbb2222").unwrap();
    assert_eq!(done.outcome, Outcome::Confirmed);
    let journal = Journal::load(&m.run());
    assert_eq!(journal.pending, None);
    assert_eq!(journal.last.unwrap().outcome, Outcome::Confirmed);
    // Asking twice is fine, asking about something else is not.
    assert!(confirm(&m.run(), &running, "bbbbbbb2222").is_ok());
    assert!(confirm(&m.run(), &running, "ccccccc3333").is_err());
    assert_eq!(on_boot(&m.run(), &running, 3), Boot::Normal);
}

#[test]
fn a_crash_loop_puts_the_old_file_back() {
    let m = Machine::new();
    m.swap_in("new build");
    let running = build("0.9.1", "bbbbbbb2222");
    for _ in 0..3 {
        assert_eq!(on_boot(&m.run(), &running, 3), Boot::Probation);
    }
    let Boot::Rollback(why) = on_boot(&m.run(), &running, 3) else {
        panic!("the fourth start is a loop");
    };
    assert!(why.contains("4 times"), "{why}");
    let done = roll_back(&m.run(), &why).unwrap();
    assert_eq!(done.outcome, Outcome::RolledBack);
    assert_eq!(m.exe_text(), "old build");
    assert_eq!(
        fs::metadata(m.exe()).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let journal = Journal::load(&m.run());
    assert_eq!(journal.pending, None);
    assert_eq!(journal.last.unwrap().reason.unwrap(), why);
    // The old build then starts with nothing pending.
    assert_eq!(
        on_boot(&m.run(), &build("0.9.0", "aaaaaaa1111"), 3),
        Boot::Normal
    );
    assert!(roll_back(&m.run(), "again").is_err());
}

#[test]
fn an_old_build_starting_after_a_swap_that_never_took_is_noted_and_dropped() {
    let m = Machine::new();
    m.swap_in("new build");
    let old = build("0.9.0", "aaaaaaa1111");
    assert_eq!(on_boot(&m.run(), &old, 3), Boot::Normal);
    let journal = Journal::load(&m.run());
    assert_eq!(journal.pending, None);
    assert_eq!(journal.last.unwrap().outcome, Outcome::NotStarted);
}

#[test]
fn a_damaged_journal_is_an_empty_one() {
    let m = Machine::new();
    fs::write(m.run().join(JOURNAL_FILE), "{ not json").unwrap();
    assert_eq!(Journal::load(&m.run()), Journal::default());
    assert_eq!(
        on_boot(&m.run(), &build("0.9.1", "bbbbbbb2222"), 3),
        Boot::Normal
    );
}

#[test]
fn short_and_long_hashes_of_one_commit_match_but_a_stub_never_does() {
    let b = build("0.9.1", "bbbbbbb2222");
    assert!(b.same_commit("bbbbbbb2222aaaa"));
    assert!(b.same_commit("BBBBBBB2222"));
    assert!(!b.same_commit("bbbbbbb3"));
    assert!(!b.same_commit(""));
    assert!(!build("x", "").same_commit(""));
    assert!(!build("x", "bbb").same_commit("bbb"));
}

#[test]
fn only_a_service_that_restarts_the_host_counts() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert!(service_managed(
        &env(&[("XPC_SERVICE_NAME", "com.hq.host")]),
        "com.hq.host"
    ));
    assert!(service_managed(
        &env(&[("INVOCATION_ID", "abc")]),
        "com.hq.host"
    ));
    // A shell started by Terminal says 0; another job's label is not this host's.
    assert!(!service_managed(
        &env(&[("XPC_SERVICE_NAME", "0")]),
        "com.hq.host"
    ));
    assert!(!service_managed(
        &env(&[("XPC_SERVICE_NAME", "com.other")]),
        "com.hq.host"
    ));
    assert!(!service_managed(
        &env(&[("INVOCATION_ID", "")]),
        "com.hq.host"
    ));
    assert!(!service_managed(&env(&[]), "com.hq.host"));
    // A script's own restart loop, where there is no service manager.
    assert!(service_managed(
        &env(&[("HQ_HOST_SUPERVISED", "1")]),
        "com.hq.host"
    ));
    assert!(!service_managed(
        &env(&[("HQ_HOST_SUPERVISED", "0")]),
        "com.hq.host"
    ));
}

struct FakeUpdater {
    exe_dir: PathBuf,
    latest: Build,
    fail: Mutex<Option<String>>,
    prepared: AtomicUsize,
    dropped: Arc<AtomicUsize>,
    swapped: Arc<AtomicUsize>,
    /// What the downloaded file holds.
    staged: Mutex<String>,
}

impl Updater for FakeUpdater {
    fn check(&self) -> Result<Available, String> {
        Ok(Available {
            current: build("0.9.0", "aaaaaaa1111"),
            latest: Some(self.latest.clone()),
            update_available: true,
            platform_published: true,
            blocked: false,
            channel: "main".into(),
            note: None,
        })
    }
    fn prepare(&self, expect: &str) -> Result<Staged, String> {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if let Some(e) = self.fail.lock().unwrap().clone() {
            return Err(e);
        }
        if expect != self.latest.version {
            return Err(format!("the channel now offers {}", self.latest.version));
        }
        let path = self.exe_dir.join(".hq.staged");
        fs::write(&path, self.staged.lock().unwrap().as_str()).unwrap();
        let (dropped, swapped) = (self.dropped.clone(), self.swapped.clone());
        Ok(Staged {
            from: build("0.9.0", "aaaaaaa1111"),
            to: self.latest.clone(),
            path,
            warnings: vec![],
            finish: Box::new(move |fate| {
                match fate {
                    Fate::Swapped => swapped.fetch_add(1, Ordering::SeqCst),
                    Fate::Dropped => dropped.fetch_add(1, Ordering::SeqCst),
                };
            }),
        })
    }
}

fn state(m: &Machine, managed: bool) -> (Arc<State>, Arc<FakeUpdater>) {
    let updater = Arc::new(FakeUpdater {
        exe_dir: m.exe().parent().unwrap().to_path_buf(),
        latest: build("0.9.1", "bbbbbbb2222"),
        fail: Mutex::new(None),
        prepared: AtomicUsize::new(0),
        dropped: Arc::new(AtomicUsize::new(0)),
        swapped: Arc::new(AtomicUsize::new(0)),
        staged: Mutex::new("new build".into()),
    });
    let state = Arc::new(State::new(Support {
        updater: updater.clone(),
        dir: m.run(),
        exe: m.exe(),
        running: build("0.9.0", "aaaaaaa1111"),
        service_managed: managed,
        confirm_window: Duration::from_millis(300),
        bring_others: false,
    }));
    (state, updater)
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("never saw: {what}");
}

fn code(r: Result<Value, ErrorBody>) -> String {
    r.unwrap_err().code
}

#[test]
fn an_update_downloads_swaps_and_asks_for_a_restart_without_a_command_in_sight() {
    let m = Machine::new();
    let (state, updater) = state(&m, true);
    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    let reply = state
        .apply(
            &json!({ "to": "0.9.1", "from": "0.9.0" }),
            Busy::default,
            move || flag.store(true, Ordering::SeqCst),
        )
        .unwrap();
    assert_eq!(reply["started"], true);
    wait_for("the restart", || restarted.load(Ordering::SeqCst));
    assert_eq!(m.exe_text(), "new build");
    assert_eq!(updater.swapped.load(Ordering::SeqCst), 1);
    assert_eq!(updater.dropped.load(Ordering::SeqCst), 0);
    let status = state.status();
    assert_eq!(status["state"], "restarting");
    assert_eq!(status["pending"]["to"]["version"], "0.9.1");
}

#[test]
fn nothing_is_downloaded_when_the_request_cannot_be_honoured() {
    let m = Machine::new();
    let (state, updater) = state(&m, true);
    let apply = |params: Value, busy: Busy| state.apply(&params, move || busy, || {});
    // The card the owner saw named another version of this host.
    assert_eq!(
        code(apply(
            json!({ "to": "0.9.1", "from": "0.8.0" }),
            Busy::default()
        )),
        "version_mismatch"
    );
    // Helpers are working and the owner did not say to go ahead.
    let busy = Busy {
        working: 2,
        blocked: 1,
        commands: 0,
    };
    let refused = apply(json!({ "to": "0.9.1" }), busy).unwrap_err();
    assert_eq!(refused.code, "agents_busy");
    assert!(
        refused
            .message
            .contains("2 working, 1 waiting for an answer"),
        "{}",
        refused.message
    );
    // Anything the caller adds beyond the two things it may say is refused outright.
    assert_eq!(
        code(apply(
            json!({ "to": "0.9.1", "url": "https://example.com/x" }),
            Busy::default()
        )),
        "invalid_params"
    );
    assert_eq!(
        code(apply(
            json!({ "to": "0.9.1", "argv": ["sh"] }),
            Busy::default()
        )),
        "invalid_params"
    );
    assert_eq!(updater.prepared.load(Ordering::SeqCst), 0);
    assert_eq!(m.exe_text(), "old build");
}

/// A build that says it can take over from the running one.
const TAKES_OVER: &str = "#!/bin/sh\necho 1\n";

#[test]
fn a_host_started_by_hand_updates_and_leaves_a_guard_behind() {
    let m = Machine::new();
    let guarded = m.dir.path().join("guarded");
    // The kept old build is what gets started as the guard.
    let old = format!(
        "#!/bin/sh\necho \"$HQ_HOST_UPDATE_GUARD\" > '{}'\n",
        guarded.display()
    );
    fs::write(m.exe(), &old).unwrap();
    fs::set_permissions(m.exe(), fs::Permissions::from_mode(0o755)).unwrap();
    let (state, updater) = state(&m, false);
    *updater.staged.lock().unwrap() = TAKES_OVER.into();
    assert_eq!(state.check(Busy::default()).unwrap()["can_update"], true);
    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    state
        .apply(&json!({ "to": "0.9.1" }), Busy::default, move || {
            flag.store(true, Ordering::SeqCst)
        })
        .unwrap();
    wait_for("the restart", || restarted.load(Ordering::SeqCst));
    assert_eq!(m.exe_text(), TAKES_OVER);
    let job = fs::read_to_string(guarded).unwrap();
    assert!(
        job.starts_with(&format!("{}:", std::process::id())),
        "{job}"
    );
}

#[test]
fn a_host_started_by_hand_refuses_a_build_that_cannot_take_over() {
    let m = Machine::new();
    let (state, updater) = state(&m, false);
    state
        .apply(&json!({ "to": "0.9.1" }), Busy::default, || {
            panic!("no restart")
        })
        .unwrap();
    wait_for("the failure", || state.status()["state"] == "failed");
    let why = state.status()["error"].as_str().unwrap().to_string();
    assert!(why.contains("cannot take over"), "{why}");
    assert_eq!(m.exe_text(), "old build");
    assert_eq!(updater.dropped.load(Ordering::SeqCst), 1);
    assert_eq!(Journal::load(&m.run()), Journal::default());
}

#[test]
fn a_host_started_by_hand_goes_back_when_no_guard_can_be_left() {
    let m = Machine::new();
    let (state, updater) = state(&m, false);
    *updater.staged.lock().unwrap() = TAKES_OVER.into();
    // "old build" is not a program, so the kept copy of it cannot be started.
    state
        .apply(&json!({ "to": "0.9.1" }), Busy::default, || {
            panic!("no restart")
        })
        .unwrap();
    wait_for("the failure", || state.status()["state"] == "failed");
    assert_eq!(m.exe_text(), "old build");
    let journal = Journal::load(&m.run());
    assert_eq!(journal.pending, None);
    assert_eq!(journal.last.unwrap().outcome, Outcome::RolledBack);
}

#[test]
fn force_goes_ahead_with_agents_running() {
    let m = Machine::new();
    let (state, _) = state(&m, true);
    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    let busy = || Busy {
        working: 1,
        blocked: 0,
        commands: 0,
    };
    state
        .apply(&json!({ "to": "0.9.1", "force": true }), busy, move || {
            flag.store(true, Ordering::SeqCst)
        })
        .unwrap();
    wait_for("the restart", || restarted.load(Ordering::SeqCst));
    assert_eq!(m.exe_text(), "new build");
}

#[test]
fn helpers_that_start_during_the_download_stop_the_swap() {
    let m = Machine::new();
    let (state, updater) = state(&m, true);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    // Quiet when asked, then busy for the second look after the download.
    let busy = move || {
        if seen.fetch_add(1, Ordering::SeqCst) == 0 {
            Busy::default()
        } else {
            Busy {
                working: 1,
                blocked: 0,
                commands: 0,
            }
        }
    };
    state
        .apply(&json!({ "to": "0.9.1" }), busy, || {
            panic!("must not restart")
        })
        .unwrap();
    wait_for("the failure", || state.status()["state"] == "failed");
    assert!(
        state.status()["error"]
            .as_str()
            .unwrap()
            .contains("downloading")
    );
    assert_eq!(m.exe_text(), "old build");
    assert_eq!(updater.dropped.load(Ordering::SeqCst), 1);
    assert!(!m.dir.path().join("bin/.hq.staged").exists());
    assert_eq!(Journal::load(&m.run()).pending, None);
}

#[test]
fn a_failed_download_is_reported_and_changes_nothing() {
    let m = Machine::new();
    let (state, updater) = state(&m, true);
    *updater.fail.lock().unwrap() = Some("the signature does not verify".into());
    state
        .apply(&json!({ "to": "0.9.1" }), Busy::default, || {
            panic!("no restart")
        })
        .unwrap();
    wait_for("the failure", || state.status()["state"] == "failed");
    assert_eq!(state.status()["error"], "the signature does not verify");
    assert_eq!(m.exe_text(), "old build");
    // The owner may try again once it has failed.
    state
        .apply(&json!({ "to": "0.9.1" }), Busy::default, || {})
        .unwrap();
}

#[test]
fn one_update_at_a_time_and_none_while_one_waits_for_its_confirmation() {
    let m = Machine::new();
    let (state, _) = state(&m, true);
    let gate = Arc::new(AtomicBool::new(false));
    let hold = gate.clone();
    let slow = move || {
        while !hold.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        Busy::default()
    };
    // The second look (after the download) blocks until released, so the run stays in progress.
    let first = Arc::new(AtomicUsize::new(0));
    let counter = first.clone();
    let busy = move || {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            Busy::default()
        } else {
            slow()
        }
    };
    state.apply(&json!({ "to": "0.9.1" }), busy, || {}).unwrap();
    wait_for("the run to be in progress", || {
        first.load(Ordering::SeqCst) >= 2
    });
    assert_eq!(
        code(state.apply(&json!({ "to": "0.9.1" }), Busy::default, || {})),
        "update_running"
    );
    gate.store(true, Ordering::SeqCst);
    wait_for("the swap", || Journal::load(&m.run()).pending.is_some());
    wait_for("the run to settle", || {
        state.status()["state"] == "restarting"
    });
    assert_eq!(
        code(state.apply(&json!({ "to": "0.9.2" }), Busy::default, || {})),
        "update_pending"
    );
}

#[test]
fn confirming_through_the_host_ends_the_probation() {
    let m = Machine::new();
    m.swap_in("new build");
    let running = build("0.9.1", "bbbbbbb2222");
    let state = Arc::new(State::new(Support {
        updater: state(&m, true).1,
        dir: m.run(),
        exe: m.exe(),
        running,
        service_managed: true,
        confirm_window: Duration::from_millis(400),
        bring_others: false,
    }));
    assert_eq!(
        on_boot(&m.run(), &state.support.running, 3),
        Boot::Probation
    );
    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    state.watch(move || flag.store(true, Ordering::SeqCst));
    assert_eq!(
        code(state.confirm(&json!({ "to_sha": "ccccccc3333" }))),
        "nothing_to_confirm"
    );
    let ok = state.confirm(&json!({ "to_sha": "bbbbbbb2222" })).unwrap();
    assert_eq!(ok["finished"]["outcome"], "confirmed");
    std::thread::sleep(Duration::from_millis(900));
    assert!(!restarted.load(Ordering::SeqCst), "a confirmed build stays");
    assert_eq!(m.exe_text(), "new build");
}

#[test]
fn a_new_build_nobody_confirms_is_replaced_by_the_old_one() {
    let m = Machine::new();
    m.swap_in("new build");
    let state = Arc::new(State::new(Support {
        updater: state(&m, true).1,
        dir: m.run(),
        exe: m.exe(),
        running: build("0.9.1", "bbbbbbb2222"),
        service_managed: true,
        confirm_window: Duration::from_millis(300),
        bring_others: false,
    }));
    let restarted = Arc::new(AtomicBool::new(false));
    let flag = restarted.clone();
    state.watch(move || flag.store(true, Ordering::SeqCst));
    wait_for("the rollback", || restarted.load(Ordering::SeqCst));
    assert_eq!(m.exe_text(), "old build");
    let last = Journal::load(&m.run()).last.unwrap();
    assert_eq!(last.outcome, Outcome::RolledBack);
    assert!(last.reason.unwrap().contains("did not confirm"));
}

#[test]
fn a_host_that_cannot_update_says_why_and_where_it_runs() {
    let off = Off {
        why: "this build has no release key".into(),
        exe: PathBuf::from("/Users/alice/.local/bin/hq"),
        service_managed: true,
    };
    let said = off.message();
    for part in [
        "no release key",
        "/Users/alice/.local/bin/hq",
        "service manager",
        "release build",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(off.report()["exe"], "/Users/alice/.local/bin/hq");
    let by_hand = Off {
        service_managed: false,
        ..off
    };
    assert!(by_hand.message().contains("started by hand"));
}
