use super::*;
use serde_json::json;

fn guests() -> serde_json::Value {
    json!({
        "title": "A list of 20 people worth inviting onto the show",
        "why": "The show gets better guests and the host saves a week of searching",
        "area": "experiment",
        "done": [{"text": "20 people pass every check", "check": "count", "target": 20}],
        "first_steps": [{"title": "Find guests in farming", "line": 1, "skill": "research"}],
        "ends_in_days": 30,
    })
}

#[test]
fn a_goal_needs_a_beneficiary_a_checkable_line_and_an_end_date() {
    let spec = Spec::parse(&guests()).unwrap();
    assert_eq!(spec.helpers_at_once, DEFAULT_HELPERS);
    assert!(spec.is_list());
    for missing in ["why", "done", "ends_in_days", "title"] {
        let mut v = guests();
        v.as_object_mut().unwrap().remove(missing);
        assert!(Spec::parse(&v).is_err(), "{missing}");
    }
    let mut v = guests();
    v["done"] = json!([{"text": "things are better", "check": "count"}]);
    assert!(Spec::parse(&v).unwrap_err().contains("target"));
}

#[test]
fn a_step_without_a_done_line_or_outside_the_scope_is_refused() {
    let mut v = guests();
    v["first_steps"] = json!([{"title": "Something", "skill": "research"}]);
    assert!(Spec::parse(&v).unwrap_err().contains("done line"));
    v["first_steps"] =
        json!([{"title": "Edit", "line": 1, "skill": "code", "folder": "/home/alice/other"}]);
    v["in_scope"] = json!({"folders": ["/home/alice/site"]});
    assert!(Spec::parse(&v).unwrap_err().contains("outside"));
    let scope = Scope {
        folders: vec!["/home/alice/site".into()],
        repos: vec!["acme/site".into()],
        ..Scope::default()
    };
    assert!(scope.allows(Some("/home/alice/site/src"), Some("Acme/site")));
    assert!(!scope.allows(Some("/home/alice/site/../x"), None));
    assert!(!scope.allows(None, Some("acme/other")));
}

#[test]
fn the_card_shows_every_command_and_folder() {
    let mut v = guests();
    v["in_scope"] = json!({"folders": ["/home/alice/site"], "repos": ["acme/site"]});
    v["done"] = json!([{"text": "tests pass", "check": "command", "cwd": "/home/alice/site",
        "argv": ["cargo", "test"], "frozen": ["tests/all.rs"]}]);
    v["first_steps"] = json!([]);
    let spec = Spec::parse(&v).unwrap();
    let text = card::goal_context(&spec);
    for want in [
        "cargo test",
        "/home/alice/site",
        "acme/site",
        "tests/all.rs",
        "asks before merging",
    ] {
        assert!(text.contains(want), "{want} missing from {text}");
    }
    assert_eq!(card::goal_card(&spec).risk, crate::ask::Risk::R2);
}

#[test]
fn a_post_with_a_verdict_and_no_source_is_refused() {
    let base = json!({"kind": "finding", "line": 1, "body": "This person is clearly the best guest we could have."});
    let err = Post::parse(&base, 1).unwrap_err();
    assert!(err.contains("source"), "{err}");
    let mut with = base.clone();
    with["source"] = json!("https://example.com/bio");
    assert!(Post::parse(&with, 1).unwrap_err().contains("evidence"));
    with["evidence"] = json!([{"type": "link", "url": "https://example.com/bio"}]);
    with["item"] = json!({"key": "Person: Jane Doe", "title": "Jane Doe"});
    let post = Post::parse(&with, 1).unwrap();
    assert_eq!(post.item.unwrap().key, "person:-jane-doe");
    let thanks = json!({"kind": "handoff", "line": 1, "body": "Thanks, great work!"});
    assert!(Post::parse(&thanks, 1).is_err());
    let nowhere = json!({"kind": "handoff", "body": "The parser is done and tested."});
    assert!(Post::parse(&nowhere, 1).is_err());
}

#[test]
fn two_goals_about_the_same_thing_clash() {
    let a = Spec::parse(&guests()).unwrap();
    let mut b = a.clone();
    assert!(a.clashes_with(&b));
    b.area = "land".into();
    assert!(!a.clashes_with(&b));
}

#[test]
fn a_stuck_card_can_be_answered_from_the_watch() {
    for busy in [true, false] {
        let spec = card::stuck_card(
            "Twenty guests",
            &["TK-1 (no access)".into()],
            "x",
            busy,
            None,
        );
        let quick = spec.quick().expect("two options on the watch");
        let first = quick["options"][0]["id"].as_str().unwrap();
        assert_eq!(first, if busy { "skip_all" } else { "retry" });
    }
}

#[test]
fn a_stuck_card_shows_every_choice_whole_and_asks_one_thing_at_a_time() {
    let long = "Book the larger room at the community hall so that every guest on the longer list has a seat at a table";
    let choices = [
        card::Choice {
            question: "Which room should it be?".into(),
            options: vec![long.into(), "Keep the small room".into()],
        },
        card::Choice {
            question: "Should lunch be served?".into(),
            options: vec!["Yes, serve lunch".into()],
        },
    ];
    let spec = card::blocked_card(
        "Twenty guests",
        "Two things block the invites",
        "Two things",
        "looking",
        "Other steps carry on.",
        &choices,
        None,
    );
    assert_eq!(spec.title, "Stuck: Two things block the invites");
    assert!(spec.context.contains("Goal: Twenty guests"));
    assert_eq!(spec.questions.len(), 2);
    let first = &spec.questions[0].options[0];
    assert!(first.label.chars().count() <= crate::ask::MAX_LABEL_CHARS);
    assert!(first.label.ends_with('…') && long.starts_with(first.label.trim_end_matches('…')));
    assert_eq!(first.description.as_deref(), Some(long));
    assert_eq!(spec.questions[0].options[1].description, None);
    // A question with one option still has a way out.
    assert_eq!(spec.questions[1].id, "unblock2");
    assert_eq!(spec.questions[1].options[1].label, "Skip this step");
}

#[test]
fn a_stuck_card_says_when_no_helper_can_start_and_offers_more() {
    let spec = card::stuck_card("Twenty guests", &["TK-1".into()], "x", false, Some(30));
    let starts = spec.questions.last().unwrap();
    assert_eq!(starts.id, card::STARTS);
    assert!(starts.question.contains("all 30"), "{}", starts.question);
    assert_eq!(starts.options[0].id, card::STARTS_MORE);

    let three = vec![card::Choice::default(); 3];
    let spec = card::blocked_card("G", "", "a", "b", "c", &three, Some(30));
    assert_eq!(spec.questions.len(), crate::ask::MAX_QUESTIONS);
    assert_eq!(spec.questions.last().unwrap().id, card::STARTS);
}

#[test]
fn a_scope_names_tasks_one_by_one_and_as_ranges() {
    let named = |line: &str| {
        Scope {
            other: vec![line.into()],
            ..Scope::default()
        }
        .named_tasks()
    };
    assert_eq!(
        named("App initiative tasks APP-008..APP-010, and APP-2-003."),
        ["APP-008", "APP-009", "APP-010", "APP-2-003"]
    );
    assert_eq!(named("APP-098..100"), ["APP-098", "APP-099", "APP-100"]);
    assert!(named("example/app pull requests and CI, v1..v2, APP-1..OTHER-3").is_empty());
    assert!(
        named("APP-1..999999").len() <= 200,
        "a huge range is cut off"
    );
}
