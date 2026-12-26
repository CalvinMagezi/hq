use super::*;
use crate::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;

const REPO: &str = "acme/widgets";

/// A scripted host that answers `pr checks` for any number from `plan_<n>.json`, and fails with
/// `error_<n>` present. Every call is logged.
struct Fixture {
    dir: tempfile::TempDir,
    db: Arc<Database>,
    /// The chat new watches belong to.
    owner: Option<&'static str>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\n\
        n=$(echo \"$*\" | grep -o '\"number\":[0-9]*' | head -1 | cut -d: -f2)\n\
        if [ -e \"$d/error_$n\" ]; then echo '{\"error\":{\"code\":\"gh_failed\",\"message\":\"no network\"}}' >&2; exit 1; fi\n\
        cat \"$d/plan_$n.json\"\n";
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Fixture {
        dir,
        db: Arc::new(Database::open_memory().unwrap()),
        owner: None,
    }
}

/// One check line: `("ci", "passed")`.
type Check = (&'static str, &'static str);

impl Fixture {
    fn set(&self, n: u64, pr_state: &str, checks: &[Check]) {
        let overall = if checks.is_empty() {
            "none"
        } else if checks.iter().any(|c| c.1 == "failed") {
            "failed"
        } else if checks.iter().any(|c| c.1 == "pending") {
            "pending"
        } else {
            "passed"
        };
        let list: Vec<String> = checks
            .iter()
            .map(|(name, state)| format!(r#"{{"name":"{name}","state":"{state}"}}"#))
            .collect();
        let json = format!(
            r#"{{"repo":"{REPO}","number":{n},"title":"SECRET TITLE {n}","url":"https://example.com/{REPO}/pull/{n}","state":"{pr_state}","is_draft":false,"base":"main","head_ref":"feat/{n}","head_sha":"abc","mergeable":"MERGEABLE","overall":"{overall}","checks":[{}]}}"#,
            list.join(",")
        );
        std::fs::write(self.dir.path().join(format!("plan_{n}.json")), json).unwrap();
        let _ = std::fs::remove_file(self.dir.path().join(format!("error_{n}")));
    }

    fn break_read(&self, n: u64) {
        std::fs::write(self.dir.path().join(format!("error_{n}")), "").unwrap();
    }

    fn host(&self) -> Host {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("scripted-host")).without_binary_preflight(),
        )
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn watch(&self, id: &str, ns: &[u64], now: i64, minutes: i64) -> PrWatch {
        self.watch_on(id, ns, now, minutes, None)
    }

    fn watch_on(
        &self,
        id: &str,
        ns: &[u64],
        now: i64,
        minutes: i64,
        branch: Option<&str>,
    ) -> PrWatch {
        let prs: Vec<WatchedPr> = ns
            .iter()
            .map(|n| WatchedPr {
                repo: REPO.into(),
                number: *n,
                state: "unknown".into(),
            })
            .collect();
        let new = pr_watches::NewWatch {
            id,
            prs: &prs,
            host: None,
            created_at: now,
            expires_at: now + minutes * 60,
            first_check_at: now + POLL_SECS,
            owner_thread: self.owner,
            branch,
            task_id: None,
            last_signature: None,
        };
        pr_watches::create(&self.db, &new, MAX_OPEN).unwrap()
    }

    fn wakes(&self) -> Vec<hq_db::pr_watch_wakes::Wake> {
        hq_db::pr_watch_wakes::claim(&self.db, i64::MAX / 2).unwrap()
    }

    fn sweep(&self, now: i64) -> Swept {
        let host = self.host();
        let open = move |_: Option<&str>| Ok(host.clone());
        sweep(&self.db, &open, now).unwrap()
    }

    fn items(&self) -> Vec<(String, String)> {
        self.db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT title, body FROM value_items WHERE source_task = ?1 ORDER BY created_at",
                )?;
                let rows = stmt
                    .query_map([PR_WATCH_SOURCE], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .unwrap()
    }

    fn chat_lines(&self) -> Vec<String> {
        let main = self.db.with_conn(hq_db::chat::main_thread).unwrap();
        self.lines_in(&main.thread_id)
    }

    fn lines_in(&self, thread: &str) -> Vec<String> {
        self.db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT content FROM chat_messages WHERE thread_id = ?1 \
                     AND json_extract(meta, '$.notice.kind') = ?2 ORDER BY rowid",
                )?;
                let rows = stmt
                    .query_map(rusqlite::params![thread, NOTICE_KIND], |r| r.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()?;
                Ok(rows)
            })
            .unwrap()
    }

    fn status(&self, id: &str) -> String {
        pr_watches::get(&self.db, id).unwrap().unwrap().status
    }
}

