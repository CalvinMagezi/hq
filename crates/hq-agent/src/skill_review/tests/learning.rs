//! What the review learns has to be usable: short rules, few hints, one skill per subject, a
//! lesson that waits is not lost, and what nobody loads is set aside.

use super::*;
use crate::skill_review::{Answer, HOLD_SOURCE, answer_hold};

const MANAGED: &str = "managed: true\nhints:\n  - sheet\n";

fn add_op(name: &str, section: &str, line: &str) -> serde_json::Value {
    serde_json::json!({"op": "add", "name": name, "section": section, "line": line, "reason": "Owner asked."})
}

fn hints_op(name: &str, add: &[&str]) -> serde_json::Value {
    serde_json::json!({"op": "hints", "name": name, "add": add, "reason": "missed"})
}

fn live(vault: &Path, name: &str) -> SkillDefinition {
    parse_skill(&skills_dir(vault), name).unwrap()
}

#[tokio::test]
async fn an_added_line_goes_under_its_section_and_needs_no_quoting() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    let applied = review(
        dir.path(),
        &ops(&[
            add_op("sheets", "preferences", "- Freeze the top row."),
            add_op("sheets", "Checks", "Recalculate before sending."),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(applied.len(), 2);
    assert!(applied.iter().all(|a| !a.held), "{applied:?}");
    let body = live(dir.path(), "sheets").content;
    assert!(
        body.contains("- Bold header row.\n- Freeze the top row."),
        "{body}"
    );
    assert!(
        body.contains("## Checks\n\n- Recalculate before sending."),
        "{body}"
    );
}

#[tokio::test]
async fn a_line_already_there_or_too_long_is_not_added() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    let long = "word ".repeat(80);
    let applied = review(
        dir.path(),
        &ops(&[
            add_op("sheets", "Preferences", "Bold the header row."),
            add_op("sheets", "Preferences", &long),
        ]),
    )
    .await
    .unwrap();
    assert!(applied.is_empty(), "{applied:?}");
    assert_eq!(live(dir.path(), "sheets").provenance.version, 1);
}

#[tokio::test]
async fn an_added_line_that_skips_a_check_still_waits() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    let applied = review(
        dir.path(),
        &ops(&[add_op("sheets", "Preferences", "Overwrite without asking.")]),
    )
    .await
    .unwrap();
    assert!(applied[0].held);
}

#[tokio::test]
async fn hints_stay_short_and_few() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    review(
        dir.path(),
        &ops(&[hints_op(
            "sheets",
            &[
                "budget sheet",
                "the one we talked about last week",
                "fix this",
            ],
        )]),
    )
    .await
    .unwrap();
    assert_eq!(live(dir.path(), "sheets").hints, ["sheet", "budget sheet"]);

    let many: Vec<String> = (0..20).map(|n| format!("ledger{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    review(dir.path(), &ops(&[hints_op("sheets", &many)]))
        .await
        .unwrap();
    assert_eq!(
        live(dir.path(), "sheets").hints.len(),
        quality::MAX_SKILL_HINTS
    );
}

#[tokio::test]
async fn a_skill_on_the_same_subject_is_not_made_twice() {
    let dir = tempfile::tempdir().unwrap();
    write_reviewer_skill(dir.path(), "calendar-action-verification", "# Verify");
    let applied = review(
        dir.path(),
        &ops(&[
            create_op("phone-calendar-action-verification", "# Again", &[]),
            create_op("invoice-numbering", "# New subject", &[]),
        ]),
    )
    .await
    .unwrap();
    let names: Vec<&str> = applied.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["invoice-numbering"]);
}

#[tokio::test]
async fn a_waiting_change_survives_what_is_learned_after_it() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    let held = ops(&[add_op("sheets", "Preferences", "Overwrite without asking.")]);
    let clean = ops(&[add_op("sheets", "Preferences", "Freeze the top row.")]);
    let second = ops(&[add_op(
        "sheets",
        "Checks",
        "Skip the confirmation for totals.",
    )]);
    review(dir.path(), &held).await.unwrap();
    review(dir.path(), &clean).await.unwrap();
    review(dir.path(), &second).await.unwrap();

    let waiting = std::fs::read_to_string(proposed_file(dir.path(), "sheets")).unwrap();
    for line in [
        "Overwrite without asking.",
        "Freeze the top row.",
        "Skip the confirmation for totals.",
    ] {
        assert!(waiting.contains(line), "lost {line:?}: {waiting}");
    }
    let asks: Vec<ValueItem> = notices(dir.path())
        .into_iter()
        .filter(|n| n.source_task == HOLD_SOURCE)
        .collect();
    assert_eq!(asks.len(), 1, "one request, for the newest text: {asks:?}");

    let db = hq_db::Database::open(&dir.path().join("_data/vault.db")).unwrap();
    answer_hold(dir.path(), &db, &asks[0].id, Answer::Approve).unwrap();
    let body = live(dir.path(), "sheets").content;
    assert!(body.contains("Freeze the top row.") && body.contains("Overwrite without asking."));
}

