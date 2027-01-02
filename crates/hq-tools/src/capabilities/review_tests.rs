//! Every call, offer and date here is made up.

use hq_db::Database;
use hq_db::adoption::OWNER_AGENT;
use rusqlite::params;

use super::*;
use crate::capabilities::{Install, catalog, resolve};

const NOW: i64 = 1_800_000_000;

const FULL: Install = Install {
    model: true,
    ocr: true,
    email: true,
    helpers: true,
};

fn call(c: &Connection, tool: &str, day_ago: i64, operation: Option<&str>) {
    row(c, OWNER_AGENT, tool, day_ago, operation, None);
}

fn failed(c: &Connection, tool: &str, class: &str) {
    row(c, OWNER_AGENT, tool, 1, None, Some(class));
}

fn row(
    c: &Connection,
    agent: &str,
    tool: &str,
    day_ago: i64,
    operation: Option<&str>,
    error_class: Option<&str>,
) {
    c.execute(
        "INSERT INTO tool_usage
            (tool_name, agent_name, session_id, timestamp, success, operation, error_class)
         VALUES (?1, ?2, 's', ?3, ?4, ?5, ?6)",
        params![
            tool,
            agent,
            NOW - day_ago * DAY_SECS,
            error_class.is_none(),
            operation,
            error_class
        ],
    )
    .unwrap();
}

fn run(install: Install, seed: impl FnOnce(&Connection)) -> Review {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        seed(c);
        let offers = resolve(catalog(), &install, &|_: &str| true, &[]);
        review(c, NOW, &offers)
    })
    .unwrap()
}

fn item<'a>(r: &'a Review, id: &str) -> &'a Item {
    r.items.iter().find(|i| i.id == id).unwrap()
}

fn got(r: &Review, id: &str) -> (State, Option<Blocker>) {
    let i = item(r, id);
    (i.state, i.blocker)
}

#[test]
fn use_is_counted_by_days_and_only_for_the_owner() {
    let r = run(FULL, |c| {
        call(c, "web_search", 1, None);
        call(c, "web_search", 5, None);
        // Three calls on one day are one day of use.
        for _ in 0..3 {
            call(c, "task_create", 2, None);
        }
        row(c, "spark", "remind_create", 1, None, None);
        call(c, "vault_search", 45, None);
    });
    assert_eq!(got(&r, "look-up"), (State::Repeated, None));
    assert_eq!(
        got(&r, "track-todo"),
        (State::OneDay, Some(Blocker::Unknown))
    );
    assert_eq!(item(&r, "remind-me").state, State::NotTried);
    let old = item(&r, "find-notes");
    assert_eq!((old.state, old.used_before), (State::NotTried, true));
    assert_eq!(r.coverage.recorded_days, 30);
    assert_eq!((r.coverage.owner_calls, r.coverage.other_calls), (5, 1));
}

#[test]
fn a_try_that_got_nowhere_says_why() {
    let r = run(FULL, |c| {
        failed(c, "web_search", "timeout");
        failed(c, "remind_create", "refused");
        failed(c, "file_deliver", "unavailable");
        // Held for the owner: the call answered, and nothing was done.
        call(c, "host_run", 1, Some(NO_OUTCOME));
        // The only capability `pdf_form` serves, so a failure is its own.
        failed(c, "pdf_form", "error");
    });
    let blocked = |id: &str| got(&r, id);
    assert_eq!(
        blocked("look-up"),
        (State::Unsuccessful, Some(Blocker::Quality))
    );
    assert_eq!(
        blocked("remind-me"),
        (State::Unsuccessful, Some(Blocker::Boundary))
    );
    assert_eq!(
        blocked("share-file"),
        (State::Unsuccessful, Some(Blocker::Setup))
    );
    assert_eq!(
        blocked("run-on-computer"),
        (State::Unsuccessful, Some(Blocker::Boundary))
    );
    assert_eq!(
        blocked("fill-form"),
        (State::Unsuccessful, Some(Blocker::Quality))
    );
}

#[test]
fn a_shared_tool_or_an_old_record_is_not_blamed_on_one_capability() {
    let r = run(FULL, |c| {
        failed(c, "office_create", "error");
        call(c, "watcher", 3, None);
    });
    for id in [
        "make-spreadsheet",
        "write-document",
        "build-deck",
        "watch-for-it",
    ] {
        assert_eq!(
            got(&r, id),
            (State::Unclear, Some(Blocker::Unknown)),
            "{id}"
        );
    }
}

#[test]
fn an_untried_capability_says_what_is_in_the_way() {
    let r = run(Install { ocr: false, ..FULL }, |c| {
        hq_db::offers::record_shown(c, "m1", "dated_todo", NOW - DAY_SECS).unwrap();
        c.execute(
            "INSERT INTO offer_type_memory (offer, never) VALUES ('look-up', 1)",
            [],
        )
        .unwrap();
    });
    assert_eq!(
        got(&r, "read-photo"),
        (State::Unavailable, Some(Blocker::Setup))
    );
    let offered = item(&r, "track-todo");
    assert_eq!(offered.blocker, Some(Blocker::Boundary));
    assert_eq!(offered.note.as_deref(), Some("offered 1 time, not taken"));
    assert_eq!(
        got(&r, "look-up"),
        (State::NotTried, Some(Blocker::Boundary))
    );
    // Past the model's eight lines and with no offer of its own: nothing brings it up.
    assert_eq!(
        got(&r, "build-deck"),
        (State::NotTried, Some(Blocker::Discoverability))
    );
    assert_eq!(
        got(&r, "remind-me"),
        (State::NotTried, Some(Blocker::Unknown))
    );
    // Saving a note is left unoffered on purpose, which is not a fault in finding it.
    assert_eq!(
        got(&r, "save-note"),
        (State::NotTried, Some(Blocker::Unknown))
    );
}

#[test]
fn with_no_records_everything_is_untried_and_the_coverage_says_so() {
    let r = run(FULL, |_| {});
    assert_eq!(r.coverage, CallCoverage::default());
    assert_eq!(r.items.len(), catalog().len());
    assert!(r.items.iter().all(|i| i.state == State::NotTried));
}
