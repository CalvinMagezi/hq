use super::*;
use crate::owner_attestation::{APPROVED_ARG, REFUSED, attestation};

fn tool() -> (RoutineTool, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    (
        RoutineTool {
            thread: None,
            db,
            vault: dir.path().to_path_buf(),
        },
        dir,
    )
}

fn approved(mut args: Value) -> Value {
    args[APPROVED_ARG] = json!(attestation());
    args
}

fn weekday_args() -> Value {
    json!({
        "action": "create", "title": "Build check", "prompt": "Look at the open pull requests.",
        "at": "07:00", "days": "weekdays", "tz": "Africa/Kampala"
    })
}

#[tokio::test]
async fn making_editing_or_resuming_a_rule_needs_the_owners_approval_and_the_rest_does_not() {
    let (t, _dir) = tool();
    for action in ["create", "update", "resume"] {
        assert!(changes_hq(&json!({ "action": action })), "{action}");
    }
    for action in ["list", "pause", "remove"] {
        assert!(!changes_hq(&json!({ "action": action })), "{action}");
    }
    let err = t.execute(weekday_args()).await.unwrap_err().to_string();
    assert_eq!(err, REFUSED);
    assert!(
        routines::list(&t.db).unwrap().is_empty(),
        "nothing was made"
    );
}

#[tokio::test]
async fn a_rule_is_made_listed_paused_resumed_and_removed() {
    let (t, _dir) = tool();
    let made = t.execute(approved(weekday_args())).await.unwrap();
    assert_eq!(made["runs"], "every weekday at 07:00");
    assert_eq!(made["status"], "active");
    assert!(made["next_run"].as_str().is_some_and(|n| !n.is_empty()));
    let id = made["short_ref"].as_str().unwrap().to_string();

    let listed = t.execute(json!({ "action": "list" })).await.unwrap();
    assert_eq!(listed["routines"].as_array().unwrap().len(), 1);
    assert!(
        listed["routines"][0].get("prompt").is_none(),
        "the list stays short"
    );
    let one = t
        .execute(json!({ "action": "list", "id": id }))
        .await
        .unwrap();
    assert_eq!(one["prompt"], "Look at the open pull requests.");

    let paused = t
        .execute(json!({ "action": "pause", "id": id }))
        .await
        .unwrap();
    assert_eq!(paused["status"], "paused");
    assert!(paused["next_run"].is_null());
    assert!(
        t.execute(json!({ "action": "resume", "id": id }))
            .await
            .is_err(),
        "resume needs the card"
    );
    let back = t
        .execute(approved(json!({ "action": "resume", "id": id })))
        .await
        .unwrap();
    assert_eq!(back["status"], "active");

    let gone = t
        .execute(json!({ "action": "remove", "id": id }))
        .await
        .unwrap();
    assert_eq!(gone["removed"], "Build check");
    assert!(routines::list(&t.db).unwrap().is_empty());
}

#[tokio::test]
async fn a_notes_page_is_made_in_the_routines_folder_and_a_refused_rule_leaves_none() {
    let (t, dir) = tool();
    let mut args = weekday_args();
    args["notes"] = json!(true);
    let made = t.execute(approved(args.clone())).await.unwrap();
    let page = made["notes_page"].as_str().unwrap();
    assert!(page.starts_with("Notebooks/Routines/"));
    assert!(dir.path().join(page).exists());
    // A bad schedule is refused before anything is written.
    args["at"] = json!("7am");
    assert!(t.execute(approved(args)).await.is_err());
    let files = std::fs::read_dir(dir.path().join("Notebooks/Routines"))
        .unwrap()
        .count();
    assert_eq!(files, 1);
}

#[tokio::test]
async fn editing_the_days_keeps_the_times_and_until_none_clears_the_end() {
    let (t, _dir) = tool();
    let mut args = weekday_args();
    args["at"] = json!("07:00,18:00");
    args["until"] = json!("2099-01-31");
    let made = t.execute(approved(args)).await.unwrap();
    assert!(made["until"].as_str().is_some());
    let id = made["id"].as_str().unwrap();
    let edited = t
        .execute(approved(
            json!({ "action": "update", "id": id, "days": "mon,fri", "until": "none" }),
        ))
        .await
        .unwrap();
    assert_eq!(edited["runs"], "every Mon, Fri at 07:00 and 18:00");
    assert!(edited["until"].is_null());
    let later = t
        .execute(approved(
            json!({ "action": "update", "id": id, "at": "08:30" }),
        ))
        .await
        .unwrap();
    assert_eq!(later["runs"], "every Mon, Fri at 08:30", "the days stay");
    let moved = t
        .execute(approved(
            json!({ "action": "update", "id": id, "every_minutes": 120 }),
        ))
        .await
        .unwrap();
    assert_eq!(moved["runs"], "every 2 hours");
}

