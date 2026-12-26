use std::time::Duration;

use hq_db::value_items;
use serde_json::json;

use super::*;
use crate::lockbox::test_logins;

fn db() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("hq.db")).unwrap();
    (dir, db)
}

#[test]
fn the_tabs_looked_at_are_on_the_logins_site_in_front_first_and_not_a_helpers() {
    test_logins::install();
    let meta = logins::find("shop").unwrap();
    let tab = |id: i64, url: &str, active: bool, group: &str| json!({ "id": id, "url": url, "active": active, "group": group });
    let listed = |tabs: Vec<Value>| json!({ "tabs": tabs });
    let site = "https://shop.example.com/cart";

    let other = tab(1, "https://news.example.com/", true, "");
    let lookalike = tab(2, "https://shop.example.com.evil.example/", false, "");
    assert!(tabs_for(&meta, &listed(vec![other.clone(), lookalike])).is_empty());
    let back = tab(3, site, false, "");
    let front = tab(4, site, true, "");
    let helpers = tab(5, site, true, "HQ scout");
    assert_eq!(tabs_for(&meta, &listed(vec![other, back.clone()])), [3]);
    assert_eq!(tabs_for(&meta, &listed(vec![back.clone(), front])), [4, 3]);
    assert_eq!(tabs_for(&meta, &listed(vec![helpers.clone(), back])), [3]);
    assert!(tabs_for(&meta, &listed(vec![helpers])).is_empty());
}

#[test]
fn a_login_that_is_off_or_missing_is_refused_before_anything_opens() {
    test_logins::install();
    assert!(usable("shop").is_ok());
    let off = usable("old").unwrap_err().to_string();
    assert!(off.contains("switched off") || off.contains("off"), "{off}");
    let none = usable("nothing").unwrap_err().to_string();
    assert!(none.contains("no website login"), "{none}");
}

#[test]
fn only_a_signed_yes_opens_the_card_it_counts_once_and_stop_everything_voids_it() {
    let (_dir, db) = db();
    let lives = Duration::from_secs(60);
    let ask = |key: &str| door::chrome::file(&db, key, "Sign in?", "Login: Shop", lives).unwrap();

    let card = ask("one");
    assert_eq!(
        door::chrome::answer(&db, "one").unwrap(),
        Some(door::Answer::Waiting)
    );
    // An "approved" nobody signed is not a yes.
    db.with_conn(|c| {
        c.execute(
            "UPDATE value_items SET state='engaged', engagement='approved' WHERE id = ?1",
            [&card],
        )?;
        Ok(())
    })
    .unwrap();
    assert_ne!(
        door::chrome::answer(&db, "one").unwrap(),
        Some(door::Answer::Yes)
    );

    let card = ask("two");
    assert!(value_items::approve_by_id(&db, &card).unwrap());
    assert_eq!(
        door::chrome::answer(&db, "two").unwrap(),
        Some(door::Answer::Yes)
    );
    door::chrome::spend(&db, "two").unwrap();
    assert_ne!(
        door::chrome::answer(&db, "two").unwrap(),
        Some(door::Answer::Yes)
    );

    let card = ask("three");
    assert!(value_items::dismiss_by_id(&db, &card).unwrap());
    assert_eq!(
        door::chrome::answer(&db, "three").unwrap(),
        Some(door::Answer::No)
    );

    // Stop everything ends a yes that nothing has used yet.
    let card = ask("four");
    assert!(value_items::approve_by_id(&db, &card).unwrap());
    hq_db::approval_requests::revoke_unspent(&db).unwrap();
    assert_ne!(
        door::chrome::answer(&db, "four").unwrap(),
        Some(door::Answer::Yes)
    );
}

#[test]
fn a_run_is_read_back_and_a_second_press_finds_it() {
    let state = State::Waiting {
        card: "c".into(),
        title: "t".into(),
        text: "x".into(),
    };
    runs().insert(
        "run-1".into(),
        Held {
            login: "tests-only".into(),
            state: state.clone(),
            at: Instant::now(),
        },
    );
    assert_eq!(going("tests-only").unwrap().id, "run-1");
    assert_eq!(
        serde_json::to_value(status("run-1").unwrap()).unwrap(),
        json!({ "id": "run-1", "state": "waiting", "card": "c", "title": "t", "text": "x" })
    );
    set("run-1", State::Declined);
    assert!(going("tests-only").is_none(), "an answered run is over");
    assert_eq!(status("run-1").unwrap().state, State::Declined);
    assert!(status("run-2").is_none());
}