fn wp(n: u64, state: &str) -> WatchedPr {
    WatchedPr {
        repo: REPO.into(),
        number: n,
        state: state.into(),
    }
}

const PASS: &[Check] = &[("ci", "passed"), ("lint", "passed")];
const RUN: &[Check] = &[("ci", "pending"), ("lint", "passed")];
const FAIL: &[Check] = &[("ci", "failed"), ("lint", "passed")];

#[test]
fn what_a_read_means() {
    use Decision::*;
    let d = |states: &[&str], early| {
        let prs: Vec<WatchedPr> = states
            .iter()
            .enumerate()
            .map(|(i, s)| wp(i as u64 + 1, s))
            .collect();
        decide(&prs, early)
    };
    assert_eq!(d(&["passed", "passed"], false), Finish("green"));
    assert_eq!(d(&["passed", "merged"], false), Finish("green"));
    assert_eq!(d(&["passed", "failed"], false), Finish("red"));
    assert_eq!(d(&["closed"], false), Finish("red"));
    assert_eq!(d(&["passed", "pending"], false), Keep);
    assert_eq!(d(&["pending", "pending"], false), Keep);
    assert_eq!(d(&["failed", "pending"], false), EarlyRed);
    assert_eq!(d(&["failed", "pending"], true), Keep, "said once");
    assert_eq!(d(&[], false), Keep);
}

#[test]
fn a_pull_request_state_comes_from_gh_words() {
    let read = |state: &str, overall: &str| PrChecks {
        repo: REPO.into(),
        number: 1,
        title: "t".into(),
        url: "u".into(),
        state: state.into(),
        is_draft: false,
        base: "main".into(),
        head_ref: "x".into(),
        head_sha: "s".into(),
        mergeable: "MERGEABLE".into(),
        overall: overall.into(),
        checks: vec![],
    };
    assert_eq!(state_of(&read("OPEN", "passed")), "passed");
    assert_eq!(state_of(&read("OPEN", "failed")), "failed");
    assert_eq!(state_of(&read("OPEN", "pending")), "pending");
    assert_eq!(
        state_of(&read("OPEN", "none")),
        "pending",
        "not reported yet"
    );
    assert_eq!(state_of(&read("MERGED", "passed")), "merged");
    assert_eq!(state_of(&read("CLOSED", "failed")), "closed");
}

#[test]
fn names_are_short_and_a_long_list_is_folded() {
    let many: Vec<WatchedPr> = (1..=7).map(|n| wp(n, "passed")).collect();
    assert_eq!(names(&many[..2]), "widgets#1, widgets#2");
    assert_eq!(
        names(&many),
        "widgets#1, widgets#2, widgets#3, widgets#4 and 3 more"
    );
}

#[test]
fn the_chat_line_never_carries_a_title_or_a_check_name() {
    let f = fixture();
    f.set(7, "OPEN", FAIL);
    let w = f.watch("aaaa1111-0", &[7], 0, 60);
    let host = f.host();
    let read = read_all(&host, &w.prs).unwrap();
    let ping = build_ping(Event::Red, &w, &read.prs, &read.checks, 600);
    assert!(ping.title.contains("widgets#7"), "{}", ping.title);
    assert!(!ping.chat_line.contains("SECRET TITLE"));
    assert!(!ping.chat_line.contains("ci"), "{}", ping.chat_line);
    assert!(!ping.title.contains("SECRET") && !ping.body.contains("SECRET"));
    assert!(ping.body.contains("failed: ci"), "{}", ping.body);
}