#[tokio::test]
async fn a_past_until_a_missing_zone_and_a_missing_prompt_are_refused_with_the_way_out() {
    let (t, _dir) = tool();
    let mut past = weekday_args();
    past["until"] = json!("2020-01-01");
    assert!(
        t.execute(approved(past))
            .await
            .unwrap_err()
            .to_string()
            .contains("past")
    );
    let made = t.execute(approved(weekday_args())).await.unwrap();
    let id = made["id"].as_str().unwrap();
    let ended = json!({ "action": "update", "id": id, "until": "2020-01-01" });
    assert!(
        t.execute(approved(ended))
            .await
            .unwrap_err()
            .to_string()
            .contains("past")
    );
    // Paused, and its last day went by meanwhile.
    t.execute(json!({ "action": "pause", "id": id }))
        .await
        .unwrap();
    routines::update(
        &t.db,
        id,
        &Patch {
            expires_at: Some(Some(1_000)),
            ..Patch::default()
        },
        2_000,
    )
    .unwrap();
    let resumed = t
        .execute(approved(json!({ "action": "resume", "id": id })))
        .await
        .unwrap_err();
    assert!(resumed.to_string().contains("later until"), "{resumed}");
    let mut no_zone = weekday_args();
    no_zone.as_object_mut().unwrap().remove("tz");
    assert!(
        t.execute(approved(no_zone))
            .await
            .unwrap_err()
            .to_string()
            .contains("Africa/Kampala")
    );
    let mut no_prompt = weekday_args();
    no_prompt.as_object_mut().unwrap().remove("prompt");
    assert!(
        t.execute(approved(no_prompt))
            .await
            .unwrap_err()
            .to_string()
            .contains("prompt is required")
    );
    assert!(
        t.execute(json!({ "action": "bogus" }))
            .await
            .unwrap_err()
            .to_string()
            .contains("create, list")
    );
}

#[test]
fn the_card_shows_the_owners_words_the_schedule_and_what_a_run_can_do() {
    let card = describe(&approved(weekday_args())).unwrap();
    assert!(
        card.contains("\"Build check\"")
            && card.contains("every weekday at 07:00")
            && card.contains("Africa/Kampala")
    );
    assert!(card.contains("Look at the open pull requests."));
    assert!(card.contains("left for you") && card.contains("your own spend"));
    assert!(describe(&json!({ "action": "list" })).is_none());
    let change = |args: Value| describe(&args).unwrap();
    let card = change(json!({ "action": "update", "id": "abcdef", "at": "8:30" }));
    assert!(card.contains("at 08:30, on the days it runs now"), "{card}");
    let card = change(json!({ "action": "update", "id": "abcdef", "days": "weekdays" }));
    assert!(
        card.contains("every weekday, at the time it has now"),
        "{card}"
    );
}

#[test]
fn the_tool_is_for_a_live_turn_only() {
    let (t, _dir) = tool();
    assert!(t.requires_live_user_turn());
    assert!(!t.is_read_only());
}

#[tokio::test]
async fn a_call_that_would_fail_is_refused_before_the_owner_sees_a_card() {
    let (t, _dir) = tool();
    let refusal = async |args: Value| match t.validate(&args).await {
        ValidationResult::Ok => None,
        ValidationResult::Err { message, .. } => Some(message),
    };
    let without = |key: &str| {
        let mut args = weekday_args();
        args.as_object_mut().unwrap().remove(key);
        args
    };
    assert_eq!(refusal(weekday_args()).await, None);
    assert_eq!(refusal(json!({ "action": "list" })).await, None);
    assert!(refusal(without("tz")).await.unwrap().contains("time zone"));
    let mut named = without("title");
    named["name"] = json!("Build check");
    assert!(refusal(named).await.unwrap().contains("name"));
    for (key, bad) in [("at", "late"), ("until", "2001-01-01")] {
        let mut args = weekday_args();
        args[key] = json!(bad);
        assert!(refusal(args).await.is_some(), "{key}");
    }
    let made = t.execute(approved(weekday_args())).await.unwrap();
    let id = made["id"].as_str().unwrap();
    let change = json!({ "action": "update", "id": id, "days": "mon" });
    assert_eq!(refusal(change).await, None);
    let missing = json!({ "action": "resume", "id": "zzzzzz" });
    assert!(refusal(missing).await.unwrap().contains("no routine"));
}
