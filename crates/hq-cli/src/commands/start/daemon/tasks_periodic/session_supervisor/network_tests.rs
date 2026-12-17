//! A helper whose connection dropped is held, retried as the link stays up, and parked after the
//! cap: never finished, never reviewed, never told to the owner as done.

use super::failover_tests::{host, seed_failing};
use super::tests::{TEST_HOST_BUDGET, task_state};
use super::*;
use hq_tools::agent_host::scripted::ScriptedHost;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

const DROPPED: &str = "API Error: Unable to connect to API (ECONNRESET)";

/// A link the test drives: whether the provider answers, and how many seconds have passed.
struct Net {
    up: Arc<AtomicBool>,
    skew: Arc<AtomicI64>,
    /// One link for the whole test, as the daemon keeps one across sweeps.
    link: network::Link,
}

impl Net {
    fn new(up: bool) -> Net {
        let (flag, skew) = (Arc::new(AtomicBool::new(up)), Arc::new(AtomicI64::new(0)));
        let (probe_flag, clock_skew) = (flag.clone(), skew.clone());
        let link = network::Link::scripted(
            Arc::new(move |_| probe_flag.load(Ordering::SeqCst)),
            Arc::new(move || chrono::Utc::now().timestamp() + clock_skew.load(Ordering::SeqCst)),
        );
        Net {
            up: flag,
            skew,
            link,
        }
    }

    fn link(&self) -> network::Link {
        self.link.clone()
    }

    fn later(&self, secs: i64) {
        self.skew.fetch_add(secs, Ordering::SeqCst);
    }
}

async fn sweep(db: &Database, host: &ScriptedHost, net: &Net) {
    let host = host.clone();
    let resolve: HostResolver = Arc::new(move |_| Ok(Arc::new(host.clone()) as Host));
    let mut sweep = Sweep::within(TEST_HOST_BUDGET);
    sweep.link = net.link();
    supervise(db, None, resolve, sweep).await.unwrap();
}

fn kinds(db: &Database, id: &str) -> Vec<String> {
    let id = id.to_string();
    db.with_conn(move |c| registry::list_events(c, &id, 500))
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

fn count(kinds: &[String], kind: &str) -> usize {
    kinds.iter().filter(|k| *k == kind).count()
}

fn prompts_typed(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("calls.log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("agent prompt"))
        .count()
}

fn items_like(db: &Database, pattern: &str) -> i64 {
    let pattern = pattern.to_string();
    db.with_conn(move |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM value_items WHERE dedup_key LIKE ?1",
            [pattern],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn wake_of(db: &Database, id: &str) -> Option<String> {
    let id = id.to_string();
    db.with_conn(move |c| registry::get(c, &id))
        .unwrap()
        .unwrap()
        .pm_wake
}

#[tokio::test]
async fn a_dropped_connection_at_a_quiet_prompt_is_held_not_finished() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-net-a");
    let host = host(tmp.path(), "hs-net-a", "done", DROPPED, 2);
    let net = Net::new(false);

    sweep(&db, &host, &net).await;

    let ev = kinds(&db, "hs-net-a");
    assert_eq!(count(&ev, "net_hold"), 1, "{ev:?}");
    assert_eq!(count(&ev, "finished"), 0, "not a finished turn: {ev:?}");
    let (status, _) = task_state(&db, &task);
    assert_eq!(
        status,
        hq_db::tasks::STATUS_IN_PROGRESS,
        "never sent to review"
    );
    assert_eq!(
        wake_of(&db, "hs-net-a"),
        None,
        "the chat is not woken as finished"
    );
    assert_eq!(items_like(&db, "session-finished-%"), 0);
    assert_eq!(
        prompts_typed(tmp.path()),
        0,
        "the link is down, so nothing is typed"
    );

    // Held again on every sweep without repeating the hold or typing anything.
    sweep(&db, &host, &net).await;
    let ev = kinds(&db, "hs-net-a");
    assert_eq!(count(&ev, "net_hold"), 1, "{ev:?}");
    assert_eq!(prompts_typed(tmp.path()), 0);
}

#[tokio::test]
async fn the_helper_is_told_to_carry_on_only_after_the_link_stayed_up_and_not_again_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-net-b");
    let host = host(tmp.path(), "hs-net-b", "done", DROPPED, 2);
    let net = Net::new(true);

    // First sweep that sees the link up: it has not stayed up yet.
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 0);
    // Ten seconds later it has.
    net.later(10);
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 1, "told once");
    let ev = kinds(&db, "hs-net-b");
    assert_eq!(count(&ev, "net_retry"), 1, "{ev:?}");
    assert_eq!(count(&ev, "net_released"), 1);
    // The error is still the last thing on the screen: held again, and the second try waits its 30 s.
    net.later(10);
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 1, "too soon for a second try");
    net.later(60);
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 2);
}

