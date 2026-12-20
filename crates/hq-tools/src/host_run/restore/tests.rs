use super::*;
use std::cell::RefCell;

/// A computer that answers the four restore methods from a script and remembers what it was asked.
struct Fake {
    begin: Result<Value, (String, String)>,
    seal: Result<Value, (String, String)>,
    asked: RefCell<Vec<(String, Value)>>,
}

impl Fake {
    fn good(changed: u32) -> Self {
        Self {
            begin: Ok(json!({ "schema": 1, "id": "r1abc" })),
            seal: Ok(
                json!({ "schema": 1, "id": "r1abc", "changed": changed, "head_moved": false, "kept": changed > 0, "files": ["a.txt"] }),
            ),
            asked: RefCell::new(Vec::new()),
        }
    }
    fn refusing(message: &str) -> Self {
        Self {
            begin: Err(("restore_refused".into(), message.into())),
            ..Self::good(1)
        }
    }
}

impl Link for Fake {
    fn name(&self) -> &str {
        "mac"
    }
    fn call(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        self.asked
            .borrow_mut()
            .push((method.to_string(), params.clone()));
        let answer = match method {
            "host.restore_begin" => &self.begin,
            "host.restore_seal" => &self.seal,
            _ => panic!("unexpected {method}"),
        };
        answer
            .clone()
            .map_err(|(code, message)| AgentHostError::Api { code, message })
    }
}

fn call(argv: &[&str]) -> Value {
    json!({ "host": "mac", "cwd": "/srv/work/app", "argv": argv })
}

fn words(a: &Value) -> Vec<String> {
    a["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

fn covered(argv: &[&str]) -> Value {
    let mut a = call(argv);
    mark_cover(&mut a);
    a
}

#[test]
fn how_much_a_call_needs_a_point_follows_its_shape_and_who_covered_it() {
    assert_eq!(mode(&call(&["git", "status"])), Mode::Off);
    assert_eq!(mode(&call(&["cargo", "build"])), Mode::Off);
    assert_eq!(mode(&call(&["git", "push", "origin", "hq/x"])), Mode::Off);
    // A delete the owner approved on a card: a point when the host can.
    assert_eq!(mode(&call(&["rm", "-rf", "build"])), Mode::IfPossible);
    // The same under a charter: no point, no run.
    assert_eq!(mode(&covered(&["rm", "-rf", "build"])), Mode::Required);
    assert_eq!(mode(&covered(&["git", "reset", "--hard"])), Mode::Required);
    // A build a walk-away covered gets one when it can; a push needs none.
    assert_eq!(mode(&covered(&["cargo", "build"])), Mode::IfPossible);
    assert_eq!(
        mode(&covered(&["git", "push", "origin", "hq/x"])),
        Mode::Off
    );
    assert!(
        covered(&["git", "push", "origin", "hq/x"])
            .get(RESTORE_ARG)
            .is_none()
    );
}

#[test]
fn a_covered_delete_takes_a_point_runs_and_reports_how_to_undo_it() {
    let link = Fake::good(2);
    let db = hq_db::Database::open_memory().unwrap();
    let args = covered(&["rm", "-rf", "build", "out"]);
    let out = around(&link, Some(&db), &args, &words(&args), || {
        Ok(json!({ "ok": true }))
    })
    .unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["restore"]["id"], "r1abc");
    assert_eq!(out["restore"]["changed_files"], 2);
    let asked = link.asked.borrow();
    assert_eq!(asked[0].0, "host.restore_begin");
    assert_eq!(asked[0].1["paths"], json!(["build", "out"]));
    assert_eq!(asked[0].1["cwd"], "/srv/work/app");
    assert_eq!(asked[1].0, "host.restore_seal");
    assert_eq!(asked[1].1["command"], "rm");
    let row = hq_db::restore_points::get(&db, "r1abc").unwrap().unwrap();
    assert!(row.walk_away);
    assert_eq!(
        (row.host.as_str(), row.command.as_str(), row.changed),
        ("mac", "rm", 2)
    );
}

#[test]
fn a_covered_delete_does_not_run_when_the_host_cannot_keep_a_way_back() {
    let link = Fake::refusing("target is ignored by git, so no restore point could bring it back");
    let args = covered(&["rm", "-rf", "target"]);
    let mut ran = false;
    let err = around(&link, None, &args, &words(&args), || {
        ran = true;
        Ok(json!({}))
    })
    .unwrap_err()
    .to_string();
    assert!(!ran, "the command must not run");
    assert!(
        err.contains("Nothing was run") && err.contains("ignored by git"),
        "{err}"
    );
    assert_eq!(
        link.asked.borrow().len(),
        1,
        "no seal for a point never taken"
    );
}

#[test]
fn a_host_too_old_to_know_the_method_stops_a_covered_delete_and_says_to_update() {
    let link = Fake {
        begin: Err(("unknown_method".into(), "no method".into())),
        ..Fake::good(1)
    };
    let args = covered(&["mv", "a", "b"]);
    let err = around(&link, None, &args, &words(&args), || Ok(json!({})))
        .unwrap_err()
        .to_string();
    assert!(err.contains("host_update"), "{err}");
}

#[test]
fn a_delete_the_owner_approved_still_runs_without_a_point_and_says_so() {
    let link = Fake::refusing("not in a git repository");
    let args = call(&["rm", "-rf", "old"]);
    let out = around(&link, None, &args, &words(&args), || {
        Ok(json!({ "ok": true }))
    })
    .unwrap();
    assert_eq!(out["ok"], true);
    assert!(
        out["restore_note"]
            .as_str()
            .unwrap()
            .contains("cannot be undone")
    );
    assert!(out.get("restore").is_none());
}

#[test]
fn a_command_that_changed_nothing_leaves_no_record_and_no_undo_line() {
    let link = Fake::good(0);
    let db = hq_db::Database::open_memory().unwrap();
    let args = covered(&["cargo", "build"]);
    let out = around(&link, Some(&db), &args, &words(&args), || {
        Ok(json!({ "ok": true }))
    })
    .unwrap();
    assert!(out.get("restore").is_none() && out.get("restore_note").is_none());
    assert!(hq_db::restore_points::get(&db, "r1abc").unwrap().is_none());
}

#[test]
fn a_command_that_failed_to_reach_the_host_still_closes_the_point() {
    let link = Fake::good(1);
    let args = covered(&["rm", "a.txt"]);
    let err = around(&link, None, &args, &words(&args), || {
        bail!("host did not answer")
    })
    .unwrap_err();
    assert!(err.to_string().contains("did not answer"));
    assert_eq!(link.asked.borrow().last().unwrap().0, "host.restore_seal");
}

#[test]
fn a_build_that_cannot_keep_a_point_runs_anyway() {
    let link = Fake::refusing("more new and changed files than a restore point holds");
    let args = covered(&["cargo", "build"]);
    let out = around(&link, None, &args, &words(&args), || {
        Ok(json!({ "ok": true }))
    })
    .unwrap();
    assert_eq!(out["ok"], true);
    assert!(out["restore_note"].is_string());
}

#[test]
fn a_read_never_asks_the_host_for_anything() {
    let link = Fake::good(1);
    let args = call(&["git", "status"]);
    around(&link, None, &args, &words(&args), || Ok(json!({}))).unwrap();
    assert!(link.asked.borrow().is_empty());
}
