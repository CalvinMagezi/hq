use super::*;

const NOW: i64 = 1_000_000;
const HOUR: i64 = 60 * 60;

fn build(n: u64) -> Build {
    Build {
        version: format!("0.9.1-main.{n}"),
        git_sha: format!("{n:07}abcdef"),
    }
}

/// What a look does: records each answer, then checks the result from those same answers.
fn look(db: &Database, readings: &[(&str, Option<u64>)], own: u64, now: i64) -> Found {
    let readings: Vec<(String, Reading)> = readings
        .iter()
        .map(|(host, n)| {
            let reading = n.map_or(Reading::Silent, |n| Reading::Build(build(n)));
            crate::host_builds::record(db, host, &reading, now);
            (host.to_string(), reading)
        })
        .collect();
    pass(db, &readings, &build(own), now).unwrap()
}

fn open(db: &Database, source: &str) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT title FROM value_items WHERE source_task = ?1 AND state = 'pending' \
             ORDER BY title",
        )?;
        let rows = stmt.query_map([source], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

fn holds(db: &Database, now: i64) -> Value {
    view(db, now).unwrap()["holds"].clone()
}

#[test]
fn a_computer_behind_for_a_day_is_updated_and_after_three_the_owner_is_needed() {
    let db = Database::open_memory().unwrap();
    assert!(view(&db, NOW).is_none());
    let at = |now| look(&db, &[("kc-mac", Some(1000))], 1010, now);
    assert_eq!(at(NOW), Found::default());
    assert_eq!(holds(&db, NOW), json!(true));
    assert_eq!(at(NOW + 23 * HOUR), Found::default());
    let day = at(NOW + 24 * HOUR);
    assert!(day.update.contains("kc-mac") && day.stuck.is_empty());
    assert_eq!(holds(&db, NOW + 24 * HOUR), json!(false));
    let days = at(NOW + 72 * HOUR);
    assert!(days.stuck.contains("kc-mac"));
    // Current again, by the computer's own answer: the result holds and nothing is left.
    let after = look(&db, &[("kc-mac", Some(1010))], 1010, NOW + 73 * HOUR);
    assert_eq!(after, Found::default());
    assert_eq!(holds(&db, NOW + 73 * HOUR), json!(true));
}

#[test]
fn moving_to_another_old_build_starts_the_day_again_and_sleeping_does_not() {
    let db = Database::open_memory().unwrap();
    look(&db, &[("kc-nap", Some(1000))], 1010, NOW);
    // Asleep overnight: the clock on being behind is not reset by it.
    look(&db, &[("kc-nap", None)], 1010, NOW + 10 * HOUR);
    let woke = look(&db, &[("kc-nap", Some(1000))], 1010, NOW + 24 * HOUR);
    assert!(woke.update.contains("kc-nap"));
    let moved = look(&db, &[("kc-nap", Some(1005))], 1010, NOW + 25 * HOUR);
    assert!(moved.update.is_empty());
}

#[test]
fn the_newest_build_any_computer_runs_is_the_measure_and_this_device_is_watched_too() {
    let db = Database::open_memory().unwrap();
    let at = |now| look(&db, &[("kc-new", Some(1100))], 1000, now);
    at(NOW);
    assert!(open(&db, HOST_BEHIND_SOURCE).is_empty());
    assert_eq!(at(NOW + 72 * HOUR), Found::default());
    assert_eq!(
        open(&db, HOST_BEHIND_SOURCE),
        ["HQ on this device is out of date"]
    );
    look(&db, &[("kc-new", Some(1100))], 1100, NOW + 73 * HOUR);
    assert!(open(&db, HOST_BEHIND_SOURCE).is_empty());
}

#[test]
fn a_silent_computer_is_said_once_after_a_day_and_taken_back_when_it_answers() {
    let db = Database::open_memory().unwrap();
    look(&db, &[("kc-old", Some(1000))], 1000, NOW);
    look(&db, &[("kc-old", None)], 1000, NOW + 10 * HOUR);
    assert!(open(&db, HOST_SILENT_SOURCE).is_empty());
    assert_eq!(holds(&db, NOW + 10 * HOUR), json!(true));
    // A day after it last answered, not a day after the first silent look.
    look(&db, &[("kc-old", None)], 1000, NOW + 24 * HOUR);
    look(&db, &[("kc-old", None)], 1000, NOW + 25 * HOUR);
    assert_eq!(
        open(&db, HOST_SILENT_SOURCE),
        ["kc-old has not answered for a day"]
    );
    assert_eq!(holds(&db, NOW + 25 * HOUR), json!(false));
    look(&db, &[("kc-old", Some(1000))], 1000, NOW + 26 * HOUR);
    assert!(open(&db, HOST_SILENT_SOURCE).is_empty());
    assert_eq!(holds(&db, NOW + 26 * HOUR), json!(true));
}

#[test]
fn a_computer_that_was_removed_takes_its_item_with_it() {
    let db = Database::open_memory().unwrap();
    look(&db, &[("kc-gone", None)], 1000, NOW);
    look(&db, &[("kc-gone", None)], 1000, NOW + 25 * HOUR);
    assert_eq!(open(&db, HOST_SILENT_SOURCE).len(), 1);
    look(&db, &[], 1000, NOW + 26 * HOUR);
    assert!(open(&db, HOST_SILENT_SOURCE).is_empty());
    assert_eq!(holds(&db, NOW + 26 * HOUR), json!(true));
}

#[test]
fn an_old_check_claims_nothing() {
    let db = Database::open_memory().unwrap();
    look(&db, &[], 1000, NOW);
    assert_eq!(holds(&db, NOW + 2 * HOUR), Value::Null);
}
