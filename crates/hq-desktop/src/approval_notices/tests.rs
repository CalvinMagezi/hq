use super::*;
use serde_json::json;

fn now() -> DateTime<Utc> {
    "2026-12-21T10:00:00Z".parse().unwrap()
}

fn item(id: &str, minutes_ago: i64, label: Option<&str>, tier: &str) -> Value {
    let made = now() - chrono::Duration::minutes(minutes_ago);
    let mut v = json!({
        "id": id,
        "state": "pending",
        "created_at": made.to_rfc3339(),
        "reach": {"places": {"app": "allow"}},
    });
    if let Some(l) = label {
        v["notice_words"] = json!({"label": l, "tier": tier});
    }
    v
}

fn inbox(items: Vec<Value>) -> Value {
    json!({ "notifications": items })
}

#[test]
fn a_new_approval_is_said_once_in_general_words() {
    let mut n = ApprovalNotices::default();
    let list = inbox(vec![item("val_1", 1, Some("Delete a task"), "R2")]);
    let r = n.look(&list, Level::All, false, now());
    assert_eq!(r.notices.len(), 1);
    assert_eq!(r.notices[0].title, "Delete a task");
    assert_eq!(r.notices[0].body, "Needs your OK \u{b7} High risk");
    assert_eq!(r.notices[0].pane.as_deref(), Some("inbox:val_1"));
    // Looked at again: not said again.
    assert!(n.look(&list, Level::All, false, now()).notices.is_empty());
}

#[test]
fn a_notice_never_carries_the_requests_own_words() {
    let mut n = ApprovalNotices::default();
    let mut it = item("val_1", 1, Some("Run a command"), "R2");
    it["description"] = json!("rm -rf /secret/path");
    it["title"] = json!("HQ wants to run rm -rf /secret/path");
    let r = n.look(&inbox(vec![it]), Level::All, false, now());
    let said = format!("{} {}", r.notices[0].title, r.notices[0].body);
    assert!(!said.contains("secret"), "{said}");
}

#[test]
fn only_plain_approvals_waiting_and_young_are_said() {
    let mut n = ApprovalNotices::default();
    let mut answered = item("val_2", 1, Some("x"), "R1");
    answered["state"] = json!("approved");
    let mut no_reach = item("val_3", 1, Some("x"), "R1");
    no_reach.as_object_mut().unwrap().remove("reach");
    let old = item("val_4", 30, Some("x"), "R1");
    let r = n.look(
        &inbox(vec![answered, no_reach, old]),
        Level::All,
        false,
        now(),
    );
    assert!(r.notices.is_empty());
}

#[test]
fn nothing_is_said_while_hq_is_in_front_or_banners_are_off_and_it_is_said_later() {
    let mut n = ApprovalNotices::default();
    let list = inbox(vec![item("val_1", 1, Some("Delete a task"), "R2")]);
    assert!(n.look(&list, Level::All, true, now()).notices.is_empty());
    assert!(n.look(&list, Level::Off, false, now()).notices.is_empty());
    // The owner left HQ while it still waits.
    assert_eq!(n.look(&list, Level::All, false, now()).notices.len(), 1);
    // Needs-only still includes approvals: they are what needs the owner.
    let mut m = ApprovalNotices::default();
    assert_eq!(
        m.look(&list, Level::NeedsOnly, false, now()).notices.len(),
        1
    );
}

#[test]
fn a_burst_is_one_line_with_a_count() {
    let mut n = ApprovalNotices::default();
    let list = inbox(vec![
        item("val_1", 1, Some("a"), "R1"),
        item("val_2", 1, Some("b"), "R1"),
        item("val_3", 1, Some("c"), "R1"),
    ]);
    let r = n.look(&list, Level::All, false, now());
    assert_eq!(r.notices.len(), 1);
    assert_eq!(r.notices[0].title, "3 requests need your OK");
    assert_eq!(r.notices[0].pane.as_deref(), Some("inbox"));
}

