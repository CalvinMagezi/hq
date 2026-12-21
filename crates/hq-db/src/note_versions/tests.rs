use super::*;
use crate::Database;
use crate::provenance::SourceKind;

fn db() -> Database {
    Database::open_memory().unwrap()
}

fn agent(actor: &str) -> Attribution<'_> {
    Attribution {
        actor_id: Some(actor),
        source_kind: Some(SourceKind::Agent),
        session_id: Some("s-1"),
        task_id: None,
    }
}

#[test]
fn a_change_has_a_before_and_a_writer() {
    db().with_conn(|c| {
        assert!(
            seed(c, "Notebooks/a.md", "one\ntwo\n")?,
            "the owner's text is seeded"
        );
        assert!(record(
            c,
            "Notebooks/a.md",
            "one\n2\nthree\n",
            &agent("env:codex"),
            Some("t1")
        )?);
        let all = list(c, "Notebooks/a.md", 10)?;
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].actor, "env:codex");
        assert_eq!(all[0].source_kind, "agent");
        assert_eq!(all[0].trace_id.as_deref(), Some("t1"));
        assert_eq!(
            all[1].actor, "unknown",
            "a seeded version has no known writer"
        );
        let prior = before(c, &all[0])?.unwrap();
        assert_eq!(text_of(c, prior.id)?.as_deref(), Some("one\ntwo\n"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_same_text_twice_is_one_version() {
    db().with_conn(|c| {
        assert!(record(c, "a.md", "x", &agent("a"), None)?);
        assert!(!record(c, "a.md", "x", &agent("b"), None)?);
        assert!(!seed(c, "a.md", "x")?);
        assert_eq!(list(c, "a.md", 10)?.len(), 1);
        // A revert is a new version: the text came back after something else.
        assert!(record(c, "a.md", "y", &agent("a"), None)?);
        assert!(record(c, "a.md", "x", &agent("b"), None)?);
        assert_eq!(list(c, "a.md", 10)?.len(), 3);
        Ok(())
    })
    .unwrap();
}

#[test]
fn only_twenty_versions_are_kept_and_the_newest_survives() {
    db().with_conn(|c| {
        for i in 0..(KEEP_VERSIONS + 5) {
            record(c, "a.md", &format!("version {i}"), &agent("a"), None)?;
        }
        let all = list(c, "a.md", 100)?;
        assert_eq!(all.len() as i64, KEEP_VERSIONS);
        assert_eq!(
            text_of(c, all[0].id)?.as_deref(),
            Some(format!("version {}", KEEP_VERSIONS + 4).as_str())
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn old_versions_go_after_ninety_days_but_never_the_newest() {
    db().with_conn(|c| {
        record(c, "a.md", "old one", &agent("a"), None)?;
        record(c, "a.md", "old two", &agent("a"), None)?;
        c.execute(
            "UPDATE note_versions SET at = '2020-01-01T00:00:00.000Z'",
            [],
        )?;
        record(c, "b.md", "other note", &agent("a"), None)?;
        prune_path(c, "a.md")?;
        let kept = list(c, "a.md", 10)?;
        assert_eq!(kept.len(), 1, "only the newest of a note that is all old");
        assert_eq!(text_of(c, kept[0].id)?.as_deref(), Some("old two"));
        assert_eq!(list(c, "b.md", 10)?.len(), 1, "another note is not touched");
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_big_version_keeps_its_hash_and_size_but_no_text() {
    db().with_conn(|c| {
        let big = "x".repeat(MAX_TEXT_BYTES + 1);
        assert!(record(c, "a.md", &big, &agent("a"), None)?);
        let v = &list(c, "a.md", 1)?[0];
        assert!(!v.has_text);
        assert_eq!(v.size_bytes as usize, big.len());
        assert_eq!(text_of(c, v.id)?, None);
        let small = "x".repeat(MAX_TEXT_BYTES);
        record(c, "b.md", &small, &agent("a"), None)?;
        assert!(list(c, "b.md", 1)?[0].has_text);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_version_is_found_by_id_or_the_start_of_its_hash() {
    db().with_conn(|c| {
        record(c, "a.md", "first", &agent("a"), None)?;
        let v = list(c, "a.md", 1)?.remove(0);
        assert_eq!(find(c, "a.md", &v.id.to_string())?.unwrap().id, v.id);
        assert_eq!(find(c, "a.md", &v.content_hash[..9])?.unwrap().id, v.id);
        assert_eq!(
            find(c, "a.md", &v.content_hash[3..11])?.unwrap().id,
            v.id,
            "the b3: prefix may be left off"
        );
        assert!(
            find(c, "a.md", &v.content_hash[..5])?.is_none(),
            "too short to mean one"
        );
        assert!(find(c, "a.md", "zzzzzzzz")?.is_none());
        assert!(
            find(c, "other.md", &v.id.to_string())?.is_none(),
            "another note's id is not found"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn versions_follow_a_move_and_go_with_a_delete() {
    db().with_conn(|c| {
        record(c, "a.md", "text", &agent("a"), None)?;
        crate::provenance::move_path(c, "a.md", "b.md")?;
        assert!(list(c, "a.md", 10)?.is_empty());
        assert_eq!(list(c, "b.md", 10)?.len(), 1);
        crate::provenance::mark_deleted(c, "b.md")?;
        assert!(
            list(c, "b.md", 10)?.is_empty(),
            "a deleted note keeps no text"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn redacting_who_wrote_a_version_wipes_it_here_too() {
    db().with_conn(|c| {
        let who = agent("env:codex");
        let row = crate::provenance::record(c, "a.md", &crate::search::content_hash("t"), &who)?;
        record(c, "a.md", "t", &who, Some("trace"))?;
        assert!(crate::provenance::redact(c, row.id)?);
        let v = &list(c, "a.md", 1)?[0];
        assert_eq!(v.actor, "redacted");
        assert_eq!(v.session_id, None);
        assert_eq!(v.trace_id, None);
        assert!(v.has_text, "the note's text stays, as the note does");
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_total_cap_drops_the_oldest_text_first_and_never_a_newest() {
    db().with_conn(|c| {
        record(c, "a.md", &"1".repeat(100), &agent("a"), None)?;
        record(c, "a.md", &"2".repeat(100), &agent("a"), None)?;
        record(c, "b.md", &"3".repeat(100), &agent("a"), None)?;
        record(c, "b.md", &"4".repeat(100), &agent("a"), None)?;
        assert_eq!(prune_to(c, 1000)?, 0, "under the cap nothing goes");
        assert_eq!(prune_to(c, 250)?, 2);
        let a = list(c, "a.md", 10)?;
        let b = list(c, "b.md", 10)?;
        assert_eq!((a.len(), b.len()), (1, 1), "each note keeps its newest");
        assert_eq!(text_of(c, a[0].id)?.unwrap(), "2".repeat(100));
        // Even a cap nothing fits under leaves the newest of each note.
        assert_eq!(prune_to(c, 0)?, 0);
        assert_eq!(list(c, "a.md", 10)?.len(), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_diff_shows_what_left_what_came_and_where() {
    let d = diff("a\nb\nc\nd\ne\nf\ng\n", "a\nb\nC\nd\ne\nf\ng\nh\n");
    assert_eq!((d.added, d.removed), (2, 1));
    assert!(d.text.contains("@@ line 1 @@"), "{}", d.text);
    assert!(d.text.contains("-c\n+C\n"), "{}", d.text);
    assert!(d.text.contains("+h\n"), "{}", d.text);
    assert!(!d.clipped);
    let none = diff("same\n", "same\n");
    assert_eq!((none.added, none.removed), (0, 0));
    assert!(none.text.is_empty());
}

#[test]
fn a_diff_of_a_whole_new_text_and_of_nothing() {
    let d = diff("", "one\ntwo\n");
    assert_eq!((d.added, d.removed), (2, 0));
    let gone = diff("one\ntwo\n", "");
    assert_eq!((gone.added, gone.removed), (0, 2));
}

#[test]
fn a_long_diff_is_cut_and_says_so() {
    let old: String = (0..2000).map(|i| format!("old line {i}\n")).collect();
    let new: String = (0..2000).map(|i| format!("new line {i}\n")).collect();
    let d = diff(&old, &new);
    assert_eq!((d.added, d.removed), (2000, 2000));
    assert!(d.clipped);
    assert!(d.text.len() <= MAX_DIFF_BYTES);
}
