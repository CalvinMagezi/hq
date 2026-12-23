use super::*;
use chrono::TimeZone;
use hq_core::ask::{Risk, quick};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, 4, 30, 0).unwrap()
}

#[test]
fn both_words_are_one_tap_cards() {
    let park = park_spec(4).unwrap();
    let night = night_spec(2).unwrap();
    assert_eq!(park.risk, Risk::R0);
    assert_eq!(night.risk, Risk::R1);
    for s in [&park, &night] {
        assert!(quick(&s.questions, s.risk).is_some(), "{}", s.title);
        assert!(s.questions[0].options[0].recommended);
        assert!(s.default_after.is_none());
    }
}

#[test]
fn a_key_round_trips_with_its_ids() {
    let k = key(NIGHT, "2026-12-17", &["INB-1".into(), "t_2".into()]);
    assert_eq!(
        parse_key(&k),
        Some((NIGHT, vec!["INB-1".to_string(), "t_2".to_string()]))
    );
    assert_eq!(
        parse_key(&key(PARK, "2026-12-17", &[])),
        Some((PARK, vec![]))
    );
    assert_eq!(parse_key("owner-approval:web:x:ask_owner:1"), None);
}

#[test]
fn a_card_is_raised_once_a_day_and_is_a_normal_ask() {
    let db = Database::open_memory().unwrap();
    let spec = park_spec(3).unwrap();
    let k = key(PARK, "2026-12-17", &[]);
    assert!(raise(&db, k.clone(), &spec, now(), Duration::hours(LIFE_HOURS)).unwrap());
    assert!(!raise(&db, k.clone(), &spec, now(), Duration::hours(LIFE_HOURS)).unwrap());
    let ask = owner_asks::get_by_key(&db, &k).unwrap().unwrap();
    assert_eq!(ask.scope, SCOPE);
    assert_eq!(ask.risk, "R0");
    let (row, parked) = db
        .with_conn(|c| owner_asks::view_by_item(c, ask.item_id.as_deref().unwrap()))
        .unwrap()
        .unwrap();
    assert!(!parked);
    assert_eq!(row.id, ask.id);
}

#[test]
fn only_the_right_slot_and_enough_work_raise_a_card() {
    let db = Database::open_memory().unwrap();
    let ids = vec!["INB-1".to_string()];
    raise_for(
        &db,
        Slot::Morning,
        "d1",
        hq_core::briefs::STALE_PARK_MIN - 1,
        &ids,
        now(),
    );
    raise_for(&db, Slot::Evening, "d1", 9, &[], now());
    raise_for(&db, Slot::Midday, "d1", 9, &ids, now());
    assert!(
        owner_asks::get_by_key(&db, &key(PARK, "d1", &[]))
            .unwrap()
            .is_none()
    );
    assert!(
        owner_asks::get_by_key(&db, &key(NIGHT, "d1", &ids))
            .unwrap()
            .is_none()
    );
    raise_for(&db, Slot::Morning, "d1", 3, &ids, now());
    raise_for(&db, Slot::Evening, "d1", 0, &ids, now());
    assert!(
        owner_asks::get_by_key(&db, &key(PARK, "d1", &[]))
            .unwrap()
            .is_some()
    );
    assert!(
        owner_asks::get_by_key(&db, &key(NIGHT, "d1", &ids))
            .unwrap()
            .is_some()
    );
}

#[test]
fn the_night_question_is_gone_by_morning() {
    let db = Database::open_memory().unwrap();
    hq_db::owner_prefs::set(&db, hq_db::owner_prefs::OWNER_TIMEZONE, "Africa/Kampala").unwrap();
    // 18:30 in Kampala: it stands until 05:00, when a start would be too late.
    let evening = Utc.with_ymd_and_hms(2026, 12, 17, 15, 30, 0).unwrap();
    let ids = vec!["INB-1".to_string()];
    raise_for(&db, Slot::Evening, "d1", 0, &ids, evening);
    let ask = owner_asks::get_by_key(&db, &key(NIGHT, "d1", &ids))
        .unwrap()
        .unwrap();
    let five = Utc.with_ymd_and_hms(2026, 12, 18, 2, 0, 0).unwrap();
    assert_eq!(ask.expires_at, five.timestamp());
    assert_eq!(ask.title, "Start 1 task for tonight?");
}
