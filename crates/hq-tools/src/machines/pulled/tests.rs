use super::*;
use crate::machines::Reading;

const NOW: i64 = 1_800_000_000;

fn report(extra: &str) -> Vec<u8> {
    format!(
        r#"{{"schema":1,"platform":"android","taken_at":{NOW},"power":{{"battery_percent":64,"on_charger":false,"health":"good"}},"measured_by":"self"{extra}}}"#
    )
    .into_bytes()
}

#[test]
fn a_devices_name_becomes_a_plain_id_with_a_prefix() {
    assert_eq!(machine_id("Note 10+", "android"), "phone-note-10");
    assert_eq!(machine_id("  ", "android"), "phone-device");
    assert_eq!(machine_id("Build Box", "linux"), "peer-build-box");
    assert!(machine_id(&"x".repeat(200), "android").len() <= 46);
}

#[test]
fn a_pulled_report_is_kept_as_the_readers_own_and_said_to_be_from_the_bridge() {
    let db = Database::open_memory().unwrap();
    let id = record(&db, "Note 10+", &report(""), NOW).unwrap();
    assert_eq!(id, "phone-note-10");
    let m = machines::get(&db, &id).unwrap().unwrap();
    assert_eq!(m.kind, "phone");
    assert!(
        is_pulled(&m),
        "the sender said `self`, the reader says `bridge`"
    );
    assert_eq!(m.name, "Note 10+");
}

#[test]
fn a_report_from_the_future_is_dated_when_it_arrived_and_junk_is_refused() {
    let db = Database::open_memory().unwrap();
    let later = format!(r#","taken_at":{}"#, NOW + 99_999);
    let body = String::from_utf8(report(""))
        .unwrap()
        .replace(&format!(r#""taken_at":{NOW}"#), &later[1..]);
    let id = record(&db, "Note", body.as_bytes(), NOW).unwrap();
    assert!(machines::get(&db, &id).unwrap().unwrap().facts_at.unwrap() <= NOW);
    assert!(record(&db, "Note", b"[1,2]", NOW).is_err());
    assert!(record(&db, "Note", b"nope", NOW).is_err());
    assert!(record(&db, "Note", &vec![b' '; MAX_REPORT_BYTES + 1], NOW).is_err());
}

#[test]
fn a_silent_device_keeps_its_last_facts_and_one_that_never_answered_gets_no_row() {
    let db = Database::open_memory().unwrap();
    assert!(!silent(&db, "Ghost", NOW));
    assert!(machines::list(&db).unwrap().is_empty());
    let id = record(&db, "Note 10+", &report(""), NOW).unwrap();
    assert!(silent(&db, "Note 10+", NOW + 600));
    let m = machines::get(&db, &id).unwrap().unwrap();
    assert!(m.facts.is_some() && !m.reachable());
    let _ = Reading::Silent;
}
