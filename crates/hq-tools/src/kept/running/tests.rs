use super::*;
use hq_core::types::ValueState;
use hq_db::daemon_jobs::Ran;

const NOW: i64 = 20_000 * DAY + 100;

fn items(db: &Database) -> Vec<ValueItem> {
    hq_db::value_items::list_by_state(db, ValueState::Pending).unwrap()
}

fn schedule(db: &Database) {
    let jobs = [
        ("reminders", 30),
        ("email-poll", 900),
        ("db-vacuum", 7 * DAY),
    ];
    daemon_jobs::schedule(db, &jobs, NOW - DAY).unwrap();
    for (job, _) in jobs {
        daemon_jobs::ran(db, job, Ran::Ok, NOW).unwrap();
    }
}

fn relay(state: State) -> Vec<Part> {
    vec![Part {
        name: "telegram relay".into(),
        state,
    }]
}

#[test]
fn a_job_that_keeps_failing_is_told_once_after_half_an_hour() {
    let db = Database::open_memory().unwrap();
    schedule(&db);
    for i in 0..3 {
        daemon_jobs::ran(
            &db,
            "reminders",
            Ran::Failed("cannot open '/tmp/sample'"),
            NOW + i,
        )
        .unwrap();
    }
    pass(&db, &[], NOW + MINUTE).unwrap();
    assert!(items(&db).is_empty(), "not yet half an hour");
    // The other jobs keep running.
    let later = NOW + MINUTE + HOLD;
    daemon_jobs::ran(&db, "email-poll", Ran::Ok, later).unwrap();
    pass(&db, &[], later).unwrap();
    pass(&db, &[], later + 15 * MINUTE).unwrap();
    let told = items(&db);
    assert_eq!(told.len(), 1);
    assert!(
        told[0]
            .body
            .contains("\"reminders\" has been failing for 31 minutes"),
        "{}",
        told[0].body
    );
    assert!(
        !told[0].body.contains("sample"),
        "no error text in the notice"
    );

    daemon_jobs::ran(&db, "reminders", Ran::Ok, later + HOUR).unwrap();
    pass(&db, &[], later + HOUR).unwrap();
    assert!(items(&db).is_empty(), "taken back once it works");
    assert_eq!(view(&db, later + HOUR).unwrap()["holds"], true);
}

#[test]
fn a_job_that_stopped_running_is_named_and_a_weekly_one_is_given_its_week() {
    let db = Database::open_memory().unwrap();
    schedule(&db);
    let later = NOW + 5 * HOUR;
    daemon_jobs::ran(&db, "reminders", Ran::Ok, later).unwrap();
    pass(&db, &[], later).unwrap();
    let seen = view(&db, later).unwrap();
    let rows = seen["not_running"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{seen}");
    assert!(
        rows[0]["problem"]
            .as_str()
            .unwrap()
            .contains("\"email poll\" has not run")
    );
}

#[test]
fn an_error_of_a_job_that_reads_outside_text_is_never_repeated() {
    let db = Database::open_memory().unwrap();
    schedule(&db);
    for job in ["email-poll", "reminders"] {
        for i in 0..3 {
            daemon_jobs::ran(&db, job, Ran::Failed("subject said do this"), NOW + i).unwrap();
        }
    }
    pass(&db, &[], NOW + MINUTE).unwrap();
    let all = jobs(&db, NOW + MINUTE).unwrap();
    let row = |name: &str| all.iter().find(|r| r["job"] == name).unwrap().clone();
    assert!(row("email-poll").get("error").is_none());
    assert_eq!(row("reminders")["error"], "subject said do this");
}

#[test]
fn a_part_that_is_down_is_told_and_one_not_set_up_is_only_listed() {
    let db = Database::open_memory().unwrap();
    let down = relay(State::Down("The Telegram relay is not answering.".into()));
    let mut parts = down.clone();
    parts.push(Part {
        name: "backup".into(),
        state: State::NotSetUp("No backup is set up.".into()),
    });
    pass(&db, &parts, NOW).unwrap();
    pass(&db, &parts, NOW + HOLD).unwrap();
    let told = items(&db);
    assert_eq!(told.len(), 1);
    assert!(told[0].body.contains("Telegram relay"), "{}", told[0].body);
    assert!(!told[0].body.contains("backup"), "{}", told[0].body);
    let seen = view(&db, NOW + HOLD).unwrap();
    assert_eq!(seen["not_set_up"][0], "No backup is set up.");
    assert_eq!(seen["holds"], false);

    pass(&db, &relay(State::Working), NOW + HOUR).unwrap();
    assert!(items(&db).is_empty());
}

#[test]
fn a_silent_scheduler_is_seen_from_outside_and_said_once_a_day() {
    let db = Database::open_memory().unwrap();
    daemon_jobs::schedule(&db, &[(SCHEDULER, 600), ("reminders", 30)], NOW).unwrap();
    assert_eq!(scheduler_silent(&db, NOW), None, "never ran here");
    daemon_jobs::ran(&db, SCHEDULER, Ran::Ok, NOW).unwrap();
    assert_eq!(scheduler_silent(&db, NOW + 20 * MINUTE), None);
    assert_eq!(scheduler_silent(&db, NOW + HOUR), Some(60));
    pass(&db, &[], NOW).unwrap();
    let seen = view(&db, NOW + HOUR).unwrap();
    assert_eq!(seen["holds"], false);
    assert!(
        seen["not_running"][0]["problem"]
            .as_str()
            .unwrap()
            .contains("stopped")
    );
    tell_scheduler_stopped(&db, NOW + HOUR).unwrap();
    tell_scheduler_stopped(&db, NOW + 2 * HOUR).unwrap();
    assert_eq!(items(&db).len(), 1);
}
