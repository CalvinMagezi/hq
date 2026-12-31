use std::cell::RefCell;

use anyhow::{Result, bail};
use hq_core::ask::{Answer, Answers};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_db::owner_asks::Ask;
use hq_tools::harness_session::answer::Choice;

use super::*;

fn temp_db() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("hq-helper-ask-{}.db", uuid::Uuid::new_v4()))
}

#[derive(Default)]
struct Fake {
    said: RefCell<Vec<String>>,
    /// The host refuses words while a prompt is up.
    stuck: std::cell::Cell<bool>,
}

impl Reach for Fake {
    fn answer(&self, _: &str, seq: u64, choice: Choice) -> Result<()> {
        self.said.borrow_mut().push(format!("{seq} {choice:?}"));
        Ok(())
    }

    fn send(&self, _: &str, text: &str) -> Result<()> {
        if self.stuck.get() {
            bail!("waiting at a dialog");
        }
        self.said.borrow_mut().push(format!("text {text}"));
        Ok(())
    }

    fn back_out(&self, _: &str) -> Result<()> {
        self.stuck.set(false);
        self.said.borrow_mut().push("esc".into());
        Ok(())
    }

    fn stop(&self, _: &str) -> Result<()> {
        self.said.borrow_mut().push("stop".into());
        Ok(())
    }
}

/// A blocked session and the card about its block.
fn asked(seq: u64) -> (Database, Ask) {
    let db = Database::open(&temp_db()).unwrap();
    let block = db
        .with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-a",
                    harness: "codex",
                    label: "",
                    cwd: "/w",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "laptop",
                        agent_name: "hs-a",
                        workspace_id: "w1",
                        pane_id: "w1:p1",
                    },
                    purpose: None,
                },
            )?;
            registry::record_event(c, "hs-a", "blocked", "supervisor", None)?;
            Ok(hq_db::helper_desk::latest_block(c, "hs-a")?.unwrap())
        })
        .unwrap();
    let ask = Ask {
        id: "a1".into(),
        scope: SCOPE.into(),
        dedup_key: key("hs-a", block, seq),
        item_id: None,
        title: "Helper asks".into(),
        context: String::new(),
        urgency: "today".into(),
        risk: "R2".into(),
        task_id: None,
        initiative_id: None,
        confidence: None,
        questions_json: serde_json::json!([{
            "id": "a", "header": "", "question": "How?",
            "options": [
                {"id": "d1", "label": "Yes"},
                {"id": "no", "label": "Not now"},
                {"id": "t0", "label": "Use SQLite"},
                {"id": "stop", "label": "Stop this helper"},
            ],
        }])
        .to_string(),
        default_after_json: None,
        answers_json: None,
        snoozed_until: None,
        created_at: 0,
        answered_at: None,
        expires_at: i64::MAX,
    };
    (db, ask)
}

fn picks(option: &str, other: Option<&str>) -> Answers {
    Answers::from([(
        "a".to_string(),
        Answer {
            options: (!option.is_empty())
                .then(|| option.to_string())
                .into_iter()
                .collect(),
            other: other.map(str::to_string),
        },
    )])
}

fn said(seq: u64, answers: Answers, stuck: bool) -> Vec<String> {
    let (db, ask) = asked(seq);
    let fake = Fake::default();
    fake.stuck.set(stuck);
    deliver(&db, &fake, &ask, &answers).unwrap();
    fake.said.into_inner()
}

#[test]
fn a_tap_or_typed_words_reach_the_helper() {
    assert_eq!(said(7, picks("d1", None), false), ["7 Option(1)"]);
    assert_eq!(said(7, picks("no", None), false), ["7 Decline(None)"]);
    assert_eq!(
        said(7, picks("", Some("run only the unit tests")), false),
        [r#"7 Decline(Some("run only the unit tests"))"#]
    );
    assert_eq!(said(0, picks("t0", None), false), ["text Use SQLite"]);
    assert_eq!(
        said(0, picks("", Some("use files")), true),
        ["esc", "text use files"]
    );
    assert_eq!(said(0, picks("stop", None), false), ["stop"]);
}

#[test]
fn a_helper_that_moved_on_is_not_typed_into() {
    let (db, ask) = asked(7);
    db.with_conn(|c| registry::record_event(c, "hs-a", "blocked", "supervisor", None))
        .unwrap();
    let fake = Fake::default();
    let err = deliver(&db, &fake, &ask, &picks("d1", None)).unwrap_err();
    assert!(err.to_string().contains("moved on"), "{err}");
    assert!(fake.said.into_inner().is_empty());
}

#[test]
fn the_key_keeps_its_session_block_and_dialog() {
    assert_eq!(parse_key(&key("hs-a", 4, 7)), Some(("hs-a", 4, 7)));
    assert_eq!(parse_key("goal-ask:start:goal-1:1"), None);
}
