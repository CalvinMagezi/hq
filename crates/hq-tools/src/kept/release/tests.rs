use super::*;
use hq_core::types::ValueState;
use hq_db::tool_usage::{ORIGIN_NATIVE_CHAT, ToolCallRecord, record_call};

const NOW: i64 = 1_800_000_000;

fn db() -> Database {
    Database::open_memory().unwrap()
}

fn items(db: &Database) -> Vec<ValueItem> {
    hq_db::value_items::list_by_state(db, ValueState::Pending)
        .unwrap()
        .into_iter()
        .filter(|i| i.source_task == SELF_WATCH_SOURCE)
        .collect()
}

fn web_error(what: &str, place: &str) -> Report {
    Report {
        kind: "web_error".into(),
        what: what.into(),
        place: place.into(),
        screen: "/chat".into(),
    }
}

fn route(db: &Database, at: i64, calls: i64, each_ms: i64, failed: i64) {
    self_watch::add_route_times(
        db,
        at,
        "/api/tasks",
        &RouteTotals {
            calls,
            total_ms: calls * each_ms,
            requests: calls,
            failed,
        },
    )
    .unwrap();
}

fn tool(db: &Database, at: i64, calls: usize, failed: usize) {
    db.with_conn(|c| {
        for i in 0..calls {
            record_call(
                c,
                &ToolCallRecord {
                    tool_name: "web",
                    agent_name: "hq",
                    session_id: "s",
                    origin: ORIGIN_NATIVE_CHAT,
                    success: i >= failed,
                    error_class: None,
                    duration_ms: 5,
                    result_bytes: 1,
                    error_msg: None,
                    operation: None,
                    at,
                },
            )?;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_panic_is_taken_from_the_file_and_told_once() {
    let db = db();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PANICS_FILE);
    assert_eq!(take_panics(&db, &path).unwrap(), 0);
    let at = NOW - 60;
    std::fs::write(
        &path,
        format!("{at}\tmain.7\tcrates/hq-web/src/a.rs:3\nnot a line\n"),
    )
    .unwrap();
    assert_eq!(take_panics(&db, &path).unwrap(), 1);
    assert!(!path.exists() && !path.with_extension("reading").exists());
    pass(&db, "main.7", NOW).unwrap();
    let told = items(&db);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].title, "Something in HQ got worse");
    assert!(told[0].is_device_only() && told[0].counts_against_nudge_budget());
    assert!(
        told[0]
            .body
            .contains("HQ hit a bug once: crates/hq-web/src/a.rs:3, first on main.7."),
        "{}",
        told[0].body
    );
    pass(&db, "main.7", NOW + HOUR).unwrap();
    assert_eq!(items(&db).len(), 1, "not said twice");
    let seen = view(&db, NOW + HOUR).unwrap();
    assert_eq!(seen["holds"], false);
    assert_eq!(seen["not_holding"][0]["place"], "crates/hq-web/src/a.rs:3");
}

#[test]
fn a_page_error_counts_from_the_third_time_across_builds_of_the_page() {
    let db = db();
    for (n, place) in ["index-Ab12Cd34.js:1:5", "index-Zz98Yy76.js:2:9"]
        .iter()
        .enumerate()
    {
        let what = "TypeError: cannot read 'name' of undefined";
        assert!(record(&db, &web_error(what, place), "main.7", NOW + n as i64).unwrap());
    }
    pass(&db, "main.7", NOW + 10).unwrap();
    assert!(items(&db).is_empty());
    record(
        &db,
        &web_error(
            "TypeError: cannot read 'title' of undefined",
            "index-Qq11Rr22.js:1:1",
        ),
        "main.8",
        NOW + 20,
    )
    .unwrap();
    pass(&db, "main.8", NOW + 30).unwrap();
    let body = &items(&db)[0].body;
    assert!(
        body.contains("A page failed 3 times: screen /chat, index.js, first on main.7."),
        "{body}"
    );
    assert!(
        !body.contains("undefined"),
        "the message stays out of the notice"
    );
    assert!(!record(&db, &web_error("", "a.js"), "main.8", NOW).unwrap());
    let other = Report {
        kind: "note".into(),
        ..web_error("x", "a.js")
    };
    assert!(!record(&db, &other, "main.8", NOW).unwrap());
}

#[test]
fn a_bug_is_fixed_after_two_quiet_days_one_of_them_on_a_newer_build() {
    let db = db();
    let crash = Report {
        kind: "app_crash".into(),
        what: "IllegalStateException".into(),
        place: "ChatView.kt:88".into(),
        screen: String::new(),
    };
    record(&db, &crash, "main.7", NOW).unwrap();
    pass(&db, "main.7", NOW + 60).unwrap();
    assert_eq!(items(&db).len(), 1);
    // Quiet, but still the same build: not known to be fixed.
    pass(&db, "main.7", NOW + 3 * DAY).unwrap();
    assert_eq!(view(&db, NOW + 3 * DAY).unwrap()["holds"], false);
    pass(&db, "main.8", NOW + 3 * DAY + 60).unwrap();
    pass(&db, "main.8", NOW + 4 * DAY + 120).unwrap();
    assert_eq!(view(&db, NOW + 4 * DAY + 120).unwrap()["holds"], true);
    assert!(items(&db).is_empty(), "the notice leaves by itself");
    // It comes back: said again.
    record(&db, &crash, "main.8", NOW + 5 * DAY).unwrap();
    pass(&db, "main.8", NOW + 5 * DAY + 60).unwrap();
    assert_eq!(items(&db).len(), 1);
}

#[test]
fn a_phone_app_freeze_is_told_as_a_freeze() {
    let db = db();
    let freeze = Report {
        kind: "app_crash".into(),
        what: "App froze for over a second".into(),
        place: "ChatView.kt:88".into(),
        screen: String::new(),
    };
    record(&db, &freeze, "main.7", NOW).unwrap();
    pass(&db, "main.7", NOW + 60).unwrap();
    let body = &items(&db)[0].body;
    assert!(
        body.contains("The phone app froze once: ChatView.kt:88, first on main.7."),
        "{body}"
    );
}

#[test]
fn hq_stopping_on_the_phone_is_told_as_hq_and_not_the_app() {
    let db = db();
    let stop = Report {
        kind: "app_crash".into(),
        what: "HQ stopped".into(),
        place: "it ended while starting, code 137".into(),
        screen: String::new(),
    };
    record(&db, &stop, "main.7", NOW).unwrap();
    pass(&db, "main.7", NOW + 60).unwrap();
    let body = &items(&db)[0].body;
    assert!(
        body.contains(
            "HQ on the phone stopped by itself once: it ended while starting, code 137, first on main.7."
        ),
        "{body}"
    );
}

#[test]
fn a_route_twice_as_slow_as_the_week_before_is_told_and_the_old_speed_is_what_counts() {
    let db = db();
    route(&db, NOW - 3 * DAY, 100, 200, 0);
    route(&db, NOW - HOUR, 30, 900, 0);
    pass(&db, "main.7", NOW).unwrap();
    let body = &items(&db)[0].body;
    assert!(
        body.contains("/api/tasks now takes 0.9 s, it took 0.2 s the week before."),
        "{body}"
    );
    // A week later the slow days are the baseline, and it is still measured against the old one.
    route(&db, NOW + 9 * DAY - HOUR, 30, 850, 0);
    pass(&db, "main.7", NOW + 9 * DAY).unwrap();
    let seen = view(&db, NOW + 9 * DAY).unwrap();
    assert_eq!(seen["holds"], false, "{seen}");
    assert_eq!(seen["not_holding"][0]["for_hours"], 9 * 24);
    route(&db, NOW + 11 * DAY - HOUR, 30, 220, 0);
    pass(&db, "main.7", NOW + 11 * DAY).unwrap();
    assert_eq!(view(&db, NOW + 11 * DAY).unwrap()["holds"], true);
}

#[test]
fn small_numbers_and_small_changes_say_nothing() {
    let db = db();
    route(&db, NOW - 3 * DAY, 100, 50, 0);
    // Ten times as slow, but only 450 ms more; and too few reads besides.
    route(&db, NOW - HOUR, 5, 3000, 0);
    tool(&db, NOW - 3 * DAY, 20, 1);
    tool(&db, NOW - HOUR, 6, 6);
    pass(&db, "main.7", NOW).unwrap();
    assert_eq!(view(&db, NOW).unwrap()["holds"], true);
    assert!(items(&db).is_empty());
}

#[test]
fn a_route_or_tool_that_starts_failing_is_told_in_one_notice_and_no_second_the_same_day() {
    let db = db();
    route(&db, NOW - 3 * DAY, 100, 50, 1);
    route(&db, NOW - HOUR, 30, 50, 12);
    tool(&db, NOW - 3 * DAY, 20, 1);
    tool(&db, NOW - HOUR, 12, 9);
    pass(&db, "main.7", NOW).unwrap();
    let told = items(&db);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].title, "2 things in HQ got worse");
    assert!(
        told[0]
            .body
            .contains("/api/tasks fails 40% of the time, it was 1%."),
        "{}",
        told[0].body
    );
    assert!(
        told[0]
            .body
            .contains("The tool web fails 75% of the time, it was 5%.")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PANICS_FILE);
    std::fs::write(&path, format!("{NOW}\tmain.7\tb.rs:1\n")).unwrap();
    take_panics(&db, &path).unwrap();
    pass(&db, "main.7", NOW + HOUR).unwrap();
    assert_eq!(items(&db).len(), 1, "one notice a day");
    pass(&db, "main.7", NOW + DAY + HOUR).unwrap();
    assert!(!items(&db).is_empty());
    assert_eq!(
        items(&db)
            .iter()
            .filter(|i| i.body.contains("b.rs:1"))
            .count(),
        1,
        "the bug is said a day later"
    );
}

