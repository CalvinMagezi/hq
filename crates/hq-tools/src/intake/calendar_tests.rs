use std::sync::Mutex;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hq_core::config::IntakeAccount;
use hq_db::{Database, calendar as store, owner_prefs};
use serde_json::{Value, json};

use super::calendar::pull;
use super::gws::{Gws, Output};

fn account(label: &str) -> IntakeAccount {
    IntakeAccount {
        label: label.into(),
        host: None,
        config_dir: None,
    }
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// Answers each call with the events that overlap the asked window, as the Calendar API does.
/// Windows longer than `cut_over_days` come back cut.
struct Fake {
    events: Mutex<Vec<Value>>,
    cut_over_days: i64,
    broken: Option<&'static str>,
    calls: Mutex<usize>,
}

impl Fake {
    fn new(events: Vec<Value>) -> Self {
        Self {
            events: Mutex::new(events),
            cut_over_days: 1000,
            broken: None,
            calls: Mutex::new(0),
        }
    }
}

#[async_trait]
impl Gws for Fake {
    async fn export(&self, _: &IntakeAccount, _: &str) -> Result<String> {
        bail!("no documents here")
    }

    async fn run(&self, account: &IntakeAccount, args: &[String]) -> Result<Output> {
        *self.calls.lock().unwrap() += 1;
        if self.broken == Some(account.label.as_str()) {
            bail!("gws failed (exit 1): no credentials");
        }
        for word in args {
            assert!(!hq_core::redact::looks_like_credential(word), "{word}");
        }
        let params: Value = serde_json::from_str(args.last().unwrap()).unwrap();
        let from = at(params["timeMin"].as_str().unwrap());
        let to = at(params["timeMax"].as_str().unwrap());
        if (to - from).num_days() > self.cut_over_days {
            return Ok(Output {
                stdout: "{\"items\": [{\"id\"".into(),
                truncated: true,
            });
        }
        let items: Vec<Value> = self
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                let start = e["start"]["dateTime"].as_str().map(at);
                start.is_none_or(|s| s >= from && s < to)
            })
            .cloned()
            .collect();
        Ok(Output {
            stdout: json!({"items": items}).to_string(),
            truncated: false,
        })
    }
}

fn meeting(id: &str, title: &str, start: &str) -> Value {
    let end = (at(start) + chrono::Duration::hours(1)).to_rfc3339();
    json!({
        "id": id,
        "status": "confirmed",
        "summary": title,
        "start": {"dateTime": start},
        "end": {"dateTime": end},
        "attendees": [
            {"email": "ada@example.com", "displayName": "Ada"},
            {"email": "sam@example.com", "self": true, "responseStatus": "accepted"},
            {"email": "room@example.com", "displayName": "Big room", "resource": true},
        ],
    })
}

fn database() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("vault.db")).unwrap();
    owner_prefs::set(&db, owner_prefs::OWNER_TIMEZONE, "Africa/Kampala").unwrap();
    (dir, db)
}

fn held(db: &Database) -> Vec<(String, String, i64)> {
    db.with_conn(|c| store::between(c, 0, i64::MAX))
        .unwrap()
        .into_iter()
        .map(|e| (e.account, e.event_id, e.starts_at))
        .collect()
}

#[tokio::test]
async fn a_moved_event_is_updated_in_place_and_a_cancelled_one_goes() {
    let (_dir, db) = database();
    let now = at("2026-12-22T06:00:00Z");
    let fake = Fake::new(vec![
        meeting("a", "Weekly sync", "2026-12-22T09:00:00+03:00"),
        meeting("b", "Review", "2026-12-23T10:00:00+03:00"),
    ]);
    let first = pull(&db, &fake, &[account("work")], now).await.unwrap();
    assert_eq!((first.events, first.removed), (2, 0));
    let stored = db.with_conn(|c| store::between(c, 0, i64::MAX)).unwrap();
    assert_eq!(
        stored[0].attendees,
        ["Ada", "sam"],
        "names, no addresses or rooms"
    );

    *fake.events.lock().unwrap() = vec![meeting("a", "Weekly sync", "2026-12-24T09:00:00+03:00")];
    let second = pull(&db, &fake, &[account("work")], now).await.unwrap();
    assert_eq!((second.events, second.removed), (1, 1));
    assert_eq!(
        held(&db),
        [(
            "work".into(),
            "a".into(),
            at("2026-12-24T09:00:00+03:00").timestamp()
        )]
    );
}

