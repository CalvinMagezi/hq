use std::cell::RefCell;

use hq_db::actors;
use hq_db::harness_sessions_registry::{NewSession, Placement};
use hq_db::value_items;

use super::*;

const TARGET: &str = "https://staging.example.com";

fn rig() -> (Database, hq_lockbox::Who, test_run::Run) {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        registry::insert(
            c,
            &NewSession {
                id: "hs-1",
                harness: "claude",
                label: "",
                cwd: "/w",
                mission_id: None,
                placement: Placement {
                    host: "macbook",
                    agent_name: "tester",
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: None,
            },
        )
    })
    .unwrap();
    let who = lockbox::door::caller(&db, Some(&actors::helper("hs-1"))).unwrap();
    let run = test_run::Run {
        computer: "macbook".into(),
        phone: None,
        addresses: vec![TARGET.into()],
        services: true,
        network: false,
        ours: false,
        logins: Vec::new(),
        uploads: Vec::new(),
        join: None,
    };
    (db, who, run)
}

fn newest(db: &Database) -> String {
    db.with_conn(|c| {
        Ok(
            c.query_row("SELECT id FROM value_items ORDER BY rowid DESC", [], |r| {
                r.get(0)
            })?,
        )
    })
    .unwrap()
}

#[test]
fn a_waiting_helper_hears_the_answer_once() {
    for (yes, says) in [(true, "said yes"), (false, "said no")] {
        let (db, who, run) = rig();
        let said = RefCell::new(Vec::new());
        let sweep = || {
            tell(&db, |row, text| {
                said.borrow_mut().push(format!("{} {text}", row.agent_name));
            })
            .unwrap();
        };
        test_run::ask(&db, &who, &run).unwrap();
        for _ in 0..2 {
            waiting(&db, "hs-1", &run.key(&who), TARGET).unwrap();
        }
        sweep();
        assert!(said.borrow().is_empty(), "nothing answered yet");
        if yes {
            value_items::approve_by_id(&db, &newest(&db)).unwrap();
        } else {
            value_items::dismiss_by_id(&db, &newest(&db)).unwrap();
        }
        sweep();
        sweep();
        let said = said.borrow();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with("tester") && said[0].contains(says),
            "{said:?}"
        );
        assert!(said[0].contains(TARGET));
    }
}

#[test]
fn a_helper_that_already_knows_is_not_told_again() {
    let (db, who, run) = rig();
    test_run::ask(&db, &who, &run).unwrap();
    waiting(&db, "hs-1", &run.key(&who), TARGET).unwrap();
    value_items::approve_by_id(&db, &newest(&db)).unwrap();
    heard(&db, "hs-1", &run.key(&who)).unwrap();
    tell(&db, |_, text| panic!("told {text}")).unwrap();
}

#[test]
fn a_yes_for_one_browser_is_not_a_yes_for_the_other() {
    let (_db, who, mut run) = rig();
    let chromium = run.key(&who);
    run.ours = true;
    assert_ne!(run.key(&who), chromium);
}