#[test]
fn all_green_is_said_once_and_ends_the_watch() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.set(2, "OPEN", PASS);
    let w = f.watch("aaaa1111-1", &[1, 2], 1_000, 180);

    // Not due yet: nothing is read.
    assert_eq!(f.sweep(1_000 + POLL_SECS - 1), Swept::default());
    assert_eq!(f.calls(), 0);

    // Due, one still running: read, nothing said, next look in two minutes.
    let first = f.sweep(1_000 + POLL_SECS);
    assert_eq!((first.read, first.pinged, first.finished), (1, 0, 0));
    assert_eq!(f.calls(), 2);
    assert!(f.items().is_empty() && f.chat_lines().is_empty());
    let stored = pr_watches::get(&f.db, &w.id).unwrap().unwrap();
    assert_eq!(stored.next_check_at, 1_000 + 2 * POLL_SECS);
    assert_eq!(stored.prs[0].state, "pending");
    assert_eq!(stored.prs[1].state, "passed");

    // Now green.
    f.set(1, "OPEN", PASS);
    let done = f.sweep(1_000 + 2 * POLL_SECS);
    assert_eq!((done.pinged, done.finished), (1, 1));
    assert_eq!(f.status(&w.id), "green");
    let items = f.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, "CI green on widgets#1, widgets#2");
    assert!(items[0].1.contains("widgets#1: all 2 checks passed"));
    assert_eq!(f.chat_lines().len(), 1);
    assert!(f.chat_lines()[0].starts_with("CI is green on widgets#1, widgets#2"));

    // Over: later passes read nothing and say nothing.
    let calls = f.calls();
    assert_eq!(f.sweep(1_000 + 10 * POLL_SECS), Swept::default());
    assert_eq!(f.calls(), calls);
    assert_eq!((f.items().len(), f.chat_lines().len()), (1, 1));
}

#[test]
fn a_watch_made_in_a_topic_chat_says_the_result_there() {
    let mut f = fixture();
    let topic =
        f.db.with_conn(|c| {
            let main = hq_db::chat::main_thread(c)?.thread_id;
            let by = hq_db::topics::store::NameSource::Owner;
            hq_db::topics::store::create(c, &main, "Cattle farm", by, None)?;
            Ok(hq_db::topics::chat::open(c, "cattle-farm")?
                .unwrap()
                .thread_id)
        })
        .unwrap();
    f.owner = Some(topic.clone().leak());
    f.set(1, "OPEN", PASS);
    f.watch("w-topic", &[1], 1_000, 60);
    assert_eq!(f.sweep(1_000 + POLL_SECS).finished, 1);
    assert_eq!(f.lines_in(&topic).len(), 1);
    assert!(f.chat_lines().is_empty(), "nothing in the main chat");
}

#[test]
fn a_failure_is_told_early_once_and_again_when_everything_finished() {
    let f = fixture();
    f.set(1, "OPEN", FAIL);
    f.set(2, "OPEN", RUN);
    let w = f.watch("bbbb2222-1", &[1, 2], 0, 180);

    let early = f.sweep(POLL_SECS);
    assert_eq!((early.pinged, early.finished), (1, 0));
    assert_eq!(f.status(&w.id), "watching");
    assert!(f.items()[0].0.starts_with("CI failed on widgets#1"));
    assert!(f.chat_lines()[0].contains("widgets#2 is still running"));

    // Still failing, still running: not said again.
    assert_eq!(f.sweep(2 * POLL_SECS).pinged, 0);

    f.set(2, "OPEN", PASS);
    let end = f.sweep(3 * POLL_SECS);
    assert_eq!((end.pinged, end.finished), (1, 1));
    assert_eq!(f.status(&w.id), "red");
    assert_eq!(f.items().len(), 2);
    assert!(f.items()[1].1.contains("widgets#2: all 2 checks passed"));
}

#[test]
fn a_merged_pull_request_counts_as_done() {
    let f = fixture();
    f.set(1, "MERGED", PASS);
    f.set(2, "OPEN", PASS);
    let w = f.watch("cccc3333-1", &[1, 2], 0, 60);
    f.sweep(POLL_SECS);
    assert_eq!(f.status(&w.id), "green");
    assert!(f.items()[0].1.contains("widgets#1: merged"));
}