#[tokio::test]
async fn an_answer_too_long_for_the_computer_is_read_in_halves() {
    let (_dir, db) = database();
    let mut fake = Fake::new(vec![
        meeting("a", "Early", "2026-12-22T09:00:00+03:00"),
        meeting("b", "Late", "2027-01-02T09:00:00+03:00"),
    ]);
    fake.cut_over_days = 5;
    let got = pull(&db, &fake, &[account("work")], at("2026-12-22T06:00:00Z"))
        .await
        .unwrap();
    assert_eq!(got.events, 2);
    assert!(*fake.calls.lock().unwrap() > 1);
}

#[tokio::test]
async fn declined_and_cancelled_events_are_left_out_and_one_bad_account_keeps_its_events() {
    let (_dir, db) = database();
    let now = at("2026-12-22T06:00:00Z");
    let mut declined = meeting("d", "No thanks", "2026-12-22T11:00:00+03:00");
    declined["attendees"][1]["responseStatus"] = json!("declined");
    let mut cancelled = meeting("c", "Off", "2026-12-22T12:00:00+03:00");
    cancelled["status"] = json!("cancelled");
    let all_day = json!({
        "id": "h", "summary": "Holiday",
        "start": {"date": "2026-12-25"}, "end": {"date": "2026-12-26"},
    });
    let mut fake = Fake::new(vec![declined, cancelled, all_day]);
    let got = pull(&db, &fake, &[account("work")], now).await.unwrap();
    assert_eq!(got.events, 1);
    let holiday = &db.with_conn(|c| store::between(c, 0, i64::MAX)).unwrap()[0];
    assert!(holiday.all_day);
    assert_eq!(holiday.starts_at, at("2026-12-24T21:00:00Z").timestamp());

    fake.broken = Some("work");
    let again = pull(&db, &fake, &[account("work")], now).await.unwrap();
    assert_eq!(again.failed.len(), 1);
    assert_eq!(held(&db).len(), 1);
}

#[tokio::test]
async fn todays_meetings_are_listed_once_with_the_last_note_of_the_same_title() {
    let (dir, db) = database();
    let notes = dir.path().join("Notebooks/Meetings");
    std::fs::create_dir_all(&notes).unwrap();
    for name in [
        "2026-12-08 - Weekly sync.md",
        "2026-12-15 - Weekly Sync.md",
        "2026-12-22 - Weekly sync.md",
    ] {
        std::fs::write(notes.join(name), "x").unwrap();
    }
    let fake = Fake::new(vec![
        meeting("a", "Weekly sync", "2026-12-22T09:00:00+03:00"),
        meeting("b", "New thing", "2026-12-22T14:00:00+03:00"),
        meeting("c", "Tomorrow", "2026-12-23T09:00:00+03:00"),
    ]);
    let accounts = [account("work"), account("personal")];
    pull(&db, &fake, &accounts, at("2026-12-22T03:00:00Z"))
        .await
        .unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let listed = super::calendar::meetings_on(&db, dir.path(), today).unwrap();
    let shown: Vec<(&str, &str)> = listed
        .iter()
        .map(|m| (m.at.as_str(), m.title.as_str()))
        .collect();
    assert_eq!(shown, [("09:00", "Weekly sync"), ("14:00", "New thing")]);
    assert_eq!(
        listed[0].last_notes,
        Some((
            "Notebooks/Meetings/2026-12-15 - Weekly Sync.md".into(),
            "15 Dec".into()
        ))
    );
    assert_eq!(listed[1].last_notes, None);
}