#[tokio::test]
async fn a_link_that_goes_down_again_starts_the_wait_over() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-net-c");
    let host = host(tmp.path(), "hs-net-c", "done", DROPPED, 0);
    let net = Net::new(true);

    sweep(&db, &host, &net).await;
    net.later(4);
    net.up.store(false, Ordering::SeqCst);
    sweep(&db, &host, &net).await;
    net.up.store(true, Ordering::SeqCst);
    net.later(4);
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 0, "up for 0 s since the break");
    net.later(6);
    sweep(&db, &host, &net).await;
    assert_eq!(prompts_typed(tmp.path()), 1);
}

#[tokio::test]
async fn after_the_cap_the_task_is_blocked_the_owner_hears_once_and_nothing_more_is_typed() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-net-d");
    let host = host(tmp.path(), "hs-net-d", "done", DROPPED, 2);
    let net = Net::new(true);

    sweep(&db, &host, &net).await;
    for _ in 0..14 {
        net.later(600);
        sweep(&db, &host, &net).await;
    }

    assert_eq!(prompts_typed(tmp.path()), nd_cap(), "no loop past the cap");
    let ev = kinds(&db, "hs-net-d");
    assert_eq!(count(&ev, "net_parked"), 1, "{ev:?}");
    assert_eq!(items_like(&db, "session-network-parked-%"), 1, "one notice");
    assert_eq!(items_like(&db, "session-finished-%"), 0);
    let (status, _) = task_state(&db, &task);
    assert_eq!(status, hq_db::tasks::STATUS_BLOCKED);
}

fn nd_cap() -> usize {
    hq_tools::harness_session::network_drop::MAX_RETRIES
}

#[tokio::test]
async fn a_helper_that_recovers_by_itself_is_released_and_finishes_normally() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-net-e");
    let net = Net::new(false);
    let dropped = host(tmp.path(), "hs-net-e", "done", DROPPED, 2);
    sweep(&db, &dropped, &net).await;
    assert_eq!(count(&kinds(&db, "hs-net-e"), "net_hold"), 1);

    // It carried on by itself: a new turn, no error on the screen.
    let fine = host(tmp.path(), "hs-net-e", "done", "All done. Tests pass.", 2);
    sweep(&db, &fine, &net).await;
    let ev = kinds(&db, "hs-net-e");
    assert_eq!(count(&ev, "net_released"), 1, "{ev:?}");
    assert_eq!(
        count(&ev, "finished"),
        1,
        "now it is a finished turn: {ev:?}"
    );
}

#[tokio::test]
async fn a_helper_that_said_done_is_not_held_for_noise_after_it() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-net-f");
    db.with_conn(|c| registry::record_event(c, "hs-net-f", "report_done", "helper", None))
        .unwrap();
    let host = host(tmp.path(), "hs-net-f", "done", DROPPED, 2);
    sweep(&db, &host, &Net::new(false)).await;
    let ev = kinds(&db, "hs-net-f");
    assert_eq!(count(&ev, "net_hold"), 0, "{ev:?}");
    assert_eq!(count(&ev, "finished"), 1);
}

#[tokio::test]
async fn a_clean_exit_after_a_drop_is_held_and_never_reaches_the_task_chat_or_pipeline() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    let task = seed_failing(&db, "hs-net-g");
    let host = host(tmp.path(), "hs-net-g", "exited", DROPPED, 0);
    let net = Net::new(false);

    sweep(&db, &host, &net).await;

    let ev = kinds(&db, "hs-net-g");
    assert_eq!(count(&ev, "net_hold"), 1, "{ev:?}");
    // The pipeline reviews on the chat's `exited` wake; none is set.
    assert_eq!(wake_of(&db, "hs-net-g"), None);
    assert_eq!(items_like(&db, "session-exit-%"), 0);
    let (status, _) = task_state(&db, &task);
    assert_eq!(
        status,
        hq_db::tasks::STATUS_IN_PROGRESS,
        "not blocked or reviewed yet"
    );

    // The retries are used up and it is still down: parked, not completed.
    for n in 0..6 {
        db.with_conn(move |c| {
            registry::record_event(
                c,
                "hs-net-g",
                "net_retry",
                "supervisor",
                Some(&format!("{{\"n\":{n}}}")),
            )
        })
        .unwrap();
    }
    sweep(&db, &host, &net).await;
    assert_eq!(count(&kinds(&db, "hs-net-g"), "net_parked"), 1);
    assert_eq!(items_like(&db, "session-network-parked-%"), 1);
    assert_eq!(items_like(&db, "session-exit-%"), 0);
    let (status, _) = task_state(&db, &task);
    assert_eq!(status, hq_db::tasks::STATUS_BLOCKED);
}

#[tokio::test]
async fn an_exit_that_is_not_a_dropped_connection_is_handled_as_before() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open_memory().unwrap();
    seed_failing(&db, "hs-net-h");
    let host = host(
        tmp.path(),
        "hs-net-h",
        "exited",
        "FAIL tests: ECONNREFUSED 127.0.0.1:5432",
        0,
    );
    sweep(&db, &host, &Net::new(true)).await;
    let ev = kinds(&db, "hs-net-h");
    assert_eq!(count(&ev, "net_hold"), 0, "{ev:?}");
    assert_eq!(wake_of(&db, "hs-net-h").as_deref(), Some("exited"));
}