#[test]
fn a_watch_that_runs_out_of_time_says_what_is_still_running() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    let w = f.watch("dddd4444-1", &[1], 0, 10);
    f.sweep(5 * 60);
    assert_eq!(f.status(&w.id), "watching");
    let out = f.sweep(10 * 60);
    assert_eq!((out.pinged, out.finished), (1, 1));
    assert_eq!(f.status(&w.id), "expired");
    assert!(
        f.items()[0]
            .0
            .starts_with("Still waiting on CI for widgets#1")
    );
    assert!(f.chat_lines()[0].contains("after 10 min"));
}

#[test]
fn reads_that_keep_failing_end_the_watch_with_a_line() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.break_read(1);
    let w = f.watch("eeee5555-1", &[1], 0, 600);
    // Failing, but not for long: the watch stays and says nothing.
    for i in 1..=10 {
        f.sweep(i * POLL_SECS);
    }
    assert_eq!(f.status(&w.id), "watching");
    assert!(f.items().is_empty());
    // A good read in between clears the clock.
    f.set(1, "OPEN", RUN);
    f.sweep(11 * POLL_SECS);
    assert_eq!(
        pr_watches::get(&f.db, &w.id)
            .unwrap()
            .unwrap()
            .unreadable_since,
        None
    );
    f.break_read(1);
    let base = 12 * POLL_SECS;
    let mut t = base;
    while f.status(&w.id) == "watching" {
        f.sweep(t);
        t += POLL_SECS;
        assert!(t < base + 3_600, "never gave up");
    }
    assert_eq!(f.status(&w.id), "unreadable");
    assert!(t - base >= UNREADABLE_AFTER_SECS);
    assert!(f.items()[0].0.starts_with("Cannot read CI for widgets#1"));
}

#[test]
fn a_pipeline_watch_outlives_a_computer_that_slept_and_says_so_once() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.break_read(1);
    let w = f.watch_on("gggg7777-1", &[1], 0, 24 * 60, Some("hq/slice-1"));
    let mut t = POLL_SECS;
    // Two hours of reads that fail: a chat watch would have ended after half an hour.
    while t < 2 * 3_600 {
        f.sweep(t);
        t += POLL_SECS;
    }
    assert_eq!(f.status(&w.id), "watching");
    assert_eq!(f.items().len(), 1, "one item, however long it lasts");
    assert!(
        f.items()[0]
            .0
            .starts_with("Cannot read CI for widgets#1 yet")
    );
    assert_eq!(f.chat_lines().len(), 1);
    // It asked far less often than every two minutes once it had said so.
    let after = pr_watches::get(&f.db, &w.id).unwrap().unwrap();
    assert!(after.next_check_at - after.unreadable_since.unwrap() > UNREADABLE_AFTER_SECS);
    // The computer wakes: the next read counts, the clock clears, the watch goes on to green.
    f.set(1, "OPEN", PASS);
    f.sweep(after.next_check_at);
    assert_eq!(f.status(&w.id), "green");
}

#[test]
fn a_pipeline_watch_still_ends_at_its_own_time_limit_when_unreadable() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.break_read(1);
    let w = f.watch_on("hhhh8888-1", &[1], 0, 60, Some("hq/slice-1"));
    let mut t = POLL_SECS;
    while f.status(&w.id) == "watching" && t < 4 * 3_600 {
        f.sweep(t);
        t += POLL_SECS;
    }
    assert_eq!(f.status(&w.id), "expired");
}

#[test]
fn a_computer_that_does_not_answer_is_asked_once_per_pass() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.set(2, "OPEN", RUN);
    f.break_read(1);
    f.watch("ffff6666-1", &[1], 0, 60);
    f.watch("ffff6666-2", &[2], 0, 60);
    f.sweep(POLL_SECS);
    assert_eq!(
        f.calls(),
        1,
        "the second watch on the same computer was not tried this pass"
    );
}

