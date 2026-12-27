use chrono::NaiveDate;

use super::sheet::{Accepted, Totals, parse, place};
use super::*;

const SHEET: &str = "---\ntitle: Questions\nleave_out:\n- Plans/answers-quoted\n---\n\
Made-up questions.\n\n```\n\
Q1\tfact\tHow long is the lantern warranty?\tPlans/lantern|Plans/lamp\tlantern warranty\t1\t1\t0\t2\n\
Q2\tmulti\tWhat did the roof and fence plans say?\tPlans/roof && Plans/fence\troof fence plan\n\
Q3\tchanged\tWhat changed lately?\tany note changed on or after 2020-01-01, in first place\tlantern warranty\n\
Q4\tnone\tWhen does the ferry leave?\tNONE\tferry timetable\t-\t-\t-\t-\n\
```\n\nMore prose, not a question.\n";

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| p.to_string()).collect()
}

#[test]
fn a_sheet_reads_its_questions_and_what_to_leave_out() {
    let sheet = parse(SHEET).unwrap();
    assert_eq!(sheet.leave_out, ["Plans/answers-quoted"]);
    assert_eq!(sheet.questions.len(), 4);
    assert_eq!(
        sheet.questions[0].baseline,
        [Some(1), Some(1), Some(0), Some(2)]
    );
    assert!(sheet.questions[1].baseline.is_empty());
    assert_eq!(
        sheet.questions[2].accepted,
        Accepted::ChangedSince(day("2020-01-01"))
    );
    assert_eq!(sheet.questions[3].accepted, Accepted::Nothing);
    assert_eq!(sheet.questions[3].baseline, [None; 4]);
}

#[test]
fn a_bad_line_is_named_by_number_and_never_quoted() {
    let error = parse("```\nQ1\tfact\ta secret question\n```\n").unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("line 1"), "{error}");
    assert!(!error.contains("secret"), "{error}");
}

#[test]
fn a_place_is_the_answer_in_the_top_five() {
    let either = Accepted::All(vec![vec!["lantern".into(), "lamp".into()]]);
    let none = |_: &str| None;
    assert_eq!(place(&either, &paths(&["a.md", "Plans/lamp.md"]), none), 2);
    let far = paths(&["1", "2", "3", "4", "5", "Plans/lamp.md"]);
    assert_eq!(place(&either, &far, none), 0);

    // Two notes needed: the place of the lower one, and nothing if either is missing.
    let both = Accepted::All(vec![vec!["roof".into()], vec!["fence".into()]]);
    assert_eq!(
        place(&both, &paths(&["fence.md", "a.md", "roof.md"]), none),
        3
    );
    assert_eq!(place(&both, &paths(&["fence.md"]), none), 0);

    // Only the first answer counts for a question about what changed.
    let changed = Accepted::ChangedSince(day("2026-02-02"));
    let when = |p: &str| {
        Some(day(if p == "new.md" {
            "2026-02-03"
        } else {
            "2026-01-01"
        }))
    };
    assert_eq!(place(&changed, &paths(&["new.md", "old.md"]), when), 1);
    assert_eq!(place(&changed, &paths(&["old.md", "new.md"]), when), 0);
}

#[test]
fn totals_count_first_places_and_the_mean_of_one_over_each() {
    let mut totals = Totals::default();
    for at in [1, 2, 0] {
        totals.add(at);
    }
    assert_eq!((totals.asked, totals.first, totals.top), (3, 1, 2));
    assert!((totals.mean_reciprocal_rank() - 0.5).abs() < 1e-9);
}

#[test]
fn a_run_is_owed_once_a_week_and_only_with_a_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(FOLDER);
    let today = day("2026-03-10");
    assert!(!due(dir.path(), today));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{SHEET_PREFIX}2026-03-01.md")), SHEET).unwrap();
    assert!(due(dir.path(), today));
    std::fs::write(folder.join(format!("{RESULT_PREFIX}2026-03-04.md")), "x").unwrap();
    assert!(!due(dir.path(), today));
    assert!(due(dir.path(), day("2026-03-11")));
}

/// The whole run over made-up notes: each read path answers, the note that quotes the questions
/// is left out, and the saved result holds no question and no note name.
#[tokio::test]
async fn a_run_places_each_answer_and_saves_no_question_or_note_name() {
    let dir = tempfile::tempdir().unwrap();
    let config = HqConfig {
        vault_path: dir.path().to_path_buf(),
        ..HqConfig::default()
    };
    let db = Database::open(&config.db_path()).unwrap();
    for (path, body) in [
        (
            "Notebooks/Plans/lantern.md",
            "The lantern warranty is two years long.",
        ),
        ("Notebooks/Plans/roof.md", "The roof plan."),
        ("Notebooks/Plans/fence.md", "The fence plan."),
        (
            "Notebooks/Plans/answers-quoted.md",
            "How long is the lantern warranty? The lantern warranty, quoted.",
        ),
    ] {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, body).unwrap();
        db.with_conn(|c| hq_db::search::index_note(c, path, path, body, ""))
            .unwrap();
    }
    let folder = dir.path().join(FOLDER);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{SHEET_PREFIX}2026-03-01.md")), SHEET).unwrap();

    let score = refresh(&db, &config, None).await.unwrap();

    let saved = std::fs::read_to_string(dir.path().join(&score.saved)).unwrap();
    assert_eq!(saved, score.text);
    for private in ["lantern", "ferry", "roof", "answers-quoted"] {
        assert!(!saved.contains(private), "{private} is in\n{saved}");
    }
    assert!(
        saved.contains("Scored: 3 with an answer, 1 without."),
        "{saved}"
    );
    let lantern = saved.lines().find(|l| l.starts_with("Q1\t")).unwrap();
    assert_eq!(lantern, "Q1\t1\t1\t1\t1", "{saved}");
    let ferry = saved.lines().find(|l| l.starts_with("Q4\t")).unwrap();
    // Both searches that judge their matches say nothing was found.
    assert_eq!(ferry, "Q4\tnone\tnone\t-\tnone", "{saved}");
    assert!(!due(dir.path(), Local::now().date_naive()));
}