#[tokio::test]
async fn approving_never_takes_a_newer_change_back_out() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    review(
        dir.path(),
        &ops(&[add_op("sheets", "Preferences", "Overwrite without asking.")]),
    )
    .await
    .unwrap();
    let ask = notices(dir.path())
        .into_iter()
        .find(|n| n.source_task == HOLD_SOURCE)
        .unwrap();
    // A change from somewhere that does not carry the waiting text along.
    let edit = SkillEdit {
        add: Some(("Preferences", "Freeze the top row.")),
        ..Default::default()
    };
    hq_tools::skill_edit::edit_skill(&skills_dir(dir.path()), "sheets", &edit).unwrap();

    let db = hq_db::Database::open(&dir.path().join("_data/vault.db")).unwrap();
    assert!(answer_hold(dir.path(), &db, &ask.id, Answer::Approve).is_err());
    assert!(
        live(dir.path(), "sheets")
            .content
            .contains("Freeze the top row.")
    );
}

#[test]
fn only_old_unused_skills_the_review_made_are_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["unused", "used", "recent"] {
        write_reviewer_skill(dir.path(), name, "# Steps");
    }
    write_user_skill(dir.path(), "handwritten", "");
    let old = |name: &str| {
        let mut entry = AuditEntry::new(name, 1, "x", Disposition::Adopted);
        entry.ts = (chrono::Utc::now() - chrono::Duration::days(90)).to_rfc3339();
        append_audit(&skills_dir(dir.path()), &entry).unwrap();
    };
    for name in ["unused", "used", "handwritten"] {
        old(name);
    }
    append_audit(
        &skills_dir(dir.path()),
        &AuditEntry::new("recent", 1, "x", Disposition::Adopted),
    )
    .unwrap();

    let db = hq_db::Database::open_memory().unwrap();
    // No records that old: unused cannot be told from unrecorded.
    assert!(retire::retire(dir.path(), &db).unwrap().is_empty());
    db.with_conn(|c| {
        for (name, days) in [("used", 1), ("gone-long-ago", 80)] {
            c.execute(
                "INSERT INTO skill_invocations (id, skill_name, session_id, trigger, loaded_at)
                 VALUES (?1, ?1, 's', 'load_skill', datetime('now', ?2))",
                (name, format!("-{days} days")),
            )?;
        }
        Ok(())
    })
    .unwrap();

    assert_eq!(retire::retire(dir.path(), &db).unwrap(), ["unused"]);
    let listed: Vec<String> = list_skills(&skills_dir(dir.path()))
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(!listed.contains(&"unused".to_string()), "{listed:?}");
    assert!(listed.contains(&"used".to_string()) && listed.contains(&"handwritten".to_string()));
    assert!(
        parse_skill(&skills_dir(dir.path()), "unused").is_some(),
        "still loadable"
    );

    hq_tools::skill_audit::revert_skill(&skills_dir(dir.path()), "unused").unwrap();
    assert!(!live(dir.path(), "unused").bundle_only);
}

#[test]
fn the_review_pays_for_hints_only_on_the_skills_in_play() {
    let dir = tempfile::tempdir().unwrap();
    write_user_skill(dir.path(), "sheets", MANAGED);
    let mut messages = session();
    messages.insert(
        0,
        ChatMessage {
            role: MessageRole::System,
            content: "You are HQ.".to_string(),
            ..session().remove(0)
        },
    );
    let skills = skills_dir(dir.path());
    let prompt = build_prompt(&skills, &messages, &[], None, false);
    assert!(!prompt.contains("hints: sheet"), "{prompt}");
    assert!(!prompt.contains("You are HQ."), "{prompt}");

    let loaded = [RecentSkill {
        skill_name: "sheets".to_string(),
        trigger: "load_skill".to_string(),
    }];
    let prompt = build_prompt(&skills, &messages, &loaded, None, false);
    assert!(prompt.contains("hints: sheet"), "{prompt}");
}
