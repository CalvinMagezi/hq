//! The "New meeting" note. The events here are invented.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use hq_db::calendar::{self, Event};
use hq_db::{Database, owner_prefs};
use hq_vault::VaultClient;

use super::new_meeting::{NewMeeting, new_meeting};

struct Env {
    dir: tempfile::TempDir,
    db: Arc<Database>,
    vault: VaultClient,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("_data").join("vault.db")).unwrap());
    owner_prefs::set(&db, owner_prefs::OWNER_TIMEZONE, "Africa/Kampala").unwrap();
    let vault = VaultClient::new(dir.path().to_path_buf()).unwrap();
    Env { dir, db, vault }
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn event(id: &str, title: &str, from: &str, to: &str) -> Event {
    Event {
        account: "work".into(),
        event_id: id.into(),
        series_id: String::new(),
        title: title.into(),
        starts_at: at(from).timestamp(),
        ends_at: at(to).timestamp(),
        all_day: false,
        attendees: vec!["Ada Byron".into()],
        link: String::new(),
    }
}

fn calendar_has(env: &Env, events: &[Event]) {
    env.db
        .with_conn(|c| calendar::replace_window(c, "work", 0, i64::MAX, events, false, 1))
        .unwrap();
}

fn press(env: &Env, when: &str) -> NewMeeting {
    new_meeting(&env.db, &env.vault, at(when)).unwrap()
}

fn read(env: &Env, path: &str) -> String {
    std::fs::read_to_string(env.dir.path().join(path)).unwrap()
}

#[test]
fn the_note_is_filled_from_the_meeting_on_now_and_made_once() {
    let env = env();
    calendar_has(
        &env,
        &[
            event(
                "a",
                "Morning standup",
                "2026-12-11T06:00:00Z",
                "2026-12-11T09:00:00Z",
            ),
            event(
                "b",
                "Pilot: review",
                "2026-12-11T08:00:00Z",
                "2026-12-11T09:00:00Z",
            ),
            event("c", "Later", "2026-12-11T12:00:00Z", "2026-12-11T13:00:00Z"),
        ],
    );
    // Ten minutes before the second one starts it is already the one meant.
    let made = press(&env, "2026-12-11T07:50:00Z");
    assert_eq!(made.path, "Notebooks/Meetings/2026-12-11 - Pilot review.md");
    assert!(made.created && made.from_event);
    let note = read(&env, &made.path);
    for part in [
        "type: meeting",
        "started_by: owner",
        "event_id: b",
        "Ada Byron",
        "## Agenda",
        "## Notes",
        "## Decisions",
        "## Actions",
    ] {
        assert!(note.contains(part), "{part}: {note}");
    }

    std::fs::write(env.dir.path().join(&made.path), format!("{note}my words\n")).unwrap();
    let again = press(&env, "2026-12-11T08:30:00Z");
    assert_eq!((again.path, again.created), (made.path.clone(), false));
    assert!(read(&env, &made.path).contains("my words"));
}

#[test]
fn with_nothing_on_the_note_is_named_by_the_time() {
    let env = env();
    calendar_has(
        &env,
        &[event(
            "c",
            "Later",
            "2026-12-11T12:00:00Z",
            "2026-12-11T13:00:00Z",
        )],
    );
    let made = press(&env, "2026-12-11T07:05:00Z");
    assert_eq!(
        made.path,
        "Notebooks/Meetings/2026-12-11 - Meeting 10.05.md"
    );
    assert!(made.created && !made.from_event);
    assert!(!read(&env, &made.path).contains("event_id"));
}

#[test]
fn a_money_meeting_is_kept_with_the_money_notes() {
    let env = env();
    calendar_has(
        &env,
        &[event(
            "m",
            "Loan repayment",
            "2026-12-11T07:00:00Z",
            "2026-12-11T08:00:00Z",
        )],
    );
    let made = press(&env, "2026-12-11T07:05:00Z");
    assert!(
        made.path.starts_with("Notebooks/Finances/Meetings/"),
        "{}",
        made.path
    );
}
