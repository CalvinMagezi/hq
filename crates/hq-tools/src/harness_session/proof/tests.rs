use super::*;
use crate::harness_session::report_done::{done_note, told};
use crate::harness_session::tests::fake_host;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use hq_db::session_checkouts::{self, NewCheckout};

fn session(purpose: Option<&str>) -> Arc<Database> {
    let db = Arc::new(Database::open_memory().unwrap());
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: "hs-p",
                harness: "claude-code",
                label: "",
                cwd: "/repo",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: "hs-p",
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose,
            },
        )?;
        session_checkouts::record(
            c,
            &NewCheckout {
                session_id: "hs-p",
                folder: "/repo/wt",
                worktree: Some("/repo/wt"),
                repo: Some("/repo"),
                branch: Some("hq/work"),
                detached: None,
                owns: &[],
                head: Some("aaa"),
            },
        )
    })
    .unwrap();
    db
}

fn row(db: &Arc<Database>) -> HarnessSessionRow {
    db.with_conn(|c| Ok(registry::get(c, "hs-p")?.unwrap()))
        .unwrap()
}

fn status(changed: usize, ahead: u32) -> String {
    format!(r#"{{"branch":"hq/work","head":"bbb","changed":{changed},"ahead":{ahead},"behind":0}}"#)
}

#[test]
fn a_change_with_no_account_is_asked_about_once_then_marked_untried() {
    let db = session(None);
    let (_dir, host) = fake_host(&[("worktree status", status(0, 2), None)]);
    let row = row(&db);
    let Proof::Ask(answer) = look(&db, &host, &row, "") else {
        panic!("expected a question");
    };
    assert_eq!(answer["recorded"], "not_done");
    let next = answer["next"].as_str().unwrap();
    assert!(
        next.contains("`checked`") && next.contains("`test_browser`"),
        "{next}"
    );
    assert_eq!(look(&db, &host, &row, ""), Proof::Untried);
}

#[test]
fn an_account_of_the_check_is_taken_as_given() {
    let db = session(None);
    let (_dir, host) = fake_host(&[("worktree status", status(3, 0), None)]);
    assert_eq!(
        look(&db, &host, &row(&db), "ran the 12 tests, all passed"),
        Proof::Fine
    );
}

#[test]
fn nothing_is_asked_of_work_that_changed_nothing_or_cannot_be_seen() {
    let db = session(None);
    let (_dir, host) = fake_host(&[("worktree status", status(0, 0), None)]);
    assert_eq!(look(&db, &host, &row(&db), ""), Proof::Fine);
    let (_dir, away) = fake_host(&[("worktree status", String::new(), Some("unreachable"))]);
    assert_eq!(look(&db, &away, &row(&db), ""), Proof::Fine);
}

#[test]
fn a_reviewer_is_not_asked_to_try_anything() {
    let db = session(Some(registry::PURPOSE_REVIEW));
    let (_dir, host) = fake_host(&[("worktree status", status(1, 1), None)]);
    assert_eq!(look(&db, &host, &row(&db), ""), Proof::Fine);
}

#[test]
fn what_it_said_about_trying_is_kept_as_its_own_word() {
    let said = told(&json!({ "summary": "Fixed Save", "checked": "pressed Save\nand saw Saved" }))
        .unwrap()
        .report;
    assert_eq!(said.checked, "pressed Save and saw Saved");
    let note = done_note(&said);
    assert!(
        note.contains("How it says it tried it: \"pressed Save and saw Saved\""),
        "{note}"
    );

    let mut quiet = told(&json!({ "summary": "Fixed Save" })).unwrap().report;
    assert!(
        !done_note(&quiet).contains("tried"),
        "nothing known, nothing said"
    );
    quiet.untried = true;
    assert!(done_note(&quiet).contains("did not say how it tried"));
}
