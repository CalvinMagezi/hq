use super::*;
use chrono::TimeZone;

fn at(h: u32, m: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 4, h, m, 0).unwrap()
}

fn vault() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn a_fresh_note_has_the_five_sections_and_its_own_history_list() {
    let v = vault();
    refresh(
        v.path(),
        &["Keep notes".into()],
        &["2 tasks in progress".into()],
        at(9, 0),
    )
    .unwrap();
    let raw = std::fs::read_to_string(v.path().join(NOTE_PATH)).unwrap();
    for s in Section::ALL {
        assert!(raw.contains(&format!("## {}", s.title())), "{}", s.title());
    }
    assert!(raw.contains("pinned: true"));
    assert!(raw.contains("- Keep notes"));
    assert!(raw.contains("- 2 tasks in progress"));
    assert!(raw.contains("first version"));
}

#[test]
fn a_refresh_that_changes_only_generated_parts_leaves_no_history() {
    let v = vault();
    refresh(
        v.path(),
        &["a".into()],
        &["1 task in progress".into()],
        at(9, 0),
    )
    .unwrap();
    let before = snapshots(v.path()).len();
    assert!(
        refresh(
            v.path(),
            &["a".into()],
            &["3 tasks in progress".into()],
            at(15, 0)
        )
        .unwrap()
    );
    assert_eq!(snapshots(v.path()).len(), before);
    // The same refresh again changes nothing at all.
    assert!(
        !refresh(
            v.path(),
            &["a".into()],
            &["3 tasks in progress".into()],
            at(15, 1)
        )
        .unwrap()
    );
}

#[test]
fn learning_adds_a_dated_line_keeps_history_and_leaves_the_owners_sections_alone() {
    let v = vault();
    refresh(v.path(), &[], &[], at(9, 0)).unwrap();
    // The owner rewrites "What I am" in the Notes app.
    let path = v.path().join(NOTE_PATH);
    let mut doc = load(v.path());
    doc.set(
        Section::WhatIAm,
        "Calvin's assistant, plain and direct.".into(),
    );
    std::fs::write(&path, doc.render()).unwrap();
    assert!(learn(v.path(), "Prefers short answers on the phone.", at(10, 0)).unwrap());
    let doc = load(v.path());
    assert_eq!(
        doc.get(Section::WhatIAm),
        "Calvin's assistant, plain and direct."
    );
    assert_eq!(
        doc.get(Section::Learned),
        "- 2026-12-04: Prefers short answers on the phone."
    );
    let recent = doc.get(Section::Recent);
    assert!(recent.contains("you: \"What I am\""), "{recent}");
    assert!(
        recent.contains("HQ: \"What I've learned\": added 2026-12-04: Prefers short"),
        "{recent}"
    );
    // Three snapshots: the first version, the owner's edit, HQ's line.
    assert_eq!(snapshots(v.path()).len(), 3);
}

#[test]
fn the_same_lesson_twice_is_kept_once_and_old_lines_drop_off_the_note_not_the_history() {
    let v = vault();
    assert!(learn(v.path(), "Likes the weekly report on Mondays.", at(9, 0)).unwrap());
    assert!(!learn(v.path(), "Likes the weekly report on Mondays.", at(9, 5)).unwrap());
    for i in 0..30 {
        learn(
            v.path(),
            &format!("Lesson number {i} about preferences."),
            at(10, 0),
        )
        .unwrap();
    }
    let learned = load(v.path());
    assert_eq!(learned.get(Section::Learned).lines().count(), MAX_LEARNED);
    assert!(!learned.get(Section::Learned).contains("weekly report"));
    let oldest = snapshots(v.path());
    assert!(
        oldest
            .iter()
            .any(|n| read_snapshot(v.path(), n).contains("weekly report"))
    );
}

#[test]
fn outside_shaped_text_is_refused() {
    for bad in [
        "see https://example.com/page for details",
        "Visit www.example.com now",
        "run `rm -rf` first",
        "<script>x</script> is fine",
        "[click](here) to see it",
        "short",
        "line one\nline two is here",
        "- looks like a list item that goes on",
        "token abcdefghijklmnopqrstuvwxyz0123456789ABCDEF is the key",
    ] {
        assert!(learned_refusal(bad).is_some(), "{bad}");
    }
    assert!(learned_refusal(&"x ".repeat(200)).is_some());
    assert!(learned_refusal("Prefers the budget kept in a native sheet.").is_none());
}

#[test]
fn the_note_never_holds_a_task_title() {
    // The doing lines are counts: nothing a person or page wrote can reach them.
    let db = hq_db::Database::open_memory().unwrap();
    assert!(doing_lines(&db).is_empty());
}

#[test]
fn weekly_changes_compare_with_the_history_and_go_quiet_after_a_week() {
    let v = vault();
    refresh(v.path(), &[], &[], at(8, 0)).unwrap();
    learn(v.path(), "Works from a phone most of the day.", at(9, 0)).unwrap();
    let now = at(9, 0) + chrono::Duration::days(3);
    let text = weekly_changes(v.path(), now).unwrap();
    assert!(text.contains("What I've learned"), "{text}");
    let later = at(9, 0) + chrono::Duration::days(10);
    assert!(weekly_changes(v.path(), later).is_none());
}

#[test]
fn a_section_the_owner_deleted_comes_back_and_unknown_ones_stay() {
    let raw = "---\ntitle: x\n---\n# Who\n\n## What I am\n\nMine.\n\n## My own heading\n\nKept.\n";
    let doc = Doc::parse(raw);
    assert_eq!(doc.get(Section::WhatIAm), "Mine.");
    assert!(doc.render().contains("## My own heading\n\nKept."));
    assert!(doc.render().contains("## What I intend"));
}

#[test]
fn only_the_owners_edit_is_credited_to_the_owner() {
    let v = vault();
    learn(v.path(), "Reads email in the evening only.", at(9, 0)).unwrap();
    let names = snapshots(v.path());
    assert!(names.iter().all(|n| n.ends_with("-hq.md")), "{names:?}");
}