#[test]
fn an_answered_approval_takes_its_notice_away() {
    let mut n = ApprovalNotices::default();
    let first = n.look(
        &inbox(vec![item("val_1", 1, Some("Delete a task"), "R2")]),
        Level::All,
        false,
        now(),
    );
    let notice = first.notices[0].id.clone();
    let gone = n.look(&inbox(vec![]), Level::All, false, now());
    assert_eq!(gone.settled, vec![notice]);
    assert!(
        n.look(&inbox(vec![]), Level::All, false, now())
            .settled
            .is_empty()
    );
}

#[test]
fn a_group_notice_stays_until_every_approval_on_it_is_answered() {
    let mut n = ApprovalNotices::default();
    let three = inbox(vec![
        item("val_1", 1, Some("a"), "R1"),
        item("val_2", 1, Some("b"), "R1"),
        item("val_3", 1, Some("c"), "R1"),
    ]);
    let id = n.look(&three, Level::All, false, now()).notices[0]
        .id
        .clone();
    let two = inbox(vec![
        item("val_2", 1, Some("b"), "R1"),
        item("val_3", 1, Some("c"), "R1"),
    ]);
    assert!(n.look(&two, Level::All, false, now()).settled.is_empty());
    assert_eq!(
        n.look(&inbox(vec![]), Level::All, false, now()).settled,
        vec![id]
    );
}

#[test]
fn an_approval_with_no_words_still_gets_a_plain_notice() {
    let mut n = ApprovalNotices::default();
    let r = n.look(
        &inbox(vec![item("val_1", 1, None, "R2")]),
        Level::All,
        false,
        now(),
    );
    assert_eq!(r.notices[0].title, "A request needs your OK");
    assert_eq!(r.notices[0].body, "Open HQ to see it");
}

#[test]
fn buttons_follow_hqs_word_for_this_computer() {
    for (word, buttons) in [
        ("allow", Some(Buttons::AllowDecline)),
        ("decline", Some(Buttons::Decline)),
        ("open", None),
    ] {
        let mut n = ApprovalNotices::default();
        let mut it = item("val_1", 1, Some("Delete a task"), "R2");
        it["reach"]["places"]["desktop"] = json!(word);
        let r = n.look(&inbox(vec![it]), Level::All, false, now());
        assert_eq!(r.buttons.first().map(|b| b.1), buttons, "{word}");
        if let Some(b) = r.buttons.first() {
            assert_eq!(b.0, r.notices[0].id);
        }
    }
}

#[test]
fn a_question_that_holds_work_up_is_said_with_no_buttons() {
    let mut n = ApprovalNotices::default();
    let question = json!({
        "id": "val_9",
        "state": "pending",
        "created_at": now().to_rfc3339(),
        "title": "secret words",
        "waiting": { "kind": "paused_helper", "blocks": true },
    });
    let finished = json!({
        "id": "val_8",
        "state": "pending",
        "created_at": now().to_rfc3339(),
        "waiting": { "kind": "handoff", "blocks": false },
    });
    let r = n.look(&inbox(vec![question, finished]), Level::All, false, now());
    assert_eq!(r.notices.len(), 1);
    assert_eq!(r.notices[0].title, "A helper is paused");
    assert_eq!(r.notices[0].body, "Open HQ to answer");
    assert!(r.buttons.is_empty());
}

#[test]
fn a_mixed_group_is_not_called_requests() {
    let mut n = ApprovalNotices::default();
    let mut question = item("val_3", 1, None, "R1");
    question.as_object_mut().unwrap().remove("reach");
    question["waiting"] = json!({ "kind": "sign_in", "blocks": true });
    let list = inbox(vec![
        item("val_1", 1, Some("x"), "R1"),
        item("val_2", 1, Some("x"), "R1"),
        question,
    ]);
    let r = n.look(&list, Level::All, false, now());
    assert_eq!(r.notices[0].title, "3 things need you");
}