#[tokio::test]
async fn create_returns_at_once_and_a_second_identical_ask_adds_nothing() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.set(2, "OPEN", PASS);
    let tool = PrWatchTool::new(f.db.clone());
    let host = f.host();
    let open = move |_: Option<&str>| Ok(host.clone());
    let prs = vec![wp(1, "unknown"), wp(2, "unknown")];
    let made = tool
        .create_with(prs.clone(), 90, None, &PublishConfig::default(), &open)
        .await
        .unwrap();
    assert!(made.get("settled").is_none(), "{made}");
    assert_eq!(made["status"], "watching");
    assert_eq!(made["minutes_left"], 90);
    assert!(made["note"].as_str().unwrap().contains("do not wait"));
    assert_eq!(pr_watches::watching(&f.db).unwrap().len(), 1);

    let again = tool
        .create_with(prs, 90, None, &PublishConfig::default(), &open)
        .await
        .unwrap();
    assert_eq!(again["id"], made["id"]);
    assert_eq!(pr_watches::watching(&f.db).unwrap().len(), 1);

    let listed = tool.list().unwrap();
    assert_eq!(listed["watches"].as_array().unwrap().len(), 1);
    let cancelled = tool
        .cancel(&json!({ "id": made["ref"].as_str().unwrap() }))
        .unwrap();
    assert_eq!(cancelled["cancelled"].as_array().unwrap().len(), 1);
    assert!(pr_watches::watching(&f.db).unwrap().is_empty());
    assert!(tool.cancel(&json!({ "id": "nonexistent" })).is_err());
}

#[tokio::test]
async fn pull_requests_that_already_finished_start_no_watch() {
    let f = fixture();
    f.set(1, "OPEN", PASS);
    let tool = PrWatchTool::new(f.db.clone());
    let host = f.host();
    let open = move |_: Option<&str>| Ok(host.clone());
    let said = tool
        .create_with(
            vec![wp(1, "unknown")],
            60,
            None,
            &PublishConfig::default(),
            &open,
        )
        .await
        .unwrap();
    assert_eq!(said["settled"], true);
    assert_eq!(said["result"], "green");
    assert!(pr_watches::watching(&f.db).unwrap().is_empty());
}

