use super::*;
use std::sync::Mutex;

const GB: u64 = 1024 * 1024 * 1024;

fn args(ids: &[&str]) -> Value {
    json!({ "action": "apply", "host": "macbook", "ids": ids })
}

fn approved(mut a: Value) -> Value {
    a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
    a
}

fn candidate(id: &str, bytes: u64, rebuild: &str) -> Value {
    json!({ "id": id, "kind": if id.starts_with("cache") { "cache" } else { "target" },
            "label": "x", "bytes": bytes, "exact": true, "rebuild": rebuild })
}

fn look_json(free: u64, items: Vec<Value>) -> Value {
    json!({ "schema": 1, "taken_at": 1, "candidates": items, "kept": [], "free_bytes": free })
}

/// A computer that answers from a script and remembers what it was asked to remove.
struct Fake {
    look: Mutex<Result<Value, AgentHostError>>,
    report: Value,
    asked: Mutex<Vec<Vec<String>>>,
}

impl Fake {
    fn with_look(look: Value) -> Self {
        Self {
            look: Mutex::new(Ok(look)),
            report: json!({ "schema": 1, "removals": [], "free_before": 9 * GB, "free_after": 30 * GB }),
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Link for Fake {
    fn name(&self) -> &str {
        "macbook"
    }
    fn look(&self) -> Result<Value, AgentHostError> {
        match &*self.look.lock().unwrap() {
            Ok(v) => Ok(v.clone()),
            Err(AgentHostError::Api { code, message }) => Err(AgentHostError::Api {
                code: code.clone(),
                message: message.clone(),
            }),
            Err(AgentHostError::Unreachable { host, detail }) => Err(AgentHostError::Unreachable {
                host: host.clone(),
                detail: detail.clone(),
            }),
        }
    }
    fn apply(&self, ids: &[String]) -> Result<Value, AgentHostError> {
        self.asked.lock().unwrap().push(ids.to_vec());
        Ok(self.report.clone())
    }
}

#[test]
fn only_apply_changes_a_computer_and_a_look_is_never_refused() {
    assert!(!changes_computer(&json!({})));
    assert!(!changes_computer(&json!({ "action": "look" })));
    assert!(changes_computer(&json!({ "action": "apply" })));
    assert_eq!(refusal(&json!({ "action": "look" })), None);
    assert_eq!(refusal(&json!({})), None);
    assert!(
        refusal(&json!({ "action": "wipe" }))
            .unwrap()
            .contains("look or apply")
    );
}

#[test]
fn an_apply_that_could_never_run_is_refused_before_a_card_is_made() {
    assert_eq!(refusal(&args(&["target:app/a", "cache:npm"])), None);
    let no_host = json!({ "action": "apply", "ids": ["cache:npm"] });
    assert!(refusal(&no_host).unwrap().contains("Name the computer"));
    assert!(refusal(&json!({ "action": "apply", "host": "a b", "ids": ["cache:npm"] })).is_some());
    assert!(refusal(&args(&[])).unwrap().contains("Give the ids"));
    assert!(refusal(&args(&["/etc"])).unwrap().contains("not an id"));
    assert!(refusal(&args(&["target:../x/y"])).is_some());
    let many: Vec<String> = (0..40).map(|i| format!("target:a/s{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(refusal(&args(&many)).unwrap().contains("at most"));
}

#[test]
fn a_helper_a_team_or_a_connector_can_never_clean() {
    for key in [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::CONNECTOR_ARG,
        "team",
    ] {
        let mut a = args(&["cache:npm"]);
        a[key] = json!("someone");
        assert!(refusal(&a).unwrap().contains("owner's own chat"), "{key}");
    }
}

#[test]
fn the_card_lists_every_id_in_words_with_what_it_costs_and_names_the_computer() {
    let card = describe(&args(&[
        "target:my-app/hs-1",
        "cache:npm",
        "cache:xcode-derived-data",
    ]))
    .unwrap();
    assert!(card.contains("disk of macbook"), "{card}");
    assert!(card.contains("build output of finished helper checkout my-app/hs-1"));
    assert!(card.contains("npm download cache: downloaded again when needed, which uses data"));
    assert!(card.contains("Xcode's build output (DerivedData): made again by compiling, no data"));
    assert!(card.contains("no commit"));
    assert_eq!(describe(&json!({ "action": "look" })), None);
}

#[test]
fn the_same_id_twice_is_one_line_and_one_removal() {
    assert_eq!(
        ids_of(&args(&["cache:npm", " cache:npm ", "cache:pip"])),
        ["cache:npm", "cache:pip"]
    );
}

#[test]
fn nothing_is_removed_without_the_owners_approval_of_exactly_these_ids() {
    let fake = Fake::with_look(look_json(9 * GB, vec![]));
    let err = apply(&fake, &args(&["cache:npm"])).unwrap_err().to_string();
    assert!(err.contains("approval"), "{err}");
    // A marker for other ids does not carry over.
    let mut other = approved(args(&["cache:pip"]));
    other["ids"] = json!(["cache:npm"]);
    assert!(apply(&fake, &other).is_err());
    let mut forged = args(&["cache:npm"]);
    forged[MARKER_ARG] = json!("0".repeat(64));
    assert!(apply(&fake, &forged).is_err());
    assert!(
        fake.asked.lock().unwrap().is_empty(),
        "the host was never asked"
    );
}

#[test]
fn an_approved_clean_asks_the_host_for_exactly_the_approved_ids_and_reports_in_words() {
    let mut fake = Fake::with_look(look_json(9 * GB, vec![]));
    fake.report = json!({
        "schema": 1,
        "removals": [
            { "id": "target:my-app/hs-1", "outcome": "removed", "freed_bytes": 3 * GB },
            { "id": "cache:npm", "outcome": "skipped", "freed_bytes": 0,
              "why": "a helper is working and may be using it" },
        ],
        "free_before": 9 * GB, "free_after": 12 * GB,
    });
    let reply = apply(&fake, &approved(args(&["target:my-app/hs-1", "cache:npm"]))).unwrap();
    assert_eq!(
        *fake.asked.lock().unwrap(),
        vec![vec![
            "target:my-app/hs-1".to_string(),
            "cache:npm".to_string()
        ]]
    );
    assert_eq!(reply["removed"][0]["freed"], "3.0 GB");
    assert_eq!(
        reply["left"][0]["left_because"],
        "a helper is working and may be using it"
    );
    assert_eq!(reply["free_gb_after"], 12.0);
    let line = reply["tell_the_owner"].as_str().unwrap();
    assert!(
        line.contains("removed 1 of 2") && line.contains("9.0 GB to 12.0 GB"),
        "{line}"
    );
}

#[test]
fn a_look_suggests_compute_before_downloads_and_says_what_it_costs() {
    let l = look_json(
        9 * GB,
        vec![
            candidate("cache:npm", 8 * GB, "download"),
            candidate("target:app/a", 4 * GB, "compute"),
            candidate("target:app/b", 3 * GB, "compute"),
        ],
    );
    let reply = look(&Fake::with_look(l)).unwrap();
    // 15 - 9 = 6 GB short: the two builds give 7, so no download is spent.
    assert_eq!(reply["short_by_gb"], 6.0);
    assert_eq!(
        reply["suggested_ids"],
        json!(["target:app/a", "target:app/b"])
    );
    assert!(reply["next"].as_str().unwrap().contains("with no data"));
    assert_eq!(reply["items"][0]["getting_it_back_costs"], "download");
    assert_eq!(reply["items"][0]["size"], "8.0 GB");
    // Short by more than the builds hold: a download is taken, and the owner is told.
    let l = look_json(
        2 * GB,
        vec![
            candidate("cache:npm", 8 * GB, "download"),
            candidate("target:app/a", 4 * GB, "compute"),
        ],
    );
    let reply = look(&Fake::with_look(l)).unwrap();
    assert_eq!(reply["suggested_ids"], json!(["target:app/a", "cache:npm"]));
    assert!(reply["next"].as_str().unwrap().contains("uses data"));
}

#[test]
fn a_computer_above_its_target_has_nothing_that_needs_cleaning() {
    let l = look_json(40 * GB, vec![candidate("cache:pip", GB, "download")]);
    let reply = look(&Fake::with_look(l)).unwrap();
    assert_eq!(reply["suggested_ids"], json!([]));
    assert!(
        reply["next"]
            .as_str()
            .unwrap()
            .contains("nothing needs cleaning")
    );
    let none = look(&Fake::with_look(look_json(5 * GB, vec![]))).unwrap();
    assert!(
        none["next"]
            .as_str()
            .unwrap()
            .contains("nothing HQ may clean")
    );
}

#[test]
fn a_size_that_stopped_early_says_at_least() {
    let mut c = candidate("target:a/b", GB, "compute");
    c["exact"] = json!(false);
    let reply = look(&Fake::with_look(look_json(9 * GB, vec![c]))).unwrap();
    assert_eq!(reply["items"][0]["size"], "at least 1.0 GB");
}

#[test]
fn an_old_host_and_a_silent_one_are_said_plainly() {
    let fake = Fake::with_look(Value::Null);
    *fake.look.lock().unwrap() = Err(AgentHostError::Api {
        code: "unknown_method".into(),
        message: "no host.clean_look".into(),
    });
    let err = look(&fake).unwrap_err().to_string();
    assert!(
        err.contains("too old") && err.contains("host_update"),
        "{err}"
    );
    *fake.look.lock().unwrap() = Err(AgentHostError::Unreachable {
        host: "macbook".into(),
        detail: "asleep".into(),
    });
    assert!(
        look(&fake)
            .unwrap_err()
            .to_string()
            .contains("did not answer")
    );
    *fake.look.lock().unwrap() = Ok(json!({ "unexpected": true }));
    assert!(look(&fake).unwrap_err().to_string().contains("cannot read"));
}