#[test]
fn a_failing_tool_says_why_and_a_refusal_is_not_a_failure() {
    let db = db();
    let call = |at: i64, failed_with: Option<(&str, &str)>| {
        db.with_conn(|c| {
            record_call(
                c,
                &ToolCallRecord {
                    tool_name: "brief",
                    agent_name: "hq",
                    session_id: "s",
                    origin: ORIGIN_NATIVE_CHAT,
                    success: failed_with.is_none(),
                    error_class: failed_with.map(|f| f.0),
                    duration_ms: 5,
                    result_bytes: 1,
                    error_msg: failed_with.map(|f| f.1),
                    operation: None,
                    at,
                },
            )
        })
        .unwrap();
    };
    for _ in 0..20 {
        call(NOW - 3 * DAY, None);
    }
    for _ in 0..6 {
        call(NOW - HOUR, None);
        call(NOW - HOUR, Some(("refused", "WRK-1 is held by builder")));
    }
    pass(&db, "main.7", NOW).unwrap();
    assert!(
        items(&db).is_empty(),
        "refusals alone are not a failing tool"
    );

    for _ in 0..12 {
        call(
            NOW - HOUR,
            Some(("error", "no such table: \"private words\"")),
        );
    }
    pass(&db, "main.7", NOW).unwrap();
    let view = view(&db, NOW).unwrap();
    assert_eq!(view["not_holding"][0]["error"], "no such table: <value>");
}

#[test]
fn quoted_words_never_reach_the_record() {
    for (said, kept) in [
        (
            "SyntaxError: Unexpected token 'S', \"Secret plan for the farm\" is not valid JSON",
            "SyntaxError: Unexpected token <value>, <value> is not valid JSON",
        ),
        (
            "Error: can't open `my note` now",
            "Error: can't open <value> now",
        ),
        (
            "Error: no such note \"half of a titl",
            "Error: no such note <value>",
        ),
    ] {
        assert_eq!(without_quoted(said), kept);
    }
}