#[tokio::test]
async fn a_pull_request_the_host_cannot_read_is_refused_not_watched_forever() {
    let f = fixture();
    f.set(1, "OPEN", RUN);
    f.break_read(1);
    let tool = PrWatchTool::new(f.db.clone());
    let host = f.host();
    let open = move |_: Option<&str>| Ok(host.clone());
    let err = tool
        .create_with(
            vec![wp(1, "unknown")],
            60,
            None,
            &PublishConfig::default(),
            &open,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Nothing is being watched"), "{err}");
    assert!(pr_watches::watching(&f.db).unwrap().is_empty());
}

#[tokio::test]
async fn several_watches_run_at_once_up_to_a_cap() {
    let f = fixture();
    let tool = PrWatchTool::new(f.db.clone());
    let host = f.host();
    let open = move |_: Option<&str>| Ok(host.clone());
    for n in 1..=MAX_OPEN as u64 {
        f.set(n, "OPEN", RUN);
        tool.create_with(
            vec![wp(n, "unknown")],
            60,
            None,
            &PublishConfig::default(),
            &open,
        )
        .await
        .unwrap();
    }
    assert_eq!(pr_watches::watching(&f.db).unwrap().len(), MAX_OPEN);
    f.set(99, "OPEN", RUN);
    let err = tool
        .create_with(
            vec![wp(99, "unknown")],
            60,
            None,
            &PublishConfig::default(),
            &open,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("at most"), "{err}");
    let all = tool.cancel(&json!({ "id": "all" })).unwrap();
    assert_eq!(all["cancelled"].as_array().unwrap().len(), MAX_OPEN);
}

#[test]
fn the_call_is_checked_before_anything_runs() {
    assert!(requested(&json!({})).is_err());
    assert!(requested(&json!({ "prs": [] })).is_err());
    assert!(requested(&json!({ "prs": ["not a pr"] })).is_err());
    let many: Vec<String> = (1..=11).map(|n| format!("{REPO}#{n}")).collect();
    assert!(requested(&json!({ "prs": many })).is_err());
    let two = requested(&json!({ "prs": [format!("{REPO}#1"), format!("https://example.com/{REPO}/pull/1"), format!("{REPO}#2")] })).unwrap();
    assert_eq!(two.len(), 2, "the same pull request twice is one");
    assert_eq!(minutes_of(&json!({})).unwrap(), DEFAULT_MINUTES);
    assert!(minutes_of(&json!({ "minutes": 0 })).is_err());
    assert!(minutes_of(&json!({ "minutes": MAX_MINUTES + 1 })).is_err());
    let tool = PrWatchTool::new(Arc::new(Database::open_memory().unwrap()));
    assert!(
        tool.requires_live_user_turn(),
        "an unattended turn starts none"
    );
}

// ----- reactive wakes -----

#[test]
fn a_failed_watch_wakes_its_chat_once_with_the_failing_checks_and_commit() {
    let mut f = fixture();
    f.owner = Some("th-1");
    f.set(7, "OPEN", &[("lint", "failed"), ("test", "passed")]);
    f.watch("w-aaaa-1", &[7], 1_000, 60);
    f.sweep(1_000 + POLL_SECS);
    let wakes = f.wakes();
    assert_eq!(wakes.len(), 1);
    let w = &wakes[0];
    assert_eq!(w.owner_thread.as_deref(), Some("th-1"));
    assert_eq!(w.pr(), "acme/widgets#7");
    assert_eq!(w.outcome, "failed");
    assert_eq!(w.sha, "abc");
    assert_eq!(w.checks, vec!["lint".to_string()]);
    assert_eq!(w.attempt, 0);
}

#[test]
fn the_same_failure_on_the_same_commit_never_wakes_twice() {
    let mut f = fixture();
    f.owner = Some("th-1");
    f.set(7, "OPEN", &[("lint", "failed")]);
    f.watch("w-aaaa-1", &[7], 1_000, 60);
    f.sweep(1_000 + POLL_SECS);
    // A second watch of the same pull request settles on the same commit.
    f.watch("w-bbbb-2", &[7], 2_000, 60);
    f.sweep(2_000 + POLL_SECS);
    assert_eq!(f.wakes().len(), 1);
}

#[test]
fn an_early_red_wakes_for_the_failed_pull_request_and_the_later_finish_adds_nothing() {
    let mut f = fixture();
    f.owner = Some("th-1");
    f.set(7, "OPEN", &[("lint", "failed")]);
    f.set(8, "OPEN", &[("ci", "pending")]);
    f.watch("w-aaaa-1", &[7, 8], 1_000, 60);
    f.sweep(1_000 + POLL_SECS);
    assert_eq!(f.wakes().len(), 1);
    f.set(8, "OPEN", &[("ci", "passed")]);
    f.sweep(1_000 + 2 * POLL_SECS);
    assert_eq!(f.status("w-aaaa-1"), "red");
    assert!(f.wakes().is_empty(), "claimed already, and no new row");
}

#[test]
fn a_green_watch_wakes_its_chat_for_each_passed_pull_request() {
    let mut f = fixture();
    f.owner = Some("th-1");
    f.set(7, "OPEN", &[("ci", "pending")]);
    f.set(8, "OPEN", &[("ci", "pending")]);
    f.watch("w-aaaa-1", &[7, 8], 1_000, 60);
    f.sweep(1_000 + POLL_SECS);
    f.set(7, "OPEN", &[("ci", "passed")]);
    f.set(8, "OPEN", &[("ci", "passed")]);
    f.sweep(1_000 + 2 * POLL_SECS);
    let wakes = f.wakes();
    assert_eq!(wakes.len(), 2);
    assert!(wakes.iter().all(|w| w.outcome == "green"));
    let seven = wakes.iter().find(|w| w.number == 7).unwrap();
    assert_eq!(seven.others, vec!["acme/widgets#8".to_string()]);
}

#[test]
fn a_watch_with_no_chat_wakes_nothing() {
    let f = fixture();
    f.set(7, "OPEN", &[("lint", "failed")]);
    f.watch("w-aaaa-1", &[7], 1_000, 60);
    f.sweep(1_000 + POLL_SECS);
    assert!(f.wakes().is_empty());
}
