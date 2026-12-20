use super::*;
use std::cell::RefCell;

struct Fake {
    answer: Result<Value, (String, String)>,
    asked: RefCell<Vec<(String, Value)>>,
}

impl Link for Fake {
    fn name(&self) -> &str {
        "mac"
    }
    fn call(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        self.asked
            .borrow_mut()
            .push((method.to_string(), params.clone()));
        self.answer
            .clone()
            .map_err(|(code, message)| AgentHostError::Api { code, message })
    }
}

fn fake(answer: Value) -> Fake {
    Fake {
        answer: Ok(answer),
        asked: RefCell::new(Vec::new()),
    }
}

fn db_with_point() -> Database {
    let db = Database::open_memory().unwrap();
    hq_db::restore_points::record(
        &db,
        &hq_db::restore_points::New {
            id: "r1abc",
            host: "mac",
            cwd: "/srv/work/app",
            command: "rm",
            changed: 3,
            head_moved: false,
            walk_away: true,
        },
        1_000,
    )
    .unwrap();
    db
}

fn approved(mut args: Value) -> Value {
    let digest = hq_core::approval_key::args_digest(&args);
    args[MARKER_ARG] = json!(digest);
    args
}

fn ask() -> Value {
    json!({ "action": "undo", "host": "mac", "id": "r1abc" })
}

fn done(restored: u32, left: Value) -> Value {
    json!({ "schema": 1, "id": "r1abc", "restored": restored, "removed": 0, "left": left, "head_restored": false })
}

#[test]
fn only_undo_changes_a_computer_and_it_needs_a_host_and_an_id() {
    assert!(!changes_computer(&json!({})));
    assert!(!changes_computer(&json!({ "action": "list" })));
    assert!(changes_computer(&ask()));
    assert!(refusal(&json!({ "action": "list" })).is_none());
    assert!(refusal(&ask()).is_none());
    assert!(refusal(&json!({ "action": "undo", "id": "r1abc" })).is_some());
    for bad in ["", "../x", "R1", "a b", "heads/main"] {
        assert!(
            refusal(&json!({ "action": "undo", "host": "mac", "id": bad })).is_some(),
            "{bad}"
        );
    }
    assert!(refusal(&json!({ "action": "wipe" })).is_some());
}

#[test]
fn the_card_says_which_point_on_which_computer_and_what_is_left_alone() {
    let text = describe(&ask()).unwrap();
    assert!(text.contains("mac") && text.contains("r1abc"));
    assert!(text.contains("left as it is"));
    assert!(describe(&json!({ "action": "list" })).is_none());
}

#[test]
fn without_the_owner_s_approval_nothing_is_put_back() {
    let link = fake(done(1, json!([])));
    let db = db_with_point();
    let err = undo(&link, &db, &ask(), 2_000).unwrap_err().to_string();
    assert!(err.contains("approval"), "{err}");
    assert!(link.asked.borrow().is_empty());
    // A changed word after the yes is a different call.
    let mut forged = approved(ask());
    forged["id"] = json!("r9zzz");
    assert!(undo(&link, &db, &forged, 2_000).is_err());
    assert!(link.asked.borrow().is_empty());
}

#[test]
fn an_approved_undo_asks_the_host_for_the_folder_hq_recorded_and_marks_the_point_used() {
    let link = fake(done(3, json!([])));
    let db = db_with_point();
    let out = undo(&link, &db, &approved(ask()), 2_000).unwrap();
    let asked = link.asked.borrow();
    assert_eq!(asked[0].0, "host.restore_undo");
    assert_eq!(asked[0].1, json!({ "cwd": "/srv/work/app", "id": "r1abc" }));
    assert_eq!(out["ok"], true);
    assert!(
        out["tell_the_owner"]
            .as_str()
            .unwrap()
            .contains("put back 3 files")
    );
    assert_eq!(
        hq_db::restore_points::get(&db, "r1abc")
            .unwrap()
            .unwrap()
            .state,
        "undone"
    );
    drop(asked);
    // Used once.
    let again = undo(&link, &db, &approved(ask()), 2_001)
        .unwrap_err()
        .to_string();
    assert!(again.contains("already used"), "{again}");
}

#[test]
fn files_left_are_named_and_the_point_is_marked_partial() {
    let link = fake(done(
        2,
        json!([{ "path": "a.txt", "why": "it changed after the command, so it was left as it is" }]),
    ));
    let db = db_with_point();
    let out = undo(&link, &db, &approved(ask()), 2_000).unwrap();
    assert_eq!(out["ok"], false);
    assert_eq!(out["left"][0]["file"], "a.txt");
    assert!(out["tell_the_owner"].as_str().unwrap().contains("left 1"));
    assert_eq!(
        hq_db::restore_points::get(&db, "r1abc")
            .unwrap()
            .unwrap()
            .state,
        "partial"
    );
}

#[test]
fn a_point_on_another_computer_or_unknown_to_hq_is_refused() {
    let link = fake(done(1, json!([])));
    let db = db_with_point();
    let other = approved(json!({ "action": "undo", "host": "office", "id": "r1abc" }));
    assert!(undo(&link, &db, &other, 2_000).is_err());
    let unknown = approved(json!({ "action": "undo", "host": "mac", "id": "r2zzz" }));
    assert!(undo(&link, &db, &unknown, 2_000).is_err());
    assert!(link.asked.borrow().is_empty());
}

#[test]
fn an_old_host_is_told_to_update() {
    let link = Fake {
        answer: Err(("unknown_method".into(), "no".into())),
        asked: RefCell::new(Vec::new()),
    };
    let err = undo(&link, &db_with_point(), &approved(ask()), 2_000)
        .unwrap_err()
        .to_string();
    assert!(err.contains("host_update"), "{err}");
}

#[test]
fn the_list_names_each_point_with_its_command_and_age() {
    let db = db_with_point();
    let out = list(&db, 1_000 + 7_200).unwrap();
    let p = &out["points"][0];
    assert_eq!(p["command"], "rm");
    assert_eq!(p["files_changed"], 3);
    assert_eq!(p["ran"], "2 hours ago");
    assert_eq!(p["state"], "ready");
    let empty = list(&Database::open_memory().unwrap(), 5).unwrap();
    assert!(empty["points"].as_array().unwrap().is_empty());
}

#[test]
fn the_end_summary_lists_walk_away_steps_that_can_be_put_back_by_folder_name_only() {
    let db = db_with_point();
    // A step the owner approved on a card is not a walk-away step, and a used one is not listed.
    hq_db::restore_points::record(
        &db,
        &hq_db::restore_points::New {
            id: "r2carded",
            host: "mac",
            cwd: "/srv/work/other",
            command: "mv",
            changed: 1,
            head_moved: false,
            walk_away: false,
        },
        1_100,
    )
    .unwrap();
    let lines = summary_lines(&db, 500, 2_000);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("1 step can be put back"));
    assert_eq!(lines[1], "  - rm in app: 3 files (r1abc)");
    assert!(!lines.join("\n").contains("/Users"));
    assert!(summary_lines(&db, 1_500, 2_000).is_empty());
    hq_db::restore_points::mark(&db, "mac", "r1abc", false, 1_900).unwrap();
    assert!(summary_lines(&db, 500, 2_000).is_empty());
}
